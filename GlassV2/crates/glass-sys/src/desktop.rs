pub mod dock;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Dwm::*,
        System::SystemInformation::GetTickCount64,
        UI::{Accessibility::*, Shell::*, WindowsAndMessaging::*},
    },
    core::Result,
};

pub fn work_area() -> Result<RECT> {
    let mut r = RECT::default();
    // SAFETY: read-only SPI operation with writable RECT.
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut r).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
    }
    Ok(r)
}
pub fn taskbar() -> Option<RECT> {
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: read-only appbar query with a size-tagged record.
    (unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut data) } != 0).then_some(data.rc)
}
pub struct Window {
    pub hwnd: HWND,
    pub pid: u32,
    pub bounds: RECT,
    pub minimized: bool,
}
fn area(r: RECT) -> bool {
    r.right > r.left && r.bottom > r.top
}
unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
    // SAFETY: synchronous EnumWindows call holds the Vec exclusively until completion.
    unsafe {
        let mut bounds = RECT::default();
        let mut pid = 0;
        if IsWindowVisible(hwnd).as_bool()
            && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
            && GetWindowRect(hwnd, &mut bounds).is_ok()
            && area(bounds)
            && GetWindowThreadProcessId(hwnd, Some(&mut pid)) != 0
        {
            (&mut *(data.0 as *mut Vec<Window>)).push(Window {
                hwnd,
                pid,
                bounds,
                minimized: IsIconic(hwnd).as_bool(),
            });
        }
    }
    true.into()
}
pub fn windows() -> Result<Vec<Window>> {
    let mut items = Vec::new();
    // SAFETY: no names or text requested. Vec stays alive for all callbacks.
    unsafe {
        EnumWindows(Some(visit), LPARAM((&raw mut items) as isize))?;
    }
    Ok(items)
}

