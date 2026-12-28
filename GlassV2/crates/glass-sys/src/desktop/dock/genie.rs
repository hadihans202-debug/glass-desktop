//! Own one input-transparent DWM destination for the lifetime of a flight.
use super::*;
use windows::{Win32::Graphics::Gdi::*, core::w};
/// The genie traverses the full curve in 270 ms both ways. The 300 ms end-to-end
/// budget includes creating the thumbnail and Windows acknowledging SC_RESTORE.
/// Using the same speed also keeps the velocity magnitude on reversal.
const FLIGHT_SECONDS: f32 = 0.270;
/// V1's dive goes in over 300 ms and comes back at the genie's pace.
fn flight_seconds(dive: bool, restore: bool) -> f32 {
    if dive && !restore {
        0.300
    } else {
        FLIGHT_SECONDS
    }
}
fn animation(set: Option<i32>) -> Result<i32> {
    let mut info = ANIMATIONINFO {
        cbSize: size_of::<ANIMATIONINFO>() as u32,
        iMinAnimate: set.unwrap_or_default(),
    };
    // SAFETY: valid sized input/output. No profile persistence or broadcast.
    unsafe {
        SystemParametersInfoW(
            if set.is_some() {
                SPI_SETANIMATION
            } else {
                SPI_GETANIMATION
            },
            info.cbSize,
            Some((&raw mut info).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
    }
    Ok(info.iMinAnimate)
}
#[cfg(test)]
fn marker() -> Result<std::path::PathBuf> {
    Ok(std::env::temp_dir().join(format!("glass-flight-{}.restore", std::process::id())))
}
#[cfg(not(test))]
fn marker() -> Result<std::path::PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or(E_FAIL)?;
    Ok(std::path::PathBuf::from(base).join(r"GlassV2\Dock\minimize.restore"))
}
/// Undo what the marker says Glass held back: Windows' animation everywhere, or one window's.
/// Everywhere only while the user's `saved` setting has it on.
fn recover(
    path: &std::path::Path,
    saved: bool,
    mut state: impl FnMut(Option<i32>) -> Result<i32>,
    window: impl FnOnce(isize, u32),
) -> Result<()> {
    let old = match std::fs::read(path) {
        Ok(bytes) if bytes == 1i32.to_le_bytes() => 1,
        Ok(bytes) if bytes.len() == 12 => {
            let (id, pid) = bytes.split_at(8);
            window(
                i64::from_le_bytes(id.try_into().unwrap_or_default()) as isize,
                u32::from_le_bytes(pid.try_into().unwrap_or_default()),
            );
            return std::fs::remove_file(path).map_err(|_| E_FAIL.into());
        }
        Ok(_) => {
            let _ = std::fs::remove_file(path);
            return Ok(());
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(E_FAIL.into()),
    };
    if saved && state(None)? == 0 {
        state(Some(old))?;
    }
    std::fs::remove_file(path).map_err(|_| E_FAIL.into())
}
fn still_enabled() -> bool {
    use windows::Win32::System::Registry::*;
    let mut buf = [0u16; 4];
    let mut bytes = 8;
    // SAFETY: fixed user preference and bounded REG_SZ output.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Control Panel\Desktop\WindowMetrics"),
            w!("MinAnimate"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .is_ok()
            && buf == [49, 0, 0, 0]
    }
}
pub fn recover_animation() -> Result<()> {
    warm_overlay();
    recover(&marker()?, still_enabled(), animation, animate_window)
}
/// Does Windows itself play a minimise now? (Off for a moment by our own hand is not off.)
pub fn windows_animates() -> bool {
    !matches!(animation(None), Ok(0)) || marker().is_ok_and(|p| p.exists())
}
/// Who plays a minimise or a restore: Glass flies what the Dock started. Of one started by the
/// window's own button, a key or the taskbar it hears when Windows is already playing it: a
/// flight on top is the ghost, so only with Windows' animation switched off does Glass fly it.
pub fn glass_flies(from_dock: bool, windows_animates: bool) -> bool {
    from_dock || !windows_animates
}
/// Windows' own transitions of one window. Works for another process's window (measured on
/// 26300: S_OK, the minimise is gone in a frame instead of 160 ms, and turned on again the
/// moment the window is down or back it does not play late; the next one plays as ever).
// shortcut: Windows does not tell whether an app switched its own off; that one gets them on
// after a flight, remember such apps if one shows up.
fn transitions(h: HWND, off: bool) -> Result<()> {
    let off = windows::core::BOOL::from(off);
    // SAFETY: a size-matched BOOL attribute; a stale handle is refused.
    unsafe {
        DwmSetWindowAttribute(
            h,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&raw const off).cast(),
            size_of_val(&off) as u32,
        )
    }
}
fn animate_window(id: isize, pid: u32) {
    let h = HWND(id as _);
    if matches_pid(h, pid) {
        let _ = transitions(h, false);
    }
}
static DOWN: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());
unsafe extern "system" fn went_down(
    _: HWINEVENTHOOK,
    _: u32,
    h: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object == 0 && child == 0 {
        note_down(
            &mut DOWN.lock().unwrap_or_else(|e| e.into_inner()),
            h.0 as isize,
        );
    }
}
/// Win+D sends a crowd: only the first few matter.
fn note_down(list: &mut Vec<isize>, h: isize) {
    if list.len() < 8 && !list.contains(&h) {
        list.push(h)
    }
}
/// Windows that were minimised since the last call, by any button or key.
pub fn take_minimised() -> Vec<isize> {
    std::mem::take(&mut *DOWN.lock().unwrap_or_else(|e| e.into_inner()))
}
/// Hears of every minimise (`take_minimised`); it changes nothing in Windows. Create and drop it
/// on a thread that pumps messages.
pub struct MinimiseWatch(HWINEVENTHOOK);
impl MinimiseWatch {
    pub fn start() -> Result<Self> {
        // SAFETY: a read-only callback that keeps a handle; unhooked on drop.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_MINIMIZESTART,
                EVENT_SYSTEM_MINIMIZESTART,
                None,
                Some(went_down),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.0.is_null() {
            return Err(E_FAIL.into());
        }
        Ok(Self(hook))
    }
}
impl Drop for MinimiseWatch {
    fn drop(&mut self) {
        // SAFETY: sole owner of the hook, same thread.
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
        take_minimised();
    }
}
#[test]
fn a_crowd_of_minimised_windows_stays_short() {
    let mut list = Vec::new();
    for h in [5, 5, 1, 2, 3, 4, 6, 7, 8, 9, 10] {
        note_down(&mut list, h);
    }
    assert_eq!(list, [5, 1, 2, 3, 4, 6, 7, 8]);
}
/// Windows' own animation held back from just before a flight's command until its window has
/// changed: for that window alone or, if that is refused, everywhere. The marker undoes it, on
/// drop or at the next start.
struct Pause {
    marker: Option<std::path::PathBuf>,
    everywhere: bool,
    /// Whether the window was minimised at the start.
    iconic: bool,
    since: Instant,
}
impl Pause {
    fn start(h: HWND, pid: u32) -> Result<Self> {
        let mut pause = Self {
            marker: None,
            everywhere: false,
            // SAFETY: read-only check of a revalidated handle.
            iconic: unsafe { IsIconic(h).as_bool() },
            since: Instant::now(),
        };
        // (nothing to hold back when the user has it off)
        if animation(None)? != 0 && pause.window(h, pid).is_err() {
            pause.everywhere()?;
        }
        Ok(pause)
    }
    /// The marker first, so that nothing is held back without a way back.
    fn mark(&mut self, bytes: &[u8]) -> Result<()> {
        let path = marker()?;
        std::fs::create_dir_all(path.parent().ok_or(E_FAIL)?).map_err(|_| E_FAIL)?;
        let written = std::fs::write(&path, bytes);
        self.marker = Some(path);
        written.map_err(|_| E_FAIL.into())
    }
    fn window(&mut self, h: HWND, pid: u32) -> Result<()> {
        let mut bytes = (h.0 as i64).to_le_bytes().to_vec();
        bytes.extend(pid.to_le_bytes());
        self.mark(&bytes)?;
        transitions(h, true)
    }
    fn everywhere(&mut self) -> Result<()> {
        self.everywhere = true;
        self.mark(&1i32.to_le_bytes())?;
        animation(Some(0)).map(|_| ())
    }
    /// A restored window's own is held back till its still has gone (Windows played the end of
    /// its zoom under it).
    fn needed(&self, iconic: bool) -> bool {
        self.iconic && !self.everywhere
            || still_needed(iconic != self.iconic, self.everywhere, self.since.elapsed())
    }
}
/// A busy app holds back the other windows' animations 150 ms at most, its own till the flight ends.
fn still_needed(changed: bool, everywhere: bool, waited: Duration) -> bool {
    !changed && (!everywhere || waited < Duration::from_millis(150))
}
impl Drop for Pause {
    fn drop(&mut self) {
        if let Some(p) = &self.marker {
            let _ = recover(p, true, animation, animate_window);
        }
    }
}
#[test]
fn one_animation_for_every_change() {
    let (dock, elsewhere) = (true, false);
    for (change, from, animates, glass) in [
        ("Dock click or menu, minimise", dock, true, true),
        ("Dock click or menu, restore", dock, true, true),
        ("Dock, Windows' animation off", dock, false, true),
        ("title bar, Win+Down or taskbar", elsewhere, true, false),
        ("Win+D", elsewhere, true, false),
        ("title bar, Windows' animation off", elsewhere, false, true),
    ] {
        assert_eq!(glass_flies(from, animates), glass, "{change}");
    }
    // Maximise and restore-down stay Windows' own: Glass hears only of minimising, and holds
    // the animation back nowhere but in a flight.
    let source = include_str!("genie.rs");
    assert_eq!(source.matches(concat!("EVENT_SYSTEM_", "M")).count(), 2);
    assert_eq!(
        source
            .matches(concat!("EVENT_SYSTEM_", "MINIMIZESTART,"))
            .count(),
        2
    );
    assert_eq!(source.matches(concat!("Pause::", "start(")).count(), 2);
    assert_eq!(source.matches(concat!("animation(", "Some(0))")).count(), 1);
}
#[test]
fn the_pause_ends_when_the_window_has_changed() {
    let ms = Duration::from_millis;
    for everywhere in [false, true] {
        assert!(still_needed(false, everywhere, ms(0)));
        assert!(!still_needed(true, everywhere, ms(5)), "at once");
    }
    assert!(
        !still_needed(false, true, ms(150)),
        "the others wait no longer"
    );
    assert!(still_needed(false, false, ms(400)), "the window's own");
    let held = |iconic| Pause {
        marker: None,
        everywhere: false,
        iconic,
        since: Instant::now(),
    };
    assert!(
        held(true).needed(false),
        "a restore: till its still has gone"
    );
    assert!(!held(false).needed(true), "a minimise: at once");
}
/// The marker is the way back: gone means undone.
#[test]
fn the_pause_is_always_put_back() -> Result<()> {
    let (own, pid, path) = (Overlay::create()?, std::process::id(), marker()?);
    let held = || -> Result<Pause> {
        let mut pause = Pause {
            marker: None,
            everywhere: false,
            iconic: false,
            since: Instant::now(),
        };
        pause.window(own.0, pid)?;
        assert!(path.exists());
        Ok(pause)
    };
    drop(held()?);
    assert!(!path.exists(), "the end of a flight");
    let hold = std::panic::AssertUnwindSafe(|| {
        let _pause = held().expect("held");
        panic!("mid-flight")
    });
    assert!(std::panic::catch_unwind(hold).is_err());
    assert!(!path.exists(), "a panic");
    // Glass stopped mid-flight: nothing is dropped, the next start finds the marker.
    std::mem::forget(held()?);
    recover_animation()?;
    assert!(!path.exists(), "the next start");
    // Refused or gone: no window is held back, and no marker stays.
    let gone = Overlay::create()?.0;
    let mut pause = held()?;
    assert!(pause.window(gone, pid).is_err());
    drop(pause);
    assert!(!path.exists(), "the app closed");
    Ok(())
}
#[test]
fn interrupted_preference() -> std::io::Result<()> {
    let path = std::env::temp_dir().join(format!("glass-pref-{}", std::process::id()));
    for bytes in [&b""[..], b"bad"] {
        std::fs::write(&path, bytes)?;
        recover(&path, true, |_| panic!("invalid marker"), |_, _| panic!()).expect("ignore");
        assert!(!path.exists());
    }
    for (mut state, expected) in [(0, 1), (1, 1), (2, 2)] {
        std::fs::write(&path, 1i32.to_le_bytes())?;
        let live = |set: Option<i32>| {
            state = set.unwrap_or(state);
            Ok(state)
        };
        recover(&path, true, live, |_, _| panic!("no window")).expect("recover");
        assert_eq!(state, expected);
        assert!(!path.exists());
    }
    // Switched off by the user since: it stays off.
    std::fs::write(&path, 1i32.to_le_bytes())?;
    recover(&path, false, |_| panic!("the user's choice"), |_, _| {}).expect("left off");
    assert!(!path.exists());
    // One window's: that window gets its own back, the setting is not touched.
    let mut bytes = (-7i64).to_le_bytes().to_vec();
    bytes.extend(70u32.to_le_bytes());
    std::fs::write(&path, bytes)?;
    let mut back = None;
    let window = |id, pid| back = Some((id, pid));
    recover(&path, true, |_| panic!("one window only"), window).expect("window");
    assert_eq!(back, Some((-7, 70)));
    assert!(!path.exists());
    Ok(())
}
// Reuse only our empty destination on its creating UI thread. The thumbnail
// is unregistered before the destination can return here (field drop order).
thread_local! { static SPARE: std::cell::Cell<Option<Overlay>> = const { std::cell::Cell::new(None) }; }
struct Overlay(HWND);
impl Overlay {
    fn create() -> Result<Self> {
        // SAFETY: input-transparent, hidden static window owned by this thread.
        unsafe {
            let overlay = Overlay(CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )?);
            SetLayeredWindowAttributes(overlay.0, COLORREF(0), 255, LWA_ALPHA)?;
            Ok(overlay)
        }
    }
}
fn warm_overlay() {
    SPARE.with(|s| s.set(s.take().or_else(|| Overlay::create().ok())));
}
struct Destination(Option<Overlay>);
impl Drop for Destination {
    fn drop(&mut self) {
        if let Some(overlay) = self.0.take() {
            // SAFETY: only recycle our own HWND after removing its source.
            if unsafe {
                SetWindowPos(
                    overlay.0,
                    Some(HWND_NOTOPMOST),
                    0,
                    0,
                    1,
                    1,
                    SWP_HIDEWINDOW | SWP_NOACTIVATE,
                )
            }
            .is_ok()
            {
                let _ = SPARE.try_with(|s| s.set(Some(overlay)));
            }
        }
    }
}
impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: this thread owns the destination, never the thumbnail source.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
fn shape(a: RECT, b: RECT, p: f32) -> RECT {
    let t = p.clamp(0., 1.);
    let t = t * t * (3. - 2. * t);
    let blend = |x: i32, y: i32| (x as f32 + (y - x) as f32 * t).round() as i32;
    RECT {
        left: blend(a.left, b.left),
        top: blend(a.top, b.top),
        right: blend(a.right, b.right),
        bottom: blend(a.bottom, b.bottom),
    }
}
/// V1 `MinimizeFx.Genie`, p = 0 the window .. 1 the icon: it narrows first, then its
/// bottom heads for the icon, then it flattens, in stages that each ease in and out, and
/// fades only at the end (255 to 130). `side`: -1 a left Dock, 0 bottom, 1 right.
fn dive(win: RECT, icon: RECT, p: f32, side: i32) -> (RECT, u8) {
    // Worked out with the Dock's edge down (V1 `Turn` and `Back`).
    let turn = |r: RECT| {
        let [l, t, r, b] = [r.left, r.top, r.right, r.bottom].map(|v| v as f32);
        match side {
            0 => [l, t, r, b],
            1.. => [t, l, b, r],
            _ => [t, -r, b, -l],
        }
    };
    let (a, b) = (turn(win), turn(icon));
    let stage = |from: f32, to: f32| {
        let x = ((p - from) / (to - from)).clamp(0., 1.);
        if x < 0.5 {
            4. * x * x * x
        } else {
            1. - (-2. * x + 2.).powi(3) / 2.
        }
    };
    let lerp = |x: f32, y: f32, t: f32| x + (y - x) * t;
    let w = lerp(a[2] - a[0], b[2] - b[0], stage(0., 0.7));
    let h = lerp(a[3] - a[1], b[3] - b[1], stage(0.25, 1.));
    let cx = lerp((a[0] + a[2]) / 2., (b[0] + b[2]) / 2., stage(0., 0.85));
    let bottom = lerp(a[3], b[3], stage(0.1, 1.));
    let [l, t, r, bottom] = [cx - w / 2., bottom - h, cx + w / 2., bottom];
    let [left, top, right, bottom] = match side {
        0 => [l, t, r, bottom],
        1.. => [t, l, bottom, r],
        _ => [-bottom, l, -t, r],
    }
    .map(|v| v.round() as i32);
    (
        RECT {
            left,
            top,
            right,
            bottom,
        },
        lerp(255., 130., stage(0.55, 1.)).round() as u8,
    )
}
/// A minimise keeps its first pose while the real window is still up: a second, shrinking copy
/// beside it would show. A busy app gets 150 ms.
fn holding(restore: bool, iconic: bool, waited: Duration) -> bool {
    !restore && !iconic && waited < Duration::from_millis(150)
}
/// After a restore was posted without a [`Still`]: the live copy stays until the window is back
/// and has had 70 ms to draw (V1 `MinimizeFx`), at most 250 ms.
fn keep(iconic: bool, since_post: Duration, since_shown: Option<Duration>) -> bool {
    let drawn = since_shown.is_some_and(|t| t >= Duration::from_millis(70));
    since_post < Duration::from_millis(250) && (iconic || !drawn)
}
/// The still covers the restored window until it has painted, 700 ms at most.
fn covers(
    iconic: bool,
    since_post: Duration,
    since_shown: Option<Duration>,
    painted: bool,
) -> bool {
    // (100 ms for an app that draws past Windows' own paint messages, as browsers do)
    let drawn = !iconic && painted && since_shown.is_some_and(|t| t >= Duration::from_millis(100));
    since_post < Duration::from_millis(700) && !drawn
}
/// The still's opacity on its way out: 120 ms, None once it is gone.
fn fading(since: Duration) -> Option<u8> {
    let t = since.as_secs_f32() / 0.120;
    (t < 1.).then(|| ((1. - t) * 255.).round() as u8)
}
/// Nothing left to paint in the window or its children (Windows tells it of any app's window).
fn painted(h: HWND) -> bool {
    unsafe extern "system" fn child(h: HWND, left: LPARAM) -> windows::core::BOOL {
        // SAFETY: the counter outlives this synchronous enumeration; read-only queries.
        unsafe {
            let left = &mut *(left.0 as *mut (u32, bool));
            left.0 -= 1;
            left.1 &= !IsWindowVisible(h).as_bool() || !GetUpdateRect(h, None, false).as_bool();
            (left.0 > 0 && left.1).into()
        }
    }
    let mut left = (64u32, true);
    // SAFETY: as above.
    unsafe {
        if GetUpdateRect(h, None, false).as_bool() {
            return false;
        }
        let _ = EnumChildWindows(Some(h), Some(child), LPARAM((&raw mut left) as isize));
    }
    left.1
}
/// Largest window that gets a still: 64 MB, only for the end of a flight.
const STILL_PIXELS: i64 = 16 << 20;
/// A frozen picture of the landed copy. The copy itself is live and turns blank when a restored
/// app repaints late. Nothing is kept while a window is down: Windows holds its last picture,
/// which the flight shows at full size right before the restore is posted.
// shortcut: where the Dock lies over the window its own picture is in the still, blurred under
// the Dock's glass for the hold; take it from a window capture if that ever shows.
struct Still(Overlay);
impl Still {
    fn take(at: RECT, below: Option<HWND>) -> Result<Self> {
        let (w, h) = (at.right - at.left, at.bottom - at.top);
        if i64::from(w) * i64::from(h) > STILL_PIXELS {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: an input-transparent window of this thread; every GDI object is released here
        // (Windows keeps its own copy of the layered picture).
        unsafe {
            let still = Self(Overlay(CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_LAYERED,
                w!("STATIC"),
                None,
                WS_POPUP,
                at.left,
                at.top,
                w,
                h,
                None,
                None,
                None,
                None,
            )?));
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let picture = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(mem, picture.into());
            let shown =
                BitBlt(mem, 0, 0, w, h, Some(screen), at.left, at.top, SRCCOPY).and_then(|()| {
                    UpdateLayeredWindow(
                        still.0.0,
                        None,
                        None,
                        Some(&SIZE { cx: w, cy: h }),
                        Some(mem),
                        Some(&POINT::default()),
                        COLORREF(0),
                        Some(&blend(255)),
                        ULW_ALPHA,
                    )
                });
            SelectObject(mem, old);
            let _ = DeleteObject(picture.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            shown?;
            stack(still.0.0, below)?;
            Ok(still)
        }
    }
    fn fade(&self, opacity: u8) -> Result<()> {
        // SAFETY: our own layered window; only its opacity changes.
        unsafe {
            UpdateLayeredWindow(
                self.0.0,
                None,
                None,
                None,
                None,
                None,
                COLORREF(0),
                Some(&blend(opacity)),
                ULW_ALPHA,
            )
        }
    }
}
fn blend(opacity: u8) -> BLENDFUNCTION {
    BLENDFUNCTION {
        SourceConstantAlpha: opacity,
        ..Default::default()
    }
}
/// Shows one of our copies on top, or right under the Dock: a restored window comes up behind it.
fn stack(h: HWND, below: Option<HWND>) -> Result<()> {
    let keep = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    // SAFETY: our own windows on their thread. Topmost first: only then does the second call
    // leave it among the topmost ones.
    unsafe {
        SetWindowPos(
            h,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            keep | if below.is_none() {
                SWP_SHOWWINDOW
            } else {
                Default::default()
            },
        )?;
        if below.is_some() {
            SetWindowPos(h, below, 0, 0, 0, 0, keep | SWP_SHOWWINDOW)?;
        }
    }
    Ok(())
}
/// Whether the landed copy may be pictured: not a window that asks to stay out of captures, and
/// not during a call or a recording. Asked beside the flight, it reads devices.
fn ask_still(h: HWND) -> std::sync::mpsc::Receiver<bool> {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut affinity = 0;
    // SAFETY: read-only query of a revalidated handle.
    if unsafe { GetWindowDisplayAffinity(h, &mut affinity) }.is_ok() && affinity == 0 {
        std::thread::spawn(move || {
            let _com = crate::status::Worker::new();
            let _ = tx.send(!crate::pilot_data::capture_in_use());
        });
    }
    rx
}
/// Where a window stood when a flight minimised it. Windows only tells where it goes when it is
/// not snapped (`normal`).
struct Minimised {
    key: (isize, u32),
    shown: RECT,
    normal: RECT,
}
/// The real place a minimised window comes back to, unless it is maximised or was moved since.
fn pick(saved: &[Minimised], key: (isize, u32), normal: RECT, maximized: bool) -> Option<RECT> {
    let known = |s: &&Minimised| !maximized && s.key == key && s.normal == normal;
    saved.iter().find(known).map(|s| s.shown)
}
static MINIMISED: std::sync::Mutex<Vec<Minimised>> = std::sync::Mutex::new(Vec::new());
/// [`source_bounds`], remembering a window's place as it goes down and using it on the way back.
fn flight_bounds(h: HWND, app: &AppWindow, restore: bool) -> Result<RECT> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: read-only queries of a revalidated handle, sized output.
    let iconic = unsafe {
        GetWindowPlacement(h, &mut placement)?;
        IsIconic(h).as_bool()
    };
    let (key, normal) = ((app.id, app.pid), placement.rcNormalPosition);
    let maximized = placement.flags.contains(WPF_RESTORETOMAXIMIZED);
    let mut saved = MINIMISED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if iconic && let Some(shown) = pick(&saved, key, normal, maximized) {
        return Ok(shown);
    }
    let shown = source_bounds(h)?;
    if !restore && !iconic {
        remember(&mut saved, Minimised { key, shown, normal });
    }
    Ok(shown)
}
fn remember(saved: &mut Vec<Minimised>, item: Minimised) {
    saved.retain(|s| s.key != item.key);
    if saved.len() == 32 {
        saved.remove(0);
    }
    saved.push(item);
}
/// Where the front window stands: its own minimise button says nothing before it is down, and
/// Windows forgets a snapped place. Call it when windows moved; reads no names or text.
pub fn remember_front() {
    // SAFETY: read-only queries of a borrowed handle, sized output.
    unsafe {
        let h = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if pid == 0
            || pid == std::process::id()
            || IsIconic(h).as_bool()
            || GetWindowPlacement(h, &mut placement).is_err()
        {
            return;
        }
        let Ok(shown) = source_bounds(h) else { return };
        remember(
            &mut MINIMISED.lock().unwrap_or_else(|e| e.into_inner()),
            Minimised {
                key: (h.0 as isize, pid),
                shown,
                normal: placement.rcNormalPosition,
            },
        );
    }
}
/// The thumbnail at `p`: the plain genie, or the dive turned for `side`.
fn place(thumb: &Thumbnail, full: RECT, icon: RECT, p: f32, side: Option<i32>) -> Result<()> {
    let (rect, opacity, flags) = match side {
        None => (shape(full, icon, p), 255, DWM_TNP_RECTDESTINATION),
        Some(side) => {
            let (rect, opacity) = dive(full, icon, p, side);
            (rect, opacity, DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY)
        }
    };
    // SAFETY: one registered thumbnail retained until after this call.
    unsafe {
        DwmUpdateThumbnailProperties(
            thumb.0,
            &DWM_THUMBNAIL_PROPERTIES {
                dwFlags: flags,
                rcDestination: rect,
                opacity,
                ..Default::default()
            },
        )?;
    }
    Ok(())
}
pub struct Flight {
    thumb: Thumbnail,
    overlay: Destination,
    /// The window's place on the screen.
    window: RECT,
    /// The Dock: a restore flies behind it.
    dock: Option<HWND>,
    allowed: std::sync::mpsc::Receiver<bool>,
    still: Option<Still>,
    /// The still is on its way out since then.
    fading: Option<Instant>,
    pause: Option<Pause>,
    source: AppWindow,
    /// A minimise on its first pose since then (see `holding`).
    held: Option<Instant>,
    posted: Option<Instant>,
    /// The restored window was first seen back.
    shown: Option<Instant>,
    full: RECT,
    icon: RECT,
    started: Instant,
    from: f32,
    restore: bool,
    dive: Option<i32>,
}
impl Drop for Flight {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}
impl Flight {
    /// `dock`: the Dock's window, which a restored window comes up behind.
    pub fn start(
        app: &AppWindow,
        target: [i32; 4],
        restore: bool,
        dock: Option<HWND>,
    ) -> Result<Self> {
        Self::open(app, target, restore, dock, None)
    }
    /// V1's dive for a Dock on `side` (-1 left, 0 bottom, 1 right).
    pub fn dive(
        app: &AppWindow,
        target: [i32; 4],
        restore: bool,
        dock: Option<HWND>,
        side: i32,
    ) -> Result<Self> {
        Self::open(app, target, restore, dock, Some(side))
    }
    fn open(
        app: &AppWindow,
        target: [i32; 4],
        restore: bool,
        dock: Option<HWND>,
        dive: Option<i32>,
    ) -> Result<Self> {
        let h = app.checked()?;
        let [x, y, width, height] = target;
        if width < 1 || height < 1 {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: all outputs are stack owned. The overlay does not activate,
        // redirect, paint, take input or capture any desktop pixels.
        unsafe {
            let r = flight_bounds(h, app, restore)?;
            if r.right - r.left < 80 || r.bottom - r.top < 40 {
                return Err(E_INVALIDARG.into());
            }
            let left = x.min(r.left);
            let top = y.min(r.top);
            let w = r.right.max(x + width) - left;
            let height_all = r.bottom.max(y + height) - top;
            if w > 16384 || height_all > 16384 {
                return Err(E_INVALIDARG.into());
            }
            let overlay = SPARE.with(|slot| slot.take()).map_or_else(
                || {
                    let new = Overlay::create()?;
                    // One frame first: a copy put on a window Windows has not composed yet
                    // never shows (measured), and the still would picture what lies behind.
                    DwmFlush()?;
                    Ok(new)
                },
                Ok::<_, windows::core::Error>,
            )?;
            let full = RECT {
                left: r.left - left,
                right: r.right - left,
                top: r.top - top,
                bottom: r.bottom - top,
            };
            let icon = RECT {
                left: x - left,
                right: x + width - left,
                top: y - top,
                bottom: y + height - top,
            };
            // Submit a changed first pose before posting the real command.
            let mut timing = DWM_TIMING_INFO {
                cbSize: size_of::<DWM_TIMING_INFO>() as u32,
                ..Default::default()
            };
            DwmGetCompositionTimingInfo(HWND::default(), &mut timing)?;
            let advance = (timing.rateRefresh.uiDenominator as f32
                / timing.rateRefresh.uiNumerator.max(1) as f32)
                .clamp(0.003, 0.016)
                / flight_seconds(dive.is_some(), restore);
            let from = if restore { 1. - advance } else { advance };
            let thumb = Thumbnail::new(overlay.0, h, shape(full, icon, from))?;
            if dive.is_some() {
                place(&thumb, full, icon, from, dive)?;
            }
            SetWindowPos(
                overlay.0,
                Some(HWND_TOPMOST),
                left,
                top,
                w,
                height_all,
                SWP_NOACTIVATE,
            )?;
            stack(overlay.0, dock.filter(|_| restore))?;
            // Last thing before the caller's command; a restore posts its own at the end.
            let pause = if restore {
                None
            } else {
                Some(Pause::start(h, app.pid)?)
            };
            Ok(Self {
                thumb,
                overlay: Destination(Some(overlay)),
                window: r,
                dock,
                allowed: ask_still(h),
                still: None,
                fading: None,
                pause,
                source: app.clone(),
                held: (!restore).then(Instant::now),
                posted: None,
                shown: None,
                full,
                icon,
                started: Instant::now(),
                from,
                restore,
                dive,
            })
        }
    }
    /// Bringing the window back (its landing takes a still of the screen).
    pub fn restores(&self) -> bool {
        self.restore
    }
    fn position(&self) -> f32 {
        if self.held.is_some() {
            return self.from;
        }
        let seconds = flight_seconds(self.dive.is_some(), self.restore);
        let step = self.started.elapsed().as_secs_f32() / seconds;
        (self.from + if self.restore { -step } else { step }).clamp(0., 1.)
    }
    /// Starts the clock again: whatever the caller did since `start` (Mission Control hides its
    /// overview under the flight) is not cut from the flight.
    pub fn begin(&mut self) {
        self.started = Instant::now();
    }
    pub fn reverse(&mut self, app: &AppWindow, restore: bool) -> bool {
        if !self.matches(app) || self.posted.is_some() {
            return false;
        }
        if restore == self.restore {
            return true;
        }
        self.from = self.position();
        self.started = Instant::now();
        self.held = (!restore).then_some(self.started);
        self.restore = restore;
        if let Some(o) = &self.overlay.0 {
            let _ = stack(o.0, self.dock.filter(|_| restore));
        }
        true
    }
    pub fn matches(&self, app: &AppWindow) -> bool {
        (self.source.id, self.source.pid) == (app.id, app.pid)
    }
    pub fn finish(&mut self) -> Result<()> {
        if self.restore && self.posted.is_none() {
            self.source.perform(Command::Restore)?;
            self.posted = Some(Instant::now());
        }
        Ok(())
    }
    pub fn update(&mut self) -> Result<bool> {
        // SAFETY: read-only check of the handle this flight was opened with.
        let iconic = unsafe { IsIconic(HWND(self.source.id as _)).as_bool() };
        if self.pause.as_ref().is_some_and(|p| !p.needed(iconic)) {
            self.pause = None;
        }
        if let Some(since) = self.held {
            if holding(self.restore, iconic, since.elapsed()) {
                return Ok(true);
            }
            self.held = None;
            self.started = Instant::now();
        }
        let pose = self.pose();
        if matches!(pose, Ok(true)) {
            return Ok(true);
        }
        if self.restore && self.posted.is_none() {
            // (the old one first: its end would undo the new one)
            self.pause = None;
            // (asked when the flight began; a slow first answer is worth a few frames at rest)
            if self.allowed.recv_timeout(Duration::from_millis(50)) == Ok(true) {
                // SAFETY: waits for the landed copy to be on the screen, no arguments.
                unsafe {
                    DwmFlush()?;
                    DwmFlush()?;
                }
                self.still = Still::take(self.window, self.dock).ok();
            }
            let pause = Pause::start(self.source.checked()?, self.source.pid);
            self.finish()?;
            // Not held back: Windows plays this restore, without our copy.
            self.pause = Some(pause?);
        }
        pose?;
        // The window command is asynchronous. Keep the overlay until the source
        // processes it, bounded for busy applications.
        let Some(posted) = self.posted else {
            return Ok(false);
        };
        self.source.checked()?;
        // SAFETY: as above, after the command.
        let iconic = unsafe { IsIconic(HWND(self.source.id as _)).as_bool() };
        // Under a still the clock starts at the first paint: Windows calls a window painted when
        // its app begins to draw, not when the picture is there.
        let painted = self.still.is_none() || painted(HWND(self.source.id as _));
        if !iconic && painted {
            self.shown.get_or_insert_with(Instant::now);
        }
        let shown = self.shown.map(|t| t.elapsed());
        let Some(still) = &self.still else {
            return Ok(keep(iconic, posted.elapsed(), shown));
        };
        if self.fading.is_none() {
            if covers(iconic, posted.elapsed(), shown, painted) {
                return Ok(true);
            }
            // The real window shows through from here, not the live copy.
            self.thumb.set_opacity(0)?;
            self.fading = Some(Instant::now());
        }
        let opacity = self.fading.and_then(|t| fading(t.elapsed()));
        still.fade(opacity.unwrap_or(0))?;
        Ok(opacity.is_some())
    }
    fn pose(&self) -> Result<bool> {
        if self.still.is_some() {
            return Ok(false);
        }
        let p = self.position();
        // The exact end pose too: a restore's copy stays on it until the window has drawn.
        place(&self.thumb, self.full, self.icon, p, self.dive)?;
        Ok(p != if self.restore { 0. } else { 1. })
    }
}
#[test]
fn exact_endpoints() {
    let a = RECT {
        left: 20,
        top: 10,
        right: 700,
        bottom: 500,
    };
    let b = RECT {
        left: 610,
        top: 750,
        right: 650,
        bottom: 790,
    };
    assert_eq!(shape(a, b, 0.), a);
    assert_eq!(shape(a, b, 1.), b);
    assert_eq!(shape(a, b, 0.25), shape(b, a, 0.75));
}
#[test]
fn a_minimise_waits_for_the_real_window() {
    let ms = Duration::from_millis;
    assert!(holding(false, false, ms(0)) && holding(false, false, ms(149)));
    assert!(!holding(false, true, ms(5)), "the window is minimised");
    assert!(!holding(false, false, ms(150)), "a busy app gets 150 ms");
    assert!(!holding(true, true, ms(0)) && !holding(true, false, ms(0)));
}
#[test]
fn the_copy_stays_until_the_restored_window_has_drawn() {
    let ms = Duration::from_millis;
    assert!(keep(true, ms(200), None), "still minimised");
    assert!(keep(false, ms(20), Some(ms(0))) && keep(false, ms(100), Some(ms(69))));
    assert!(!keep(false, ms(100), Some(ms(70))));
    assert!(!keep(true, ms(250), None) && !keep(false, ms(250), Some(ms(10))));
}
#[test]
fn a_still_covers_the_restored_window_until_it_has_painted() {
    let ms = Duration::from_millis;
    assert!(covers(true, ms(300), None, true), "still minimised");
    assert!(
        covers(false, ms(200), Some(ms(190)), false),
        "blank: not a frame of it shows"
    );
    assert!(
        covers(false, ms(60), Some(ms(50)), true),
        "a browser may lie"
    );
    assert!(!covers(false, ms(120), Some(ms(100)), true));
    assert!(!covers(false, ms(700), Some(ms(690)), false), "a hung app");
    assert_eq!(
        [0, 60, 119].map(|n| fading(ms(n))),
        [Some(255), Some(128), Some(2)]
    );
    assert_eq!(fading(ms(120)), None);
}
#[test]
fn a_restore_comes_up_behind_the_dock() -> Result<()> {
    // Empty, input-transparent windows: nothing shows.
    let (dock, copy) = (Overlay::create()?, Overlay::create()?);
    stack(dock.0, None)?;
    stack(copy.0, Some(dock.0))?;
    unsafe extern "system" fn list(h: HWND, all: LPARAM) -> windows::core::BOOL {
        // SAFETY: the list outlives this synchronous enumeration.
        unsafe { (*(all.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    // (one snapshot: a walk from window to window ends early when another app closes one)
    let mut all = Vec::<HWND>::new();
    // SAFETY: as above; read-only queries.
    unsafe {
        EnumWindows(Some(list), LPARAM((&raw mut all) as isize))?;
        let place = |h| all.iter().position(|w| *w == h);
        assert!(place(dock.0) < place(copy.0), "under the Dock");
        assert!(place(dock.0).is_some());
        // The copy stays in the Dock's own band. (Windows sometimes refuses 'topmost' to these
        // empty test windows, about 3 runs in 4 inside the full suite: then both are refused.)
        let top = |h| GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        assert_eq!(top(copy.0), top(dock.0), "left the Dock's band");
    }
    Ok(())
}
#[test]
fn a_snapped_window_comes_back_where_it_was() {
    let rect = |left, top, right, bottom| RECT {
        left,
        top,
        right,
        bottom,
    };
    let (half, normal) = (rect(0, 0, 1440, 1700), rect(300, 200, 1500, 1000));
    let saved = [Minimised {
        key: (7, 70),
        shown: half,
        normal,
    }];
    assert_eq!(pick(&saved, (7, 70), normal, false), Some(half));
    assert_eq!(pick(&saved, (7, 70), normal, true), None, "maximised");
    assert_eq!(
        pick(&saved, (7, 71), normal, false),
        None,
        "a reused handle"
    );
    assert_eq!(pick(&saved, (7, 70), half, false), None, "moved since");
}
#[test]
fn dive_goes_in_at_v1s_pace() {
    assert_eq!(flight_seconds(true, false), 0.300);
    assert_eq!(flight_seconds(true, true), 0.270);
    assert_eq!(flight_seconds(false, false), 0.270);
    assert_eq!(flight_seconds(false, true), 0.270);
}
#[test]
fn dive_is_v1s_genie_on_every_edge() {
    let rect = |left: i32, top: i32, w: i32, h: i32| RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    };
    let window = rect(0, 84, 2880, 1716);
    for (side, icon) in [
        (0, rect(1400, 1700, 96, 96)),
        (-1, rect(8, 900, 96, 96)),
        (1, rect(2776, 900, 96, 96)),
    ] {
        assert_eq!(dive(window, icon, 0., side), (window, 255), "{side}");
        assert_eq!(dive(window, icon, 1., side), (icon, 130), "{side}");
        // Half way along the Dock's edge it has narrowed much more than it has flattened.
        let (half, alpha) = dive(window, icon, 0.5, side);
        let [w, h] = [half.right - half.left, half.bottom - half.top].map(|v| v as f32);
        let [along, up] = if side == 0 {
            [w / 2880., h / 1716.]
        } else {
            [h / 1716., w / 2880.]
        };
        assert!(along < up && alpha == 255, "{side}: {along} {up} {alpha}");
        // No jumps: no edge outruns the steepest stage (3x its average speed).
        let mut last = window;
        for i in 1..=1000 {
            let (r, _) = dive(window, icon, i as f32 / 1000., side);
            let step = [
                r.left - last.left,
                r.right - last.right,
                r.top - last.top,
                r.bottom - last.bottom,
            ];
            assert!(step.iter().all(|d| d.abs() <= 16), "{side} {i}: {step:?}");
            last = r;
        }
    }
}
#[test]
#[ignore = "quiet desktop only, owned fixture"]
fn flight_fixture() -> Result<()> {
    a_restore_shows_no_blank_frame()?;
    // The real Dock prepares its empty destination during startup.
    warm_overlay();
    let original = animation(None)?;
    let mut t = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    // SAFETY: both the source and the destination are disposable windows
    // created and destroyed on this thread. Only numeric timings escape.
    unsafe {
        DwmGetCompositionTimingInfo(HWND::default(), &mut t)?;
        let hz = t.rateRefresh.uiNumerator as f64 / t.rateRefresh.uiDenominator as f64;
        let (ready, rx) = std::sync::mpsc::sync_channel(1);
        let (stop, quit) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || -> Result<()> {
            let test = Overlay(CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP | WS_BORDER,
                180,
                180,
                320,
                180,
                None,
                None,
                None,
                None,
            )?);
            let _ = ShowWindow(test.0, SW_SHOWNOACTIVATE);
            let pid = std::process::id();
            let app = AppWindow {
                id: test.0.0 as isize,
                pid,
                path: process_file(pid)?,
                aumid: None,
                minimized: false,
                foreground: false,
                tucked: false,
            };
            ready.send(app).expect("fixture");
            while let Err(std::sync::mpsc::TryRecvError::Empty) = quit.try_recv() {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        });
        let app = rx.recv().expect("source");
        DwmFlush()?;
        let mut valid = true;
        for mode in 0..3 {
            let reverse = mode == 1;
            DwmFlush()?;
            let before = frame_counts()?;
            DwmGetCompositionTimingInfo(HWND::default(), &mut t)?;
            let frame = t.cRefresh;
            let submitted = t.cFrameSubmitted;
            let composed = t.cFrame;
            let vsync = t.qpcVBlank;
            let start = Instant::now();
            let mut flight = Flight::start(&app, [490, 450, 48, 48], reverse, None)?;
            let setup = start.elapsed().as_secs_f64() * 1000.;
            DwmGetCompositionTimingInfo(HWND::default(), &mut t)?;
            let elapsed_frames = t.cRefresh.saturating_sub(frame);
            let submitted = t.cFrameSubmitted.saturating_sub(submitted);
            let composed = t.cFrame.saturating_sub(composed);
            let vsync = t.qpcVBlank.saturating_sub(vsync) as f64 / t.qpcRefreshPeriod as f64;
            // DWM may queue multiple compositions in a single scanout.
            // Check elapsed vblank periods for submission readiness only.
            valid &= vsync.is_finite() && vsync <= 1.05;
            if !reverse {
                app.perform(Command::Minimize)?;
            }
            let mut n = 0;
            let mut first = 0.;
            while flight.update()? {
                if (reverse || mode == 2 && n >= 10) && flight.posted.is_none() {
                    assert!(IsIconic(app.checked()?).as_bool())
                }
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                DwmFlush()?;
                if n == 0 {
                    first = start.elapsed().as_secs_f64() * 1000.;
                }
                n += 1;
                if mode == 2 && n == 10 {
                    assert!(flight.reverse(&app, true));
                }
            }
            assert_eq!(IsIconic(app.checked()?).as_bool(), mode == 0);
            drop(flight);
            let total = start.elapsed().as_secs_f64() * 1000.;
            let after = frame_counts()?;
            let missed = after.0.saturating_sub(before.0);
            let drops = after.1.saturating_sub(before.1);
            assert_eq!(animation(None)?, original);
            println!(
                "mode={mode} submitted={submitted} composed={composed} vblank_delta={vsync:.2} setup_refreshes={elapsed_frames} hz={hz:.2} setup_ms={setup:.2} first_flush_ms={first:.2} total_ms={total:.2} updates={n} missed={missed} dropped={drops} restored=true"
            );
            valid &= setup < 1000. / hz
                // The flight, plus the hold until the window is down or back and drawn.
                && total <= 700.
                && (mode == 2 || total >= 250.)
                && missed + drops == 0;
        }
        // Losing the Dock scene during a reverse flight must not lose the command.
        app.perform(Command::Minimize)?;
        let until = Instant::now() + Duration::from_secs(1);
        while !IsIconic(app.checked()?).as_bool() && Instant::now() < until {
            DwmFlush()?;
        }
        assert!(IsIconic(app.checked()?).as_bool());
        drop(Flight::start(&app, [490, 450, 48, 48], true, None)?);
        let until = Instant::now() + Duration::from_secs(1);
        while IsIconic(app.checked()?).as_bool() && Instant::now() < until {
            DwmFlush()?;
        }
        assert!(!IsIconic(app.checked()?).as_bool());
        assert_eq!(animation(None)?, original);
        drop(stop);
        thread.join().expect("source thread")?;
        assert!(valid);
    }
    Ok(())
}
/// On the screen, with a window of our own that paints 160 ms late over a black background: from
/// the landed copy to the painted window, no black frame.
#[cfg(test)]
fn a_restore_shows_no_blank_frame() -> Result<()> {
    use windows::Win32::UI::HiDpi::*;
    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // SAFETY: the test window's own messages and paint.
        unsafe {
            if m != WM_PAINT {
                return DefWindowProcW(h, m, w, l);
            }
            std::thread::sleep(Duration::from_millis(160));
            let mut p = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut p);
            let red = CreateSolidBrush(COLORREF(0x2030ff));
            let all = RECT {
                left: 0,
                top: 0,
                right: 900,
                bottom: 900,
            };
            FillRect(dc, &all, red);
            let _ = DeleteObject(red.into());
            let _ = EndPaint(h, &p);
            LRESULT(0)
        }
    }
    // SAFETY: a disposable window on its own thread, and one screen pixel over it.
    unsafe {
        let aware = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: w!("GlassLatePaint"),
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                ..Default::default()
            };
            RegisterClassW(&class);
            let own = Overlay(
                CreateWindowExW(
                    WS_EX_NOACTIVATE,
                    class.lpszClassName,
                    w!(""),
                    WS_OVERLAPPEDWINDOW,
                    180,
                    180,
                    420,
                    280,
                    None,
                    None,
                    None,
                    None,
                )
                .expect("window"),
            );
            let _ = ShowWindow(own.0, SW_SHOWNOACTIVATE);
            tx.send(own.0.0 as isize).expect("test");
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() && m.message != WM_APP {
                DispatchMessageW(&m);
            }
        });
        let h = HWND(rx.recv().expect("window") as _);
        std::thread::sleep(Duration::from_millis(400));
        let pid = std::process::id();
        let app = AppWindow {
            id: h.0 as isize,
            pid,
            path: process_file(pid)?,
            aumid: None,
            minimized: false,
            foreground: false,
            tucked: false,
        };
        let screen = GetDC(None);
        let pixel = || GetPixel(screen, 300, 350).0;
        let seen = pixel() == 0x2030ff;
        let _ = ShowWindowAsync(h, SW_SHOWMINNOACTIVE);
        std::thread::sleep(Duration::from_millis(500));
        let mut flight = Flight::start(&app, [600, 500, 48, 48], true, None)?;
        let mut frames = vec![];
        let mut stills = 0;
        while flight.update()? {
            DwmFlush()?;
            if flight.posted.is_some() {
                frames.push(pixel());
                stills += usize::from(flight.still.is_some());
            }
        }
        drop(flight);
        DwmFlush()?;
        frames.push(pixel());
        ReleaseDC(None, screen);
        let _ = PostMessageW(Some(h), WM_APP, WPARAM(0), LPARAM(0));
        thread.join().expect("source");
        SetThreadDpiAwarenessContext(aware);
        println!("seen={seen} stills={stills} frames={frames:06x?}");
        // (nothing to see behind a lock screen, or a still not allowed during a call)
        if seen && stills > 0 {
            assert!(frames.iter().all(|&p| p == 0x2030ff), "{frames:06x?}");
        }
    }
    Ok(())
}
