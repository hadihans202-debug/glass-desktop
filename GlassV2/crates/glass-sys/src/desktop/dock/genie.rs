//! Own one input-transparent DWM destination for the lifetime of a flight.
use super::*;
use windows::core::w;
/// Both directions traverse the full curve in 270 ms. The 300 ms end-to-end
/// budget includes creating the thumbnail and Windows acknowledging SC_RESTORE.
/// Using the same speed also keeps the velocity magnitude on reversal.
const FLIGHT_SECONDS: f32 = 0.270;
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
fn recover(
    path: &std::path::Path,
    mut state: impl FnMut(Option<i32>) -> Result<i32>,
) -> Result<()> {
    let old = match std::fs::read(path) {
        Ok(bytes) if bytes == 1i32.to_le_bytes() => 1,
        Ok(_) => {
            let _ = std::fs::remove_file(path);
            return Ok(());
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(E_FAIL.into()),
    };
    if state(None)? == 0 {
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
    recover(&marker()?, |v| {
        if still_enabled() { animation(v) } else { Ok(1) }
    })
}
struct Original(Option<std::path::PathBuf>);
impl Original {
    fn pause() -> Result<Self> {
        use std::io::Write;
        let old = animation(None)?;
        if old == 0 {
            return Ok(Self(None));
        }
        if old != 1 {
            return Err(E_INVALIDARG.into());
        }
        let path = marker()?;
        std::fs::create_dir_all(path.parent().ok_or(E_FAIL)?).map_err(|_| E_FAIL)?;
        let mut file = std::fs::File::create(&path).map_err(|_| E_FAIL)?;
        let written = file
            .write_all(&old.to_le_bytes())
            .and_then(|_| file.sync_data());
        drop(file);
        if written.is_err() || animation(Some(0)).is_err() {
            let _ = std::fs::remove_file(path);
            return Err(E_FAIL.into());
        }
        Ok(Self(Some(path)))
    }
}
impl Drop for Original {
    fn drop(&mut self) {
        if let Some(p) = &self.0 {
            let _ = recover(p, animation);
        }
    }
}
#[test]
fn interrupted_preference() -> std::io::Result<()> {
    let path = std::env::temp_dir().join(format!("glass-pref-{}", std::process::id()));
    for bytes in [&b""[..], b"bad"] {
        std::fs::write(&path, bytes)?;
        recover(&path, |_| panic!("invalid marker")).expect("ignore");
        assert!(!path.exists());
    }
    for (mut state, expected) in [(0, 1), (1, 1), (2, 2)] {
        std::fs::write(&path, 1i32.to_le_bytes())?;
        recover(&path, |set| {
            if let Some(value) = set {
                state = value
            }
            Ok(state)
        })
        .expect("recover");
        assert_eq!(state, expected);
        assert!(!path.exists());
    }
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
pub struct Flight {
    thumb: Thumbnail,
    _overlay: Destination,
    _orig_minanimate: Original,
    source: AppWindow,
    posted: Option<Instant>,
    full: RECT,
    icon: RECT,
    started: Instant,
    from: f32,
    restore: bool,
}
impl Drop for Flight {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}
impl Flight {
    pub fn start(app: &AppWindow, target: [i32; 4], restore: bool) -> Result<Self> {
        let h = app.checked()?;
        let [x, y, width, height] = target;
        if width < 1 || height < 1 {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: all outputs are stack owned. The overlay does not activate,
        // redirect, paint, take input or capture any desktop pixels.
        unsafe {
            let r = source_bounds(h)?;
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
            let overlay = SPARE
                .with(|slot| slot.take())
                .map_or_else(Overlay::create, Ok)?;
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
                / FLIGHT_SECONDS;
            let from = if restore { 1. - advance } else { advance };
            let thumb = Thumbnail::new(overlay.0, h, shape(full, icon, from))?;
            SetWindowPos(
                overlay.0,
                Some(HWND_TOPMOST),
                left,
                top,
                w,
                height_all,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            )?;
            let original = Original::pause()?;
            Ok(Self {
                thumb,
                _overlay: Destination(Some(overlay)),
                _orig_minanimate: original,
                source: app.clone(),
                posted: None,
                full,
                icon,
                started: Instant::now(),
                from,
                restore,
            })
        }
    }
    fn position(&self) -> f32 {
        let step = self.started.elapsed().as_secs_f32() / FLIGHT_SECONDS;
        (self.from + if self.restore { -step } else { step }).clamp(0., 1.)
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
        self.restore = restore;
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
        let pose = self.pose();
        if matches!(pose, Ok(true)) {
            return Ok(true);
        }
        self.finish()?;
        pose?;
        // The window command is asynchronous. Keep the overlay and original
        // preference guard until the source processes it, bounded for busy applications.
        if self
            .posted
            .is_some_and(|t| t.elapsed() < Duration::from_millis(150))
        {
            let h = self.source.checked()?;
            // SAFETY: read-only check of this flight's revalidated handle.
            return Ok(unsafe { IsIconic(h).as_bool() });
        }
        Ok(false)
    }
    fn pose(&self) -> Result<bool> {
        let p = self.position();
        if p == if self.restore { 0. } else { 1. } {
            return Ok(false);
        }
        // SAFETY: one registered thumbnail retained until after this call.
        unsafe {
            DwmUpdateThumbnailProperties(
                self.thumb.0,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION,
                    rcDestination: shape(self.full, self.icon, p),
                    ..Default::default()
                },
            )?;
        }
        Ok(true)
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
#[ignore = "quiet desktop only, owned fixture"]
fn flight_fixture() -> Result<()> {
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
            let mut flight = Flight::start(&app, [490, 450, 48, 48], reverse)?;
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
                && total <= 300.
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
        drop(Flight::start(&app, [490, 450, 48, 48], true)?);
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