static MOVEMENT: AtomicU64 = AtomicU64::new(0);
static CHANGES: AtomicU64 = AtomicU64::new(0);
/// Events after which another picture lies behind a window, and the tick of the last one.
static STACKED: AtomicU64 = AtomicU64::new(0);
static SHUFFLED: AtomicU64 = AtomicU64::new(0);
/// A window was raised, moved, minimised, restored or cloaked less than `ms` ago, as far as a
/// [`WindowEvents`] of this process heard: it may still be flying.
pub fn shuffled_within(ms: u64) -> bool {
    let at = SHUFFLED.load(Ordering::Relaxed);
    // SAFETY: reads the tick count.
    at != 0 && unsafe { GetTickCount64() }.saturating_sub(at) < ms
}
/// The window that had the front at the last foreground event heard.
static FRONT: AtomicIsize = AtomicIsize::new(0);
/// The same window getting the front back (a Glass menu closed: our own events are not heard)
/// moves nothing on screen.
fn flies(event: u32, hwnd: isize, front: &AtomicIsize) -> bool {
    event != EVENT_SYSTEM_FOREGROUND || front.swap(hwnd, Ordering::Relaxed) != hwnd
}
#[test]
fn the_front_given_back_to_the_same_window_is_no_flight() {
    let front = AtomicIsize::new(0);
    assert!(flies(EVENT_SYSTEM_FOREGROUND, 7, &front));
    assert!(!flies(EVENT_SYSTEM_FOREGROUND, 7, &front), "given back");
    assert!(flies(EVENT_SYSTEM_MINIMIZEEND, 7, &front));
    assert!(flies(EVENT_SYSTEM_FOREGROUND, 9, &front));
}
/// A window and its rectangle [left, top, right, bottom].
pub type Placed = (isize, [i32; 4]);
struct Stack {
    rect: RECT,
    own: isize,
    /// Handles in front of `own`.
    front: Vec<isize>,
    behind: Vec<Placed>,
    reached: bool,
}
fn glass_host(hwnd: HWND) -> bool {
    let mut class = [0u16; 16];
    // SAFETY: bounded read of a class name, compared with a constant nul-terminated one.
    unsafe {
        let n = GetClassNameW(hwnd, &mut class) as usize;
        n > 0 && class[..n] == *windows::core::w!("GlassV2.Host").as_wide()
    }
}
/// Another Glass program's window (Spotlight, Apps, Settings) has the keyboard.
pub fn glass_has_keys() -> bool {
    let mut pid = 0;
    // SAFETY: a borrowed foreground handle and a writable pid.
    let front = unsafe {
        let h = GetForegroundWindow();
        GetWindowThreadProcessId(h, Some(&mut pid));
        h
    };
    pid != 0 && pid != std::process::id() && glass_host(front)
}
/// Another program's window lies under `[x, y, w, h]`; the desktop itself does not count.
pub fn window_under([x, y, w, h]: [i32; 4]) -> bool {
    let rect = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    stacked_at(rect, None).1.iter().any(|placed| {
        let mut class = [0u16; 16];
        // SAFETY: bounded read of a class name.
        let n = unsafe { GetClassNameW(HWND(placed.0 as _), &mut class) } as usize;
        !matches!(
            String::from_utf16_lossy(&class[..n]).as_str(),
            "Progman" | "WorkerW"
        )
    })
}
/// Where the windows of another Glass program (`exe`, from our own folder) show now, as
/// [left, top, right, bottom].
pub fn glass_windows(exe: &str) -> Vec<[i32; 4]> {
    let Some(file) = std::env::current_exe()
        .ok()
        .and_then(|me| Some(me.parent()?.join(exe)))
    else {
        return Vec::new();
    };
    let file = file.to_string_lossy();
    let (mut found, mut last) = (Vec::new(), None);
    // (bounded: the order may change under the walk)
    for _ in 0..256 {
        let (mut pid, mut r, mut cloaked) = (0, RECT::default(), 0u32);
        // SAFETY: borrowed top-level handles, read-only queries into sized locals.
        unsafe {
            let class = windows::core::w!("GlassV2.Host");
            let Ok(h) = FindWindowExW(None, last, class, None) else {
                break;
            };
            last = Some(h);
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != std::process::id()
                && IsWindowVisible(h).as_bool()
                && DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).is_ok()
                && cloaked == 0
                && GetWindowRect(h, &mut r).is_ok()
                && process_file(pid).is_ok_and(|p| p.eq_ignore_ascii_case(&file))
            {
                found.push([r.left, r.top, r.right, r.bottom]);
            }
        }
    }
    found
}
unsafe extern "system" fn stacked(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
    // SAFETY: `Stack` outlives the synchronous enumeration; everything else is a query.
    unsafe {
        let s = &mut *(data.0 as *mut Stack);
        if hwnd.0 as isize == s.own {
            s.reached = true;
            return true.into();
        }
        let (mut r, mut cloaked) = (RECT::default(), 0u32);
        if !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || GetWindowRect(hwnd, &mut r).is_err()
            || r.left.max(s.rect.left) >= r.right.min(s.rect.right)
            || r.top.max(s.rect.top) >= r.bottom.min(s.rect.bottom)
            || (DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).is_ok()
                && cloaked != 0)
            || glass_host(hwnd)
        {
            return true.into();
        }
        if s.own != 0 && !s.reached {
            s.front.push(hwnd.0 as isize);
        } else {
            s.behind
                .push((hwnd.0 as isize, [r.left, r.top, r.right, r.bottom]));
        }
    }
    true.into()
}
/// The other apps' windows over `rect`, front to back: those in front of `own` (handles) and
/// those behind it. No `own`: all of them are behind. Reads no names or text.
pub fn stacked_at(rect: RECT, own: Option<HWND>) -> (Vec<isize>, Vec<Placed>) {
    let mut s = Stack {
        rect,
        own: own.map_or(0, |h| h.0 as isize),
        front: Vec::new(),
        behind: Vec::new(),
        reached: false,
    };
    // SAFETY: a plain callback on a local value that outlives the call.
    let _ = unsafe { EnumWindows(Some(stacked), LPARAM((&raw mut s) as isize)) };
    (s.front, s.behind)
}
unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object != 0 || child != 0 || hwnd.0.is_null() {
        return;
    }
    if WATCHED.with_borrow(|w| w.contains(&(hwnd.0 as isize))) {
        SEEN.fetch_add(1, Ordering::Relaxed);
    }
    // SAFETY: borrowed handles only. A destroyed window may already be gone.
    if event != EVENT_OBJECT_DESTROY && unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
        return;
    }
    if matches!(
        event,
        EVENT_SYSTEM_FOREGROUND
            | EVENT_SYSTEM_MOVESIZESTART
            | EVENT_SYSTEM_MOVESIZEEND
            | EVENT_SYSTEM_MINIMIZESTART
            | EVENT_SYSTEM_MINIMIZEEND
            | EVENT_OBJECT_CLOAKED
            | EVENT_OBJECT_UNCLOAKED
    ) {
        STACKED.fetch_add(1, Ordering::Relaxed);
        if flies(event, hwnd.0 as isize, &FRONT) {
            // SAFETY: reads the tick count.
            SHUFFLED.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
        }
    }
    if event == EVENT_OBJECT_LOCATIONCHANGE {
        MOVEMENT.fetch_add(1, Ordering::Relaxed);
    } else {
        CHANGES.fetch_add(1, Ordering::Relaxed);
    }
}
thread_local! {
    /// The windows [`WindowEvents::watch_windows`] counts on this thread.
    static WATCHED: std::cell::RefCell<Vec<isize>> = const { std::cell::RefCell::new(Vec::new()) };
}
static SEEN: AtomicU64 = AtomicU64::new(0);
/// Pump messages on the subscribing thread. Resnapshot on a generation change.
pub struct WindowEvents(Vec<HWINEVENTHOOK>);
impl WindowEvents {
    pub fn watch() -> Result<Self> {
        Self::subscribe(WINEVENT_SKIPOWNPROCESS, true)
    }
    /// As [`watch`](Self::watch) without position changes, for a reader of names and windows
    /// only: position events include the pointer's own, so they wake it on every mouse move.
    pub fn watch_changes() -> Result<Self> {
        Self::subscribe(WINEVENT_SKIPOWNPROCESS, false)
    }
    /// Only what puts another picture behind a window (raised, moved, minimised, cloaked): a
    /// few events a minute.
    pub fn watch_stacking() -> Result<Self> {
        Self::hooks(
            WINEVENT_SKIPOWNPROCESS,
            &[
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
            ],
        )
    }
    /// Every event of `windows` alone, also those [`watch_stacking`](Self::watch_stacking)
    /// does not hear (maximise, snap, a move by a program, closing or hiding a window behind):
    /// [`watched`](Self::watched) counts them. Hooks only their programs; the newest call's
    /// windows are the ones counted on this thread.
    pub fn watch_windows(windows: &[isize]) -> Result<Self> {
        let mut programs: Vec<u32> = windows
            .iter()
            .filter_map(|&w| {
                let mut pid = 0;
                // SAFETY: a read-only query of a borrowed handle.
                unsafe { GetWindowThreadProcessId(HWND(w as _), Some(&mut pid)) };
                (pid != 0).then_some(pid)
            })
            .collect();
        programs.sort_unstable();
        programs.dedup();
        WATCHED.set(windows.to_vec());
        let mut all = Self(Vec::new());
        for pid in programs {
            let mut one = Self::hooks_of(
                pid,
                WINEVENT_SKIPOWNPROCESS,
                &[
                    (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
                    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
                ],
            )?;
            all.0.append(&mut one.0);
        }
        Ok(all)
    }
    pub fn watched(&self) -> u64 {
        SEEN.load(Ordering::Relaxed)
    }
    /// One program's windows: closed, hidden, moved, resized, minimised or cloaked (all of
    /// [`generation`](Self::generation) and [`movement`](Self::movement)).
    pub fn watch_app(pid: u32) -> Result<Self> {
        Self::hooks_of(
            pid,
            WINEVENT_SKIPOWNPROCESS,
            &[
                (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
                (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
            ],
        )
    }
    pub fn stacking(&self) -> u64 {
        STACKED.load(Ordering::Relaxed)
    }
    fn ranges(moves: bool) -> [(u32, u32); 5] {
        let first = if moves {
            EVENT_OBJECT_LOCATIONCHANGE
        } else {
            EVENT_OBJECT_NAMECHANGE
        };
        [
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (first, EVENT_OBJECT_NAMECHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ]
    }
    fn subscribe(flags: u32, moves: bool) -> Result<Self> {
        Self::hooks(flags, &Self::ranges(moves))
    }
    fn hooks(flags: u32, ranges: &[(u32, u32)]) -> Result<Self> {
        Self::hooks_of(0, flags, ranges)
    }
    /// `pid` 0: every program.
    fn hooks_of(pid: u32, flags: u32, ranges: &[(u32, u32)]) -> Result<Self> {
        let mut hooks = Self(Vec::new());
        for &(first, last) in ranges {
            // SAFETY: the read-only callback updates counters. Drop cleans up partial registration.
            let hook = unsafe {
                SetWinEventHook(
                    first,
                    last,
                    None,
                    Some(changed),
                    pid,
                    0,
                    WINEVENT_OUTOFCONTEXT | flags,
                )
            };
            if hook.0.is_null() {
                return Err(E_FAIL.into());
            }
            hooks.0.push(hook);
        }
        Ok(hooks)
    }
    pub fn movement(&self) -> u64 {
        MOVEMENT.load(Ordering::Relaxed)
    }
    pub fn generation(&self) -> u64 {
        CHANGES.load(Ordering::Relaxed)
    }
}
impl Drop for WindowEvents {
    fn drop(&mut self) {
        // SAFETY: sole owner, same thread.
        unsafe {
            for hook in self.0.drain(..) {
                let _ = UnhookWinEvent(hook);
            }
        }
    }
}
pub struct Thumbnail(isize, RECT);
impl Thumbnail {
    pub fn new(destination: HWND, source: HWND, rect: RECT) -> Result<Self> {
        if destination == source || !area(rect) {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: DWM validates both handles. Destination must be process owned.
        unsafe {
            let t = Self(DwmRegisterThumbnail(destination, source)?, rect);
            DwmUpdateThumbnailProperties(
                t.0,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION,
                    rcDestination: rect,
                    fVisible: true.into(),
                    ..Default::default()
                },
            )?;
            Ok(t)
        }
    }
}
/// A window's frame as it is seen (without the invisible resize border), in screen pixels.
pub fn frame_bounds(window: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    // SAFETY: a sized output for this attribute.
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut r).cast(),
            size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    area(r).then_some(r)
}
/// `part` (from the top left of a window seen at `frame` size) in the thumbnail source's own
/// pixels, which differ for an app that is not scaled.
fn source_part(part: RECT, frame: [i32; 2], source: [i32; 2]) -> RECT {
    let scale = |v: i32, i: usize| {
        (i64::from(v) * i64::from(source[i]) / i64::from(frame[i].max(1))) as i32
    };
    RECT {
        left: scale(part.left, 0),
        top: scale(part.top, 1),
        right: scale(part.right, 0),
        bottom: scale(part.bottom, 1),
    }
}
impl Thumbnail {
    /// A live picture of one piece of a window: `part` (from the top left of its
    /// [`frame_bounds`]) drawn into `place` of `destination`. It starts clear: fade it in with
    /// [`set_opacity`](Self::set_opacity). Glass reads none of its pixels.
    pub fn piece(destination: HWND, source: HWND, place: RECT, part: RECT) -> Result<Self> {
        if destination == source || !area(place) || !area(part) {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: DWM validates both handles. Destination must be process owned.
        let mut t = unsafe { Self(DwmRegisterThumbnail(destination, source)?, place) };
        t.place(source, place, part)?;
        t.set_opacity(0)?;
        Ok(t)
    }
    /// The source window's size in the thumbnail's own pixels.
    fn source_size(&self) -> Result<[i32; 2]> {
        // SAFETY: a registration we own.
        let size = unsafe { DwmQueryThumbnailSourceSize(self.0)? };
        Ok([size.cx, size.cy])
    }
    /// Moves or resizes a [`piece`](Self::piece), or shows another part of `source` (the same
    /// window it was made for).
    pub fn place(&mut self, source: HWND, place: RECT, part: RECT) -> Result<()> {
        if !area(place) || !area(part) {
            return Err(E_INVALIDARG.into());
        }
        let frame = frame_bounds(source).ok_or(E_INVALIDARG)?;
        let size = self.source_size()?;
        let part = source_part(
            part,
            [frame.right - frame.left, frame.bottom - frame.top],
            size,
        );
        self.1 = place;
        // SAFETY: an owned registration; DWM copies the properties.
        unsafe {
            DwmUpdateThumbnailProperties(
                self.0,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_VISIBLE
                        | DWM_TNP_RECTDESTINATION
                        | DWM_TNP_RECTSOURCE
                        | DWM_TNP_SOURCECLIENTAREAONLY,
                    rcDestination: place,
                    rcSource: part,
                    fVisible: true.into(),
                    fSourceClientAreaOnly: false.into(),
                    ..Default::default()
                },
            )
        }
    }
}
impl Thumbnail {
    /// Fade the live preview with its plate (0 clear, 255 opaque); DWM applies it
    /// at its next frame, so call it once per frame (`flush_frame`) while fading.
    pub fn set_opacity(&self, opacity: u8) -> Result<()> {
        // SAFETY: an owned registration; DWM copies the properties.
        unsafe {
            DwmUpdateThumbnailProperties(
                self.0,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_OPACITY,
                    opacity,
                    ..Default::default()
                },
            )
        }
    }
}
impl Thumbnail {
    /// Shrink a registered preview around its fitted centre, never cropping it.
    pub fn fit_fraction(&self, fraction: f32) -> Result<()> {
        let mut rect = self.1;
        let inset = (1. - fraction.clamp(0.5, 1.)) * 0.5;
        let dx = ((rect.right - rect.left) as f32 * inset) as i32;
        let dy = ((rect.bottom - rect.top) as f32 * inset) as i32;
        rect.left += dx;
        rect.right -= dx;
        rect.top += dy;
        rect.bottom -= dy;
        // SAFETY: the registration is owned, and DWM copies the bounds.
        unsafe {
            DwmUpdateThumbnailProperties(
                self.0,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION,
                    rcDestination: rect,
                    ..Default::default()
                },
            )
        }
    }
}
impl Drop for Thumbnail {
    fn drop(&mut self) {
        // SAFETY: one registration per owned thumbnail.
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}
#[test]
fn bounds() {
    assert!(!area(RECT::default()));
    assert!(area(RECT {
        left: -1,
        top: 0,
        right: 0,
        bottom: 1
    }));
}

/// Brings a window forward (restoring it), if it is still the same program's: Windows hands
/// handles out again. Only on the owner's own click.
pub fn bring(window: isize, owner: u32) -> bool {
    let h = HWND(window as _);
    let mut pid = 0;
    // SAFETY: a borrowed handle, checked to be the same program's still.
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        // Tests never move a window of the owner.
        if cfg!(test) || pid == 0 || pid != owner {
            return false;
        }
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        }
        SetForegroundWindow(h).as_bool()
    }
}

