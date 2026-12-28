use super::{
    gpu::{Gpu, Over, Uniform},
    scene::Scene,
};
use std::path::Path;
use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::{Result, w},
};

pub(super) struct Owned(pub(super) HWND);
impl Owned {
    fn valid(&self) -> bool {
        // SAFETY: query only. Explorer can destroy its child before our worker exits.
        unsafe {
            GetWindowThreadProcessId(self.0, None)
                == windows::Win32::System::Threading::GetCurrentThreadId()
        }
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: only the child created on this thread, never an Explorer window.
        unsafe {
            if self.valid() {
                let _ = DestroyWindow(self.0);
            }
        }
    }
}
pub(super) struct Panel {
    pub(super) gpu: Gpu,
    window: Owned,
    width: i32,
    height: i32,
    shown: bool,
}
impl Panel {
    pub(super) fn open(scene: Scene, path: Option<&Path>) -> Result<Self> {
        // SAFETY: locate the existing Explorer desktop. Never move its icons,
        // request WorkerW creation, alter wallpaper settings or claim focus.
        unsafe {
            let shell = GetShellWindow();
            if shell.is_invalid() {
                return Err(E_FAIL.into());
            }
            let icons = FindWindowExW(Some(shell), None, w!("SHELLDLL_DefView"), None)?;
            let worker = FindWindowExW(Some(shell), None, w!("WorkerW"), None)?;
            let mut rect = RECT::default();
            GetClientRect(shell, &mut rect)?;
            let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            if rect.right != width
                || rect.bottom != height
                || width <= 0
                || height <= 0
                || i64::from(width) * i64::from(height) > 9_000_000
            {
                return Err(E_FAIL.into());
            }
            if GetParent(worker)? != shell || GetParent(icons)? != shell {
                return Err(E_FAIL.into());
            }
            let window = Owned(CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                w!("STATIC"),
                None,
                WS_CHILD | WS_CLIPSIBLINGS | WS_DISABLED,
                0,
                0,
                width,
                height,
                Some(shell),
                None,
                None,
                None,
            )?);
            SetWindowPos(
                window.0,
                Some(icons),
                0,
                0,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOSENDCHANGING,
            )?;
            let gpu = Gpu::new(Some(window.0), width as u32, height as u32, scene, path)?;
            Ok(Self {
                gpu,
                window,
                width,
                height,
                shown: false,
            })
        }
    }
    pub(super) fn trim(&self) {
        self.gpu.trim();
    }
    pub(super) fn pump(&self) -> Result<()> {
        // SAFETY: pump only the owned child's messages. Fail closed on desktop changes.
        unsafe {
            let h = self.window.0;
            if !self.window.valid()
                || GetSystemMetrics(SM_CXSCREEN) != self.width
                || GetSystemMetrics(SM_CYSCREEN) != self.height
            {
                return Err(E_FAIL.into());
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(h), 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return Err(E_FAIL.into());
                }
                DispatchMessageW(&msg);
            }
            Ok(())
        }
    }
    pub(super) fn draw(&mut self, p: Uniform, over: Over, sync: u32) -> Result<()> {
        self.pump()?;
        self.gpu.draw(p, over, sync)?;
        // SAFETY: show only our valid child and keep the desktop icons above it.
        unsafe {
            let h = self.window.0;
            if !self.shown {
                let icons = FindWindowExW(Some(GetParent(h)?), None, w!("SHELLDLL_DefView"), None)?;
                SetWindowPos(
                    h,
                    Some(icons),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE | SWP_SHOWWINDOW,
                )?;
                if GetWindow(h, GW_HWNDPREV)? != icons {
                    return Err(E_FAIL.into());
                }
                self.shown = true;
            }
            Ok(())
        }
    }
}

#[test]
#[ignore = "shows a temporary owned desktop wallpaper"]
fn velvet_live_layer() -> crate::Result<()> {
    use std::time::{Duration, Instant};
    use windows::Win32::UI::HiDpi::*;
    let _worker = glass_sys::status::Worker::new()?;
    let settings = glass_core::shared()?;
    let path = std::path::PathBuf::from(std::env::var_os("VELVET_IMAGE").ok_or("image")?);
    assert!(!glass_sys::desktop::game_holds_screen());
    // SAFETY: only the current dedicated test thread changes DPI awareness.
    let _dpi = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let base = glass_sys::sample()?;
    let mut panel = Panel::open(Scene::Velvet, Some(&path))?;
    let mut state = super::State::read(&settings, glass_sys::status::power().ok().as_ref());
    let fps = state.fps;
    if fps == 0 {
        let light = if state.dim { 0.67 } else { 1. };
        panel.draw(state.velvet(0., light, panel.gpu.fit), Over::default(), 1)?;
        panel.pump()?;
        eprintln!("velvet still; timed animation skipped");
        return Ok(());
    }
    let count = (fps * 12) as usize;
    let mut phase = 0f32;
    let mut shown = state;
    assert_eq!((panel.width, panel.height), (2880, 1800));
    let start = Instant::now();
    let mut times = Vec::with_capacity(count);
    for i in 0..count {
        if i % fps as usize == 0 {
            assert!(!glass_sys::desktop::game_holds_screen());
            state = super::State::read(&settings, glass_sys::status::power().ok().as_ref());
        }
        std::thread::sleep(
            (start + Duration::from_secs_f64(i as f64 / fps as f64))
                .saturating_duration_since(Instant::now()),
        );
        assert_eq!(state.fps, fps, "power change during timing");
        shown = super::transition(shown, state, 1. / fps as f32);
        phase += shown.amp / 0.42 / fps as f32 * if fps == 12 { 0.65 } else { 1. };
        panel.draw(shown.velvet(phase, 1., panel.gpu.fit), Over::default(), 1)?;
        times.push(start.elapsed());
        // SAFETY: only Z-order and visibility of our own child are checked.
        unsafe {
            let h = panel.window.0;
            assert!(IsWindowVisible(h).as_bool() && GetForegroundWindow() != h);
            let shell = GetShellWindow();
            assert_eq!(GetParent(h)?, shell);
            assert_eq!(
                GetWindow(h, GW_HWNDPREV)?,
                FindWindowExW(Some(shell), None, w!("SHELLDLL_DefView"), None)?
            );
        }
    }
    let end = glass_sys::sample()?;
    let mut gaps: Vec<_> = times
        .windows(2)
        .map(|p| (p[1] - p[0]).as_micros())
        .collect();
    gaps.sort_unstable();
    eprintln!(
        "velvet live frames={} late_1_5_frames={} median_us={} p95_us={} resident_delta={} private_delta={} cpu_ms={} gpu_bytes={:?}",
        times.len(),
        gaps.iter()
            .filter(|v| **v > 1500000 / u128::from(fps))
            .count(),
        gaps[gaps.len() / 2],
        gaps[gaps.len() * 95 / 100],
        end.resident.saturating_sub(base.resident),
        end.private_working_set
            .saturating_sub(base.private_working_set),
        (end.cpu - base.cpu).as_millis(),
        panel.gpu.usage()?
    );
    drop(panel);
    Ok(())
}