/// Where the Dock's glass plate stands, for what lands on it (snow), and whether the pointer
/// is on it. The Dock is another process, so it is told through shared memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockPlate {
    /// [left, top, right, bottom], screen pixels.
    pub rect: [i32; 4],
    pub pointer: bool,
}
static PLATE: std::sync::OnceLock<Option<crate::rest::Board>> = std::sync::OnceLock::new();
fn plate_board() -> Option<&'static crate::rest::Board> {
    crate::rest::Board::shared(&PLATE, "DockPlate")
}
/// The Dock tells its plate, or None while it is hidden or out of the way. Only a change wakes.
pub fn set_dock_plate(plate: Option<DockPlate>) {
    if let Some(b) = plate_board() {
        b.write(plate.map_or([0; crate::rest::CELLS], |p| {
            let [l, t, r, bottom] = p.rect;
            [1, l, t, r, bottom, i32::from(p.pointer)]
        }));
    }
}
pub fn dock_plate() -> Option<DockPlate> {
    let [shown, l, t, r, b, pointer] = plate_board()?.read();
    (shown == 1).then_some(DockPlate {
        rect: [l, t, r, b],
        pointer: pointer == 1,
    })
}
/// `wake` runs (on a thread of its own) after each change of [`dock_plate`].
pub fn watch_dock_plate(wake: impl Fn() + Send + 'static) -> Option<crate::rest::Watch> {
    plate_board().map(|b| b.watch(wake))
}
#[test]
fn the_dock_plate_crosses_processes() {
    let plate = DockPlate {
        rect: [-10, 900, 800, 980],
        pointer: true,
    };
    set_dock_plate(Some(plate));
    assert_eq!(dock_plate(), Some(plate));
    set_dock_plate(None);
    assert_eq!(dock_plate(), None);
}
#[test]
fn a_piece_is_cut_in_the_sources_own_pixels() {
    let part = RECT {
        left: 100,
        top: 40,
        right: 300,
        bottom: 240,
    };
    assert_eq!(source_part(part, [800, 600], [800, 600]), part);
    // An app Windows stretches: its own picture is half as large.
    let half = source_part(part, [800, 600], [400, 300]);
    assert_eq!(
        (half.left, half.top, half.right, half.bottom),
        (50, 20, 150, 120)
    );
    assert!(Thumbnail::piece(HWND::default(), HWND::default(), part, part).is_err());
}

#[test]
fn only_the_watched_windows_events_are_counted() {
    WATCHED.set(vec![5]);
    let before = SEEN.load(Ordering::Relaxed);
    let hear = |window: usize| {
        // SAFETY: a destroy event's handle is never looked at.
        unsafe {
            changed(
                HWINEVENTHOOK::default(),
                EVENT_OBJECT_DESTROY,
                HWND(window as _),
                0,
                0,
                0,
                0,
            )
        }
    };
    hear(6);
    assert_eq!(SEEN.load(Ordering::Relaxed), before);
    hear(5);
    assert_eq!(SEEN.load(Ordering::Relaxed), before + 1);
    WATCHED.set(Vec::new());
}
/// Two windows of the test's own, never shown.
#[test]
fn a_piece_of_an_own_hidden_window_is_registered_moved_and_refused() {
    let window = || {
        // SAFETY: a system class, never shown, destroyed below.
        unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                windows::core::w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                400,
                300,
                None,
                None,
                None,
                None,
            )
        }
        .expect("window")
    };
    let (card, app) = (window(), window());
    let square = RECT {
        left: 10,
        top: 10,
        right: 110,
        bottom: 110,
    };
    assert!(Thumbnail::piece(card, card, square, square).is_err());
    assert!(Thumbnail::piece(card, app, RECT::default(), square).is_err());
    assert!(Thumbnail::piece(card, app, square, RECT::default()).is_err());
    match Thumbnail::piece(card, app, square, square) {
        Ok(mut piece) => {
            assert!(piece.place(app, square, square).is_ok());
            assert!(piece.set_opacity(255).is_ok());
        }
        // Windows may refuse a window it never drew: then no registration is left behind.
        Err(e) => println!("hidden source refused: {e}"),
    }
    // SAFETY: our own two windows.
    unsafe {
        let _ = DestroyWindow(card);
        let _ = DestroyWindow(app);
    }
}

fn same_name(name: &[u16], wanted: &str) -> bool {
    let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
    String::from_utf16_lossy(&name[..end]).eq_ignore_ascii_case(wanted)
}

/// A read-only safety check across sessions. Return no process details.
pub fn glass_running() -> Result<bool> {
    process_running("Glass.exe")
}
pub(crate) fn process_running(name: &str) -> Result<bool> {
    process_matches(name, |_| true)
}
/// Where a running program of this file name runs from.
pub(crate) fn running_path(name: &str) -> Option<String> {
    let mut found = None;
    process_matches(name, |pid| {
        found = process_file(pid).ok();
        found.is_some()
    })
    .ok()?;
    found
}
pub fn running_image(path: &str) -> bool {
    image_pids(path).is_ok_and(|pids| !pids.is_empty())
}
pub(crate) fn image_pids(path: &str) -> Result<Vec<u32>> {
    let path = path.replace('/', "\\").to_lowercase();
    let mut ids = Vec::new();
    process_matches(path.rsplit('\\').next().ok_or(E_INVALIDARG)?, |pid| {
        if process_file(pid).is_ok_and(|p| p.to_lowercase() == path) {
            ids.push(pid)
        }
        false
    })?;
    Ok(ids)
}
fn process_matches(name: &str, mut accept: impl FnMut(u32) -> bool) -> Result<bool> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    // SAFETY: read a process snapshot, initialize its entry size, then close
    // the owned snapshot on both success and error. The filter may query matching images.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
        let result = (|| {
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            Process32FirstW(snapshot, &mut entry)?;
            loop {
                if same_name(&entry.szExeFile, name) && accept(entry.th32ProcessID) {
                    return Ok(true);
                }
                match Process32NextW(snapshot, &mut entry) {
                    Ok(()) => (),
                    Err(e)
                        if e.code()
                            == windows::core::HRESULT::from_win32(ERROR_NO_MORE_FILES.0) =>
                    {
                        return Ok(false);
                    }
                    Err(e) => return Err(e),
                }
            }
        })();
        CloseHandle(snapshot)?;
        result
    }
}

#[test]
fn glass_basename_is_exact() {
    for (name, expected) in [
        ("GLASS.EXE", true),
        ("Glass.exe\0suffix", true),
        ("GlassV2.exe", false),
        ("OtherGlass.exe", false),
        ("Glass.exe.old", false),
    ] {
        assert_eq!(
            same_name(&name.encode_utf16().collect::<Vec<_>>(), "Glass.exe"),
            expected
        );
    }
}

/// System-wide compositor misses and drops. These do not identify a window.
pub fn frame_counts() -> Result<(u64, u64)> {
    let mut t = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    // SAFETY: DWM requires a null HWND and a writable size-tagged output.
    unsafe {
        DwmGetCompositionTimingInfo(HWND::default(), &mut t)?;
    }
    Ok((t.cFramesMissed, t.cFramesDropped))
}

/// Fullscreen and letterbox geometry on the containing monitor. The foreground
/// shell and ordinary maximized or captioned windows are filtered by the caller.
/// A window that only fills the room below the bar is no letterbox: its bands are equal.
fn covers(window: RECT, screen: RECT, frameless: bool) -> bool {
    if !area(window) || !area(screen) {
        return false;
    }
    let l = i64::from(window.left) - i64::from(screen.left);
    let r = i64::from(screen.right) - i64::from(window.right);
    let t = i64::from(window.top) - i64::from(screen.top);
    let b = i64::from(screen.bottom) - i64::from(window.bottom);
    if l <= 0 && r <= 0 && t <= 0 && b <= 0 {
        return true;
    }
    let size = |v: RECT| {
        (i128::from(v.right) - i128::from(v.left)) * (i128::from(v.bottom) - i128::from(v.top))
    };
    if !frameless || size(window) * 4 < size(screen) * 3 {
        return false;
    }
    let fills = |a: i64, b: i64| a.abs() <= 2 && b.abs() <= 2;
    let centered = |a: i64, b: i64| a >= -2 && b >= -2 && (a - b).abs() <= 2;
    (fills(l, r) && centered(t, b)) || (fills(t, b) && centered(l, r))
}

/// Decoder shared with glass-core for percent-escaped rows in V2 settings.
pub fn decode(text: &str, fields: usize) -> Vec<Vec<String>> {
    fn unescape(s: &str) -> String {
        let mut out = Vec::new();
        let mut bytes = s.as_bytes();
        while let Some((&b, rest)) = bytes.split_first() {
            bytes = rest;
            if b == b'%'
                && let [a, c, tail @ ..] = rest
                && let (Some(h), Some(l)) = ((*a as char).to_digit(16), (*c as char).to_digit(16))
            {
                out.push((16 * h + l) as u8);
                bytes = tail;
                continue;
            }
            out.push(b)
        }
        String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
    }
    text.split('|')
        .filter(|r| !r.is_empty() && r.split(',').count() == fields)
        .map(|r| r.split(',').map(unescape).collect())
        .collect()
}

/// Manual game entries use the same three columns as the bar and games library.
pub fn manual_games(settings: &str) -> Vec<String> {
    let text = crate::quick::value(settings.trim_start_matches('\u{feff}'), "games_manual")
        .unwrap_or_default();
    decode(text, 3)
        .into_iter()
        .filter_map(|row| row.into_iter().next())
        .filter(|name| !name.is_empty())
        .collect()
}

#[test]
fn manual_games_protect_windowed_custom_locations() {
    let games =
        manual_games("\u{feff}games_manual=Demo%2COne.exe,Game,A|Other%7CB.exe,,|invalid|,,\n");
    assert_eq!(games, ["Demo,One.exe", "Other|B.exe"]);
    assert!(game_path("demo,one.EXE", &games));
    assert!(!game_path("Demo.exe", &games));
    assert!(!game_path("Other|B.exe", &manual_games("")));
}

/// The owner's hand-added games from the settings, read at most every 5 s: the gate below is
/// asked often.
pub fn owner_games() -> Vec<String> {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Vec<String>)>> =
        std::sync::Mutex::new(None);
    let Ok(mut slot) = CACHE.lock() else {
        return Vec::new();
    };
    cached(&mut slot, std::time::Instant::now(), || {
        // Tests never read the real settings.
        if cfg!(test) {
            Vec::new()
        } else {
            manual_games(&crate::settings_text())
        }
    })
}
fn cached(
    slot: &mut Option<(std::time::Instant, Vec<String>)>,
    now: std::time::Instant,
    read: impl FnOnce() -> Vec<String>,
) -> Vec<String> {
    if let Some((at, games)) = slot
        && now.saturating_duration_since(*at) < std::time::Duration::from_secs(5)
    {
        return games.clone();
    }
    let games = read();
    *slot = Some((now, games.clone()));
    games
}
#[test]
fn hand_added_games_are_read_at_most_every_five_seconds() {
    let t = std::time::Instant::now();
    let at = |s| t + std::time::Duration::from_secs(s);
    let read = |name: &str| {
        let list = vec![name.to_string()];
        move || list
    };
    let mut slot = None;
    assert_eq!(cached(&mut slot, t, read("a")), ["a"]);
    assert_eq!(cached(&mut slot, at(4), read("b")), ["a"]);
    assert_eq!(cached(&mut slot, at(5), read("b")), ["b"]);
}

fn game_path(path: &str, manual: &[String]) -> bool {
    let path = path.to_lowercase();
    if path.contains(r"\steamapps\common\wallpaper_engine\")
        || path.contains(r"\epic games\launcher\")
    {
        return false;
    }
    [
        r"\steamapps\common\",
        r"\epic games\",
        r"\xboxgames\",
        r"\games\",
    ]
    .iter()
    .any(|d| path.contains(d))
        || manual
            .iter()
            .any(|p| !p.is_empty() && p.eq_ignore_ascii_case(&path))
}
/// A game, by install folder, owns the foreground (windowed or fullscreen).
pub fn game_foreground() -> bool {
    game_foreground_with(&owner_games())
}
/// Include windowed games explicitly selected by the owner.
pub fn game_foreground_with(manual: &[String]) -> bool {
    let mut pid = 0;
    // SAFETY: borrowed foreground handle, writable pid.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid != 0 && process_file(pid).is_ok_and(|name| game_path(&name, manual))
}
/// A screen-capture overlay (Win+Shift+S, Snipping Tool, Lightshot) owns the foreground: the
/// Dock steps aside so it is not drawn over the frozen screen (V1 Widgets.CaptureApp list).
/// Only the full-screen overlay counts, not Snipping Tool's editor window.
pub fn capture_overlay() -> bool {
    use windows::Win32::Graphics::Gdi::*;
    let mut pid = 0;
    let (mut rect, mut monitor) = (
        RECT::default(),
        MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        },
    );
    // SAFETY: borrowed foreground handle; writable pid, rect and monitor info.
    let covers = unsafe {
        let fg = GetForegroundWindow();
        GetWindowThreadProcessId(fg, Some(&mut pid));
        GetWindowRect(fg, &mut rect).is_ok()
            && GetMonitorInfoW(
                MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
            .as_bool()
    };
    let m = monitor.rcMonitor;
    (covers
        && pid != 0
        && rect.left <= m.left
        && rect.top <= m.top
        && rect.right >= m.right
        && rect.bottom >= m.bottom
        && process_file(pid).is_ok_and(|path| capture_tool(&path)))
        || sharex_picker()
}
/// ShareX 22.5's region picker (`ShareX.NativeOverlay`) never takes the front: any visible one
/// over the whole primary screen counts as a capture overlay.
fn sharex_picker() -> bool {
    use windows::Win32::Graphics::Gdi::*;
    let mut seen = [(false, RECT::default()); 16];
    let mut count = 0;
    let mut primary = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: class lookups and reads of borrowed handles; the monitor info is writable.
    unsafe {
        let mut after = None;
        while let Ok(h) =
            FindWindowExW(None, after, windows::core::w!("ShareX.NativeOverlay"), None)
        {
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            seen[count] = (IsWindowVisible(h).as_bool(), r);
            count += 1;
            after = Some(h);
            if count == seen.len() {
                break;
            }
        }
        if count == 0
            || !GetMonitorInfoW(
                MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
                &mut primary,
            )
            .as_bool()
        {
            return false;
        }
    }
    overlay_covers(&seen[..count], primary.rcMonitor)
}
fn overlay_covers(windows: &[(bool, RECT)], m: RECT) -> bool {
    windows.iter().any(|(visible, r)| {
        *visible && r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    })
}
#[test]
fn sharex_picker_over_the_screen() {
    let rect = |left, top, right, bottom| RECT {
        left,
        top,
        right,
        bottom,
    };
    let screen = rect(0, 0, 2880, 1800);
    // Over every screen (the virtual desktop), and only while visible.
    assert!(overlay_covers(
        &[(true, rect(-1920, 0, 2880, 1800))],
        screen
    ));
    assert!(!overlay_covers(&[(false, rect(0, 0, 2880, 1800))], screen));
    // A small or other-screen one is not the picker over the Dock's screen.
    assert!(!overlay_covers(&[(true, rect(0, 0, 800, 600))], screen));
    assert!(!overlay_covers(
        &[(true, rect(2880, 0, 4800, 1080))],
        screen
    ));
    assert!(overlay_covers(
        &[(false, screen), (true, rect(0, 0, 2880, 1800))],
        screen
    ));
    assert!(!overlay_covers(&[], screen));
}
fn capture_tool(path: &str) -> bool {
    let name = path
        .rsplit('\\')
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    [
        "screenclippinghost.exe",
        "snippingtool.exe",
        "screensketch.exe",
        "lightshot.exe",
        "lightshot64.exe",
        // The 22.5 region picker can also be a foreground form instead of NativeOverlay.
        "sharex.exe",
    ]
    .contains(&name.as_str())
}
#[test]
fn capture_tools() {
    assert!(capture_tool(r"C:\Apps\ShareX.EXE"));
    assert!(!capture_tool("NotShareX.exe"));
    assert!(capture_tool(
        r"C:\Windows\SystemApps\ScreenClippingHost.exe"
    ));
    assert!(capture_tool(
        r"C:\Program Files\WindowsApps\Microsoft.ScreenSketch_11\SnippingTool\SnippingTool.exe"
    ));
    assert!(!capture_tool(r"C:\x\chrome.exe") && !capture_tool(""));
}
pub fn process_file(pid: u32) -> Result<String> {
    use windows::{Win32::System::Threading::*, core::PWSTR};
    let mut name = [0u16; 4096];
    let mut len = name.len() as u32;
    // SAFETY: query-only access to the foreground image, closed before returning.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?;
        let query = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &mut len,
        );
        CloseHandle(process)?;
        query?;
    }
    Ok(String::from_utf16_lossy(&name[..len as usize]))
}

/// Windows' own word that something holds the screen: an exclusive-fullscreen D3D game
/// (it can slip past the window test). V1 rule: QUNS_BUSY was seen at a plain desktop and
/// presentation mode can stay on after a slideshow (which the window test catches anyway).
fn shell_holds(state: QUERY_USER_NOTIFICATION_STATE) -> bool {
    state == QUNS_RUNNING_D3D_FULL_SCREEN
}
/// Windows' own screen-sized borderless overlays (Win+V / emoji / touch keyboard host,
/// Start, Search, Alt+Tab, Task View): never a game themselves, so they keep the last answer.
fn shell_overlay(class: &str) -> bool {
    matches!(
        class,
        "Windows.UI.Core.CoreWindow"
            | "XamlExplorerHostIslandWindow"
            | "MultitaskingViewFrame"
            | "TaskSwitcherWnd"
            | "ForegroundStaging"
    )
}
/// The one-shot game gate for a popup nobody asked for (the shared backstop in
/// `Host::show_inactive`). Someone working in one of our own windows is not in a game,
/// unless the bar peeks over one: its menu has the front then.
pub fn game_holds_screen() -> bool {
    if over_game() {
        return true;
    }
    let mut pid = 0;
    // SAFETY: borrowed foreground handle, writable pid.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid != std::process::id()
        && Fullscreen::default()
            .active(&owner_games())
            .unwrap_or(false)
}

// ---- The menu bar peek over a game (the Windows key brings Start or Search forward).
// An owner-approved exception to the in-game rules (INGAME-POPUP-HANDOFF.md): no keyboard hook.

/// What has the front, as [`peek`] sees it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Front {
    /// Start or Search.
    Start,
    /// A window of this process, or an app's tray menu opened from the bar.
    Ours,
    /// No window (between two fronts).
    Nothing,
    /// Anything else, the game included.
    Other,
}
fn classify(null: bool, start: bool, staging: bool, own: bool, tray_menu: bool) -> Front {
    if null {
        Front::Nothing
    } else if start {
        Front::Start
    } else if staging {
        Front::Nothing
    } else if own || tray_menu {
        Front::Ours
    } else {
        Front::Other
    }
}
/// The Start or Search host, by its program file.
fn start_host(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or(path);
    [
        "startmenuexperiencehost.exe",
        "searchhost.exe",
        "searchapp.exe",
    ]
    .iter()
    .any(|host| name.eq_ignore_ascii_case(host))
}
/// A visible, uncloaked Start or Search window has the front.
pub fn start_front() -> bool {
    // SAFETY: borrowed foreground handle; writable pid and cloak value.
    unsafe {
        let fg = GetForegroundWindow();
        let (mut pid, mut cloak) = (0, 0u32);
        IsWindowVisible(fg).as_bool()
            && DwmGetWindowAttribute(fg, DWMWA_CLOAKED, (&raw mut cloak).cast(), 4).is_ok()
            && cloak == 0
            && GetWindowThreadProcessId(fg, Some(&mut pid)) != 0
            && process_file(pid).is_ok_and(|path| start_host(&path))
    }
}
/// The front for [`peek`]; `tray_menu`: a tray icon's menu opened from the bar is up.
pub fn front(tray_menu: bool) -> Front {
    let mut class = [0u16; 32];
    let mut pid = 0;
    // SAFETY: borrowed foreground handle, writable pid and class buffer.
    let (null, staging) = unsafe {
        let fg = GetForegroundWindow();
        GetWindowThreadProcessId(fg, Some(&mut pid));
        let n = GetClassNameW(fg, &mut class).max(0) as usize;
        (
            fg.0.is_null(),
            String::from_utf16_lossy(&class[..n]) == "ForegroundStaging",
        )
    };
    classify(
        null,
        start_front(),
        staging,
        pid == std::process::id(),
        tray_menu,
    )
}
/// An exclusive-fullscreen game: no window may go over it.
pub fn exclusive_game() -> bool {
    // SAFETY: read-only shell quiet-state query.
    unsafe { SHQueryUserNotificationState() }.is_ok_and(shell_holds)
}
/// Whether the bar shows over the game now. `was`: it does already; `hidden_game`: the bar is
/// hidden for a game (not for video); `pointer_on_ui`: on the bar or its open card (a click there
/// can close Start and hand the front back to the game).
pub fn peek(
    was: bool,
    hidden_game: bool,
    exclusive: bool,
    front: Front,
    pointer_on_ui: bool,
) -> bool {
    hidden_game
        && !exclusive
        && match front {
            Front::Start => true,
            Front::Ours | Front::Nothing => was,
            Front::Other => was && pointer_on_ui,
        }
}
static OVER_GAME: AtomicBool = AtomicBool::new(false);
/// Set by the bar only while its peek shows: the radio switches work over the game then, and
/// glass-ui may bring a menu forward.
pub fn set_over_game(on: bool) {
    OVER_GAME.store(on, Ordering::Release);
}
pub fn over_game() -> bool {
    OVER_GAME.load(Ordering::Acquire)
}
/// The window with the front now, for [`other_app_front`].
pub fn front_window() -> isize {
    // SAFETY: reads a borrowed handle's value.
    unsafe { GetForegroundWindow() }.0 as isize
}
/// False: the window's program runs with higher rights than ours, so Windows drops the keys and
/// wheel turns we send it. No window: true.
pub fn takes_input(window: isize) -> bool {
    let mut pid = 0;
    // SAFETY: a borrowed handle's value; a read-only query.
    unsafe { GetWindowThreadProcessId(HWND(window as _), Some(&mut pid)) };
    window == 0 || pid == 0 || dock::may_control(pid)
}
#[test]
fn no_window_takes_input() {
    assert!(takes_input(0));
}
/// Item 120: a captioned window of another program has the front, not the one that had it at
/// the click (`before`, an HWND value): the tray panel need not wait.
pub fn other_app_front(before: isize) -> bool {
    let mut pid = 0;
    // SAFETY: borrowed foreground handle; read-only style and pid queries.
    let (fg, visible, style) = unsafe {
        let fg = GetForegroundWindow();
        GetWindowThreadProcessId(fg, Some(&mut pid));
        (
            fg.0 as isize,
            IsWindowVisible(fg).as_bool(),
            GetWindowLongW(fg, GWL_STYLE) as u32,
        )
    };
    another_app(
        fg != before,
        pid != 0 && pid != std::process::id(),
        visible,
        style,
    )
}
fn another_app(changed: bool, other: bool, visible: bool, style: u32) -> bool {
    changed && other && visible && style & WS_CAPTION.0 == WS_CAPTION.0
}

/// What holds the screen, for the bar (V1 `bar_fullscreen`): over fullscreen video the bar may
/// keep a clock pill; a game, or any other fullscreen app, hides it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FullscreenKind {
    #[default]
    None,
    Video,
    Game,
}
/// A browser or video player (V1 MenuBar.VideoFront): its fullscreen is video, not a game.
/// Store apps run under ApplicationFrameHost and are told by their app id.
fn video_app(path: &str, app_id: &str) -> bool {
    let file = path.rsplit('\\').next().unwrap_or("").to_lowercase();
    let name = file.strip_suffix(".exe").unwrap_or(&file);
    if name == "applicationframehost" {
        let id = app_id.to_lowercase();
        return [
            "netflix",
            "zunevideo",
            "media.player",
            "disney",
            "primevideo",
            "amazonvideo",
            "youtube",
            "hulu",
            "plex",
        ]
        .iter()
        .any(|v| id.contains(v));
    }
    [
        "chrome",
        "msedge",
        "firefox",
        "brave",
        "opera",
        "vivaldi",
        "arc",
        "chromium",
        "thorium",
        "vlc",
        "mpc-hc",
        "mpc-hc64",
        "mpc-be",
        "mpc-be64",
        "potplayer",
        "potplayermini",
        "potplayermini64",
        "mpv",
        "kodi",
        "plex",
        "wmplayer",
        "stremio",
        "video.ui",
    ]
    .contains(&name)
}
/// Show one of our own no-activate windows over fullscreen video (the bar's clock pill, V1
/// MenuBar). `Host::show_inactive` stays hidden while anything holds the screen; only a
/// caller that got `FullscreenKind::Video` may use this, never over a game.
pub fn show_over_video(hwnd: HWND) {
    // SAFETY: the caller's own window, shown topmost without activation; a refusal changes nothing.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

/// The game gate: while it says true nothing of Glass pops up, takes focus, sits on top
/// or animates. One per surface loop; it remembers the last game for overlays.
#[derive(Default)]
pub struct Fullscreen {
    last: Option<HWND>,
    shell: Option<(HWND, std::time::Instant, bool)>,
}
fn primary_top(skip_topmost: bool) -> Option<HWND> {
    use windows::Win32::Graphics::Gdi::*;
    // SAFETY: read-only top-level Z-order walk bounded against changing windows.
    unsafe {
        let primary = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut h = GetTopWindow(None).ok()?;
        for _ in 0..512 {
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if IsWindowVisible(h).as_bool()
                && !IsIconic(h).as_bool()
                && ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT).0 == 0
                && (!skip_topmost || ex & WS_EX_TOPMOST.0 == 0)
                && MonitorFromWindow(h, MONITOR_DEFAULTTONULL) == primary
            {
                let mut class = [0u16; 128];
                let n = GetClassNameW(h, &mut class);
                let mut cloak = 0u32;
                if !matches!(
                    String::from_utf16_lossy(&class[..n as usize]).as_str(),
                    "WorkerW" | "Progman" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                ) && DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloak).cast(), 4).is_ok()
                    && cloak == 0
                {
                    return Some(h);
                }
            }
            h = GetWindow(h, GW_HWNDNEXT).ok()?;
        }
        None
    }
}
impl Fullscreen {
    /// Keep a visible fullscreen window hidden behind transient tool overlays.
    /// Observation only, including when focus is temporarily empty.
    /// Never `Err`: a window that closes mid-check keeps the last answer. (`Result` stays
    /// for callers in crates being edited elsewhere.)
    pub fn active(&mut self, manual: &[String]) -> Result<bool> {
        use windows::Win32::Graphics::Gdi::*;
        // SAFETY: borrowed foreground handle and read-only primary monitor query.
        let (fg, other) = unsafe {
            let fg = GetForegroundWindow();
            (
                fg,
                MonitorFromWindow(fg, MONITOR_DEFAULTTONULL)
                    != MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
            )
        };
        // The foreground may briefly be NULL during an overlay handoff. Detection
        // must never activate a cached HWND (it may now belong to another app).
        if fg.0.is_null() && self.held() {
            return Ok(true);
        }
        // Inspect both bands when focus is elsewhere or in a floating window.
        // SAFETY: borrowed window handles, read-only style queries.
        let floating = |h| unsafe {
            GetWindowLongW(h, GWL_EXSTYLE) as u32
                & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0
                != 0
        };
        if (other || floating(fg))
            && let Some(top) = primary_top(false)
        {
            if self.check(top, manual) {
                return Ok(true);
            }
            if floating(top)
                && let Some(normal) = primary_top(true)
                && self.check(normal, manual)
            {
                return Ok(true);
            }
        }
        Ok(self.check(fg, manual) || self.shell(fg))
    }
    /// `active`, and whether the holder is fullscreen video or a game. Windows' own
    /// exclusive-fullscreen state with no window seen, or a game folder, is always a game.
    pub fn kind(&mut self, manual: &[String]) -> FullscreenKind {
        if !self.active(manual).unwrap_or(true) {
            return FullscreenKind::None;
        }
        let Some(w) = self.last else {
            return FullscreenKind::Game;
        };
        let mut pid = 0;
        // SAFETY: borrowed handle, writable pid.
        unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
        let path = process_file(pid).unwrap_or_default();
        if !game_path(&path, manual) && video_app(&path, &dock::app_id(w).unwrap_or_default()) {
            FullscreenKind::Video
        } else {
            FullscreenKind::Game
        }
    }
    /// The last game window still shows.
    fn held(&self) -> bool {
        // SAFETY: borrowed handle, read-only state queries.
        self.last
            .is_some_and(|w| unsafe { IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool() })
    }
    /// Windows' state costs ~0.2 ms and loops ask on every event: asked again for a new
    /// front window or after 250 ms (V1).
    fn shell(&mut self, fg: HWND) -> bool {
        if let Some((h, at, held)) = self.shell
            && h == fg
            && at.elapsed() < std::time::Duration::from_millis(250)
        {
            return held;
        }
        // SAFETY: read-only shell quiet-state query.
        let held = unsafe { SHQueryUserNotificationState() }.is_ok_and(shell_holds);
        self.shell = Some((fg, std::time::Instant::now(), held));
        held
    }
    fn check(&mut self, fg: HWND, manual: &[String]) -> bool {
        use windows::Win32::Graphics::Gdi::*;
        // SAFETY: candidate handles are borrowed, all outputs are writable.
        unsafe {
            let ex = GetWindowLongW(fg, GWL_EXSTYLE) as u32;
            if fg.0.is_null()
                || ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT).0 != 0
            {
                return self.held();
            }
            let mut class = [0u16; 128];
            let len = GetClassNameW(fg, &mut class);
            let class = String::from_utf16_lossy(&class[..len as usize]);
            if matches!(class.as_str(), "WorkerW" | "Progman" | "Shell_TrayWnd") {
                self.last = None;
                return false;
            }
            if shell_overlay(&class) {
                return self.held();
            }
            let mut pid = 0;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            let style = GetWindowLongW(fg, GWL_STYLE) as u32;
            let borderless = style & WS_CAPTION.0 != WS_CAPTION.0;
            let fixed = style & WS_THICKFRAME.0 == 0;
            let mut rect = RECT::default();
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(
                MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
            .as_bool()
                || GetWindowRect(fg, &mut rect).is_err()
            {
                // The window closed mid-check: keep the last answer.
                return self.held();
            }
            let game = process_file(pid).is_ok_and(|name| game_path(&name, manual));
            let full = borderless
                && (fixed || !IsZoomed(fg).as_bool())
                && covers(rect, monitor.rcMonitor, fixed);
            self.last = (game || full).then_some(fg);
            self.last.is_some()
        }
    }
}
#[test]
fn closed_window_keeps_the_last_answer() {
    // SAFETY: the desktop window always exists; read-only.
    let shown = unsafe { GetDesktopWindow() };
    let mut f = Fullscreen {
        last: Some(shown),
        ..Default::default()
    };
    // A handle that no longer names a window (closed between two queries).
    let gone = HWND(0x7fff_fff0 as *mut _);
    assert!(f.check(gone, &[]));
    assert_eq!(f.last, Some(shown));
    assert!(!Fullscreen::default().check(gone, &[]));
}
#[test]
fn fullscreen_rules() {
    let screen = RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1200,
    };
    assert!(covers(screen, screen, true));
    let letter = RECT {
        top: 60,
        bottom: 1140,
        ..screen
    };
    assert!(covers(letter, screen, true));
    assert!(!covers(letter, screen, false));
    // The bar's strip stays free: a borderless or maximised window as large as the work area.
    let work = RECT { top: 60, ..screen };
    assert!(!covers(work, screen, true) && !covers(work, screen, false));
    assert!(!covers(RECT { top: 120, ..screen }, screen, true));
    // A maximised window's hidden frame sticks out on every side but the bar's.
    let maximised = RECT {
        left: screen.left - 8,
        top: 52,
        right: screen.right + 8,
        bottom: screen.bottom + 8,
    };
    assert!(!covers(maximised, screen, true) && !covers(maximised, screen, false));
    assert!(!covers(RECT { top: 301, ..screen }, screen, true));
    assert!(!covers(
        RECT {
            top: 60,
            bottom: 1197,
            ..screen
        },
        screen,
        true
    ));
    assert!(game_path(r"C:\Games\Demo\app.exe", &[]));
    assert!(!game_path(r"C:\Epic Games\Launcher\app.exe", &[]));
    assert!(game_path("Demo", &["demo".into()]));
}
#[test]
fn shell_states() {
    assert!(
        shell_holds(QUNS_RUNNING_D3D_FULL_SCREEN),
        "exclusive fullscreen game"
    );
    assert!(
        !shell_holds(QUNS_PRESENTATION_MODE),
        "V1: can stay on with no slideshow"
    );
    assert!(!shell_holds(QUNS_BUSY), "reported at a plain desktop");
    assert!(!shell_holds(QUNS_ACCEPTS_NOTIFICATIONS));
    assert!(!shell_holds(QUNS_QUIET_TIME));
}
#[test]
fn shell_answer_is_kept_for_the_same_window() {
    let fg = HWND(7 as _);
    let mut gate = Fullscreen {
        shell: Some((fg, std::time::Instant::now(), true)),
        ..Default::default()
    };
    // A fake held state stands for a running game: no query, no window.
    assert!(gate.shell(fg));
}
#[test]
fn shell_overlays_are_not_games() {
    // TextInputHost's CoreWindow (Win+V, emoji) is borderless and screen-sized: seen live.
    assert!(shell_overlay("Windows.UI.Core.CoreWindow"));
    assert!(shell_overlay("XamlExplorerHostIslandWindow"));
    assert!(!shell_overlay("Chrome_WidgetWin_1") && !shell_overlay("UnrealWindow"));
}
#[test]
fn video_is_not_a_game() {
    assert!(video_app(
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        ""
    ));
    assert!(video_app(r"C:\Program Files\VideoLAN\VLC\VLC.EXE", ""));
    assert!(video_app(
        r"C:\Windows\System32\ApplicationFrameHost.exe",
        "4DF9E0F8.Netflix_mcm4njqhnhss8!Netflix.App"
    ));
    assert!(!video_app(
        r"C:\Windows\System32\ApplicationFrameHost.exe",
        "Microsoft.WindowsCalculator"
    ));
    assert!(!video_app(r"C:\Games\Demo\demo.exe", "") && !video_app("", ""));
    assert_eq!(FullscreenKind::default(), FullscreenKind::None);
}
#[test]
fn a_name_reader_hears_no_pointer_moves() {
    let moves = |m| {
        WindowEvents::ranges(m)
            .iter()
            .any(|r| (r.0..=r.1).contains(&EVENT_OBJECT_LOCATIONCHANGE))
    };
    assert!(moves(true) && !moves(false));
    assert!(
        WindowEvents::ranges(false)
            .iter()
            .any(|r| (r.0..=r.1).contains(&EVENT_OBJECT_NAMECHANGE))
    );
}
#[test]
fn the_peek_starts_only_from_start_and_keeps_only_under_the_pointer() {
    use Front::*;
    for was in [false, true] {
        for pointer in [false, true] {
            for front in [Start, Ours, Nothing, Other] {
                assert!(!peek(was, false, false, front, pointer), "no hidden game");
                assert!(!peek(was, true, true, front, pointer), "exclusive");
            }
            assert!(peek(was, true, false, Start, pointer));
            assert_eq!(peek(was, true, false, Ours, pointer), was);
            assert_eq!(peek(was, true, false, Nothing, pointer), was);
            assert_eq!(peek(was, true, false, Other, pointer), was && pointer);
        }
    }
}
#[test]
fn only_start_and_search_start_the_peek() {
    for path in [
        r"C:\Windows\SystemApps\x\StartMenuExperienceHost.exe",
        r"C:\Windows\SystemApps\x\SearchHost.exe",
        r"C:\Windows\SystemApps\x\SearchApp.EXE",
    ] {
        assert!(start_host(path), "{path}");
    }
    for path in [r"C:\x\TextInputHost.exe", r"C:\x\MySearchHost.exe", ""] {
        assert!(!start_host(path), "{path}");
    }
}
#[test]
fn the_front_is_named_in_order() {
    assert_eq!(classify(true, false, false, false, false), Front::Nothing);
    assert_eq!(classify(false, true, false, false, true), Front::Start);
    assert_eq!(classify(false, false, true, false, false), Front::Nothing);
    assert_eq!(classify(false, false, false, true, false), Front::Ours);
    assert_eq!(classify(false, false, false, false, true), Front::Ours);
    assert_eq!(classify(false, false, false, false, false), Front::Other);
}
#[test]
fn the_peek_flag_is_off_until_set() {
    assert!(!over_game());
    set_over_game(true);
    assert!(over_game());
    set_over_game(false);
    assert!(!over_game());
}
#[test]
fn only_another_apps_window_ends_the_tray_hold() {
    let caption = WS_CAPTION.0;
    assert!(another_app(true, true, true, caption));
    assert!(
        !another_app(false, true, true, caption),
        "still the same window"
    );
    assert!(!another_app(true, false, true, caption), "ours");
    assert!(!another_app(true, true, false, caption), "hidden owner");
    assert!(!another_app(true, true, true, WS_POPUP.0), "a menu");
}
#[test]
fn a_peek_keeps_the_game_gate_shut() {
    // Our own bar menu has the front then; hot corners and stacks must still see a game.
    set_over_game(true);
    let game = game_holds_screen();
    set_over_game(false);
    assert!(game);
}
