//! Velvet uses the existing shell power / game check. No files, allocation,
//! window enumeration or synchronous desktop reads in the animation loop.
mod accent;
pub mod engine;
mod gpu;
mod host;
use crate::appearance::{Sun, day_of_year, event};
use glass_core::Settings;
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::Foundation::RECT;

#[derive(Clone, Copy, Default)]
struct Solar {
    night: f32,
    sun: f32,
    phase: f32,
    morning: f32,
}
fn ease(x: f64) -> f64 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn daylight_curve(now: f64, rise: f64, set: f64) -> Solar {
    let day = (set - rise).rem_euclid(24.);
    if day < 0.001 {
        return Solar {
            night: 1.,
            phase: 0.5,
            ..Default::default()
        };
    }
    let u = (now - rise).rem_euclid(24.);
    let h = if u < day {
        6. + u * 12. / day
    } else {
        (18. + (u - day) * 12. / (24. - day)) % 24.
    };
    let lead = 1.35f64.min((24. - day) * 0.24);
    let after = 4.15f64.min(day * 0.44);
    let dawn = if u >= 24. - lead { u - 24. } else { u };
    let fade = 3f64.min(day * 0.35);
    let night = if dawn < after {
        1. - ease((dawn + lead) / (lead + after))
    } else {
        ease((u - day + fade) / fade)
    };
    Solar {
        night: night as f32,
        phase: ((u - day).max(0.) / (24. - day)) as f32,
        morning: (1. - ease((dawn - after) / 0.5)) as f32,
        sun: (ease((h - 9.) / 7.) * (1. - ease((h - 18.) / 3.))
            + 0.5 * ease((h - 4.) / 2.) * (1. - ease((h - 6.) / 3.))) as f32,
    }
}
fn solar(s: &Settings) -> Solar {
    let (lat, lon) = crate::appearance::city(s);
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let day = day_of_year(unix.div_euclid(86400));
    match (event(day, lat, lon, true), event(day, lat, lon, false)) {
        (Sun::At(r), Sun::At(e)) => daylight_curve(unix.rem_euclid(86400) as f64 / 3600., r, e),
        (Sun::Never, _) | (_, Sun::Never) => Solar {
            night: 1.,
            phase: 0.5,
            ..Default::default()
        },
        _ => Solar::default(),
    }
}
impl Solar {
    fn accent(self) -> [u8; 3] {
        let mix = |a: f32, b: f32, c: f32| {
            ((a + (c - a) * self.night) * (1. - self.sun) + b * self.sun).round() as u8
        };
        [
            mix(104., 216., 115.),
            mix(151., 126., 124.),
            mix(199., 79., 183.),
        ]
    }
}
/// The wave height, 0 = a still picture (the shared reduce-motion / Windows-animations rule).
fn amp<'a>(read: impl Fn(&str) -> Option<&'a str>, windows: bool) -> f32 {
    use glass_ui::{Motion, Preset};
    // Not live: the Animations switch is off, or motion is reduced.
    if !Motion::resolve(Preset::Default, "velvet", &read, windows, false, false).live {
        return 0.;
    }
    f32::from(
        read("velvet_motion")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(42)
            .min(100),
    ) / 100.
}
#[test]
fn velvet_follows_windows_animation_effects() {
    assert_eq!(amp(|_| None, true), 0.42);
    assert_eq!(amp(|_| None, false), 0.);
    let ignore = |k: &str| (k == "anim_follow_windows").then_some("0");
    assert_eq!(amp(ignore, false), 0.42);
    let reduce = |k: &str| (k == "reduce_motion").then_some("1");
    assert_eq!(amp(reduce, true), 0.);
    let master = |k: &str| (k == "anim").then_some("0");
    assert_eq!(amp(master, true), 0., "the Animations switch");
}
#[derive(Clone, Copy)]
struct State {
    solar: Solar,
    amp: f32,
    oled: bool,
    fps: u32,
    dim: bool,
}
fn rate(ac: bool, policy: &str, amp: f32, dim: bool, saver: bool) -> u32 {
    if amp == 0. || (!ac && (policy == "still" || (policy != "normal" && (saver || dim)))) {
        0
    } else if !ac && policy != "normal" {
        12
    } else if dim {
        15
    } else {
        30
    }
}
impl State {
    fn read(s: &Settings, power: Option<&glass_sys::status::Power>) -> Self {
        let ac = power.is_some_and(|p| p.ac == Some(true));
        let saver = power.is_none_or(|p| p.saver);
        let oled = !matches!(s.get("oled_protection"), Some("0" | "off" | "false"));
        let amp = amp(|k| s.get(k), glass_ui::windows_motion().unwrap_or(true));
        // SAFETY: uptime counter only.
        let tick = unsafe { windows::Win32::System::SystemInformation::GetTickCount() };
        let dim = oled
            && glass_ui::diagnostics::last_input().is_ok_and(|t| tick.wrapping_sub(t) >= 180000);
        Self {
            solar: solar(s),
            amp,
            oled,
            dim,
            fps: rate(
                ac,
                s.get("velvet_battery").unwrap_or("gentle"),
                amp,
                dim,
                saver,
            ),
        }
    }
    fn params(self, t: f32, light: f32) -> [f32; 12] {
        let Solar {
            night,
            sun,
            phase,
            morning,
        } = self.solar;
        [
            0.,
            0.,
            t,
            self.amp,
            night,
            sun,
            4. * night * (1. - night),
            1.,
            phase,
            morning,
            u8::from(self.oled) as f32,
            light,
        ]
    }
}
#[derive(Default)]
pub(crate) struct Controller {
    tx: Option<SyncSender<Option<State>>>,
    ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
    accent: accent::Accent,
    retry: Option<Instant>,
    guard: glass_sys::desktop::Fullscreen,
    manual: String,
    games: Vec<String>,
}
fn covers_work_area(
    bounds: windows::Win32::Foundation::RECT,
    area: windows::Win32::Foundation::RECT,
) -> bool {
    area.right > area.left
        && area.bottom > area.top
        && bounds.left <= area.left
        && bounds.top <= area.top
        && bounds.right >= area.right
        && bounds.bottom >= area.bottom
}

#[test]
fn velvet_holds_still_for_borderless_work_area_but_not_split_view() {
    let area = RECT {
        left: 0,
        top: 64,
        right: 2880,
        bottom: 1800,
    };
    assert!(covers_work_area(area, area));
    assert!(!covers_work_area(
        RECT {
            right: 1440,
            ..area
        },
        area
    ));
    assert!(!covers_work_area(
        RECT {
            left: 2880,
            right: 5760,
            ..area
        },
        area
    ));
}

impl Controller {
    fn disable(&mut self) {
        self.tx = None;
        self.ready
            .store(false, std::sync::atomic::Ordering::Release);
        // Crash backoff does not apply after an intentional off/on toggle.
        self.retry = None;
    }

    pub fn tick(
        &mut self,
        s: &Settings,
        power: Option<&glass_sys::status::Power>,
        game: bool,
    ) -> bool {
        let enabled = matches!(s.get("velvet_wallpaper"), Some("1" | "true" | "on"));
        if !enabled {
            self.disable();
            if !game {
                self.accent.tick(None)
            }
            return false;
        }
        let raw = s.get("games_manual").unwrap_or_default();
        if self.manual != raw {
            raw.clone_into(&mut self.manual);
            self.games = glass_core::decode(raw, 3)
                .into_iter()
                .filter_map(|r| r.into_iter().next())
                .filter(|x| !x.is_empty())
                .collect();
        }
        let pause = game || self.guard.active(&self.games).unwrap_or(true);
        if !pause && self.tx.is_none() && self.retry.is_none_or(|at| Instant::now() >= at) {
            self.retry = Some(Instant::now() + Duration::from_secs(30));
            let (tx, rx) = mpsc::sync_channel(1);
            self.ready = Default::default();
            let ready = self.ready.clone();
            if std::thread::Builder::new()
                .name("velvet".into())
                .spawn(move || {
                    let _ = run(rx, &ready);
                    ready.store(false, std::sync::atomic::Ordering::Release);
                })
                .is_ok()
            {
                self.tx = Some(tx)
            }
        }
        if let Some(tx) = &self.tx {
            let state = (!pause).then(|| {
                let mut frame = State::read(s, power);
                // SAFETY: check only the foreground window's state. Hold a still
                // frame under maximized work so exposed margins keep their colors.
                unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::*;
                    let fg = GetForegroundWindow();
                    let mut bounds = windows::Win32::Foundation::RECT::default();
                    // Borderless windows can cover the entire work area without
                    // setting WS_MAXIMIZE. Check once per status tick, never per frame.
                    let mut class = [0u16; 64];
                    let n = GetClassNameW(fg, &mut class).max(0) as usize;
                    let desktop = fg == GetShellWindow()
                        || ["WorkerW", "Progman", "Shell_TrayWnd"]
                            .iter()
                            .any(|name| class[..n].iter().copied().eq(name.encode_utf16()));
                    if fg.is_invalid()
                        || (!desktop
                            && (IsZoomed(fg).as_bool()
                                || (GetWindowLongPtrW(fg, GWL_EXSTYLE)
                                    & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize
                                    == 0
                                    && GetWindowRect(fg, &mut bounds).is_ok()
                                    && glass_sys::desktop::work_area()
                                        .is_ok_and(|area| covers_work_area(bounds, area)))))
                    {
                        frame.fps = 0;
                    }
                    // Also covered by windows that are not in front, alone or together.
                    if frame.fps != 0
                        && glass_sys::desktop::work_area()
                            .is_ok_and(|area| covered(area, &over_the_wallpaper()))
                    {
                        frame.fps = 0;
                    }
                }
                frame
            });
            match tx.try_send(state) {
                Err(mpsc::TrySendError::Full(None)) => {
                    // Never lose the stop behind a stale animation tick.
                    self.disable();
                    return false;
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.tx = None;
                    return false;
                }
                _ => {}
            }
            if let Some(state) = state
                && self.ready.load(std::sync::atomic::Ordering::Acquire)
            {
                self.accent.tick(
                    matches!(s.get("velvet_accent"), Some("1" | "true" | "on"))
                        .then(|| state.solar.accent()),
                )
            }
        }
        !pause
            && self.tx.is_some()
            && self.ready.load(std::sync::atomic::Ordering::Acquire)
            && !matches!(s.get("velvet_theme"), Some("0" | "false" | "off"))
    }
}
// Smooth transitions between one-second solar samples and AC / battery
// speeds without changing the shader, time origin or steady-state palette.
fn transition(previous: State, mut current: State, dt: f32) -> State {
    if current.fps == 0 || previous.fps == 0 {
        return current;
    }
    let blend = 1. - (-dt * 3.).exp();
    let mix = |a: f32, b: f32| a + (b - a) * blend;
    current.amp = mix(previous.amp, current.amp);
    let a = previous.solar;
    let b = &mut current.solar;
    // Floating-point easing can stall a few ULPs from full day or night.
    // Settle only exact endpoints so twilight keeps its continuous palette.
    let night = mix(a.night, b.night);
    if (b.night != 0. && b.night != 1.) || (night - b.night).abs() > 1e-6 {
        b.night = night;
    }
    b.sun = mix(a.sun, b.sun);
    b.morning = mix(a.morning, b.morning);
    // Phase wraps at sunrise. Keep the cyclic sweep on its short arc.
    let delta = (b.phase - a.phase + 0.5).rem_euclid(1.) - 0.5;
    b.phase = (a.phase + delta * blend).rem_euclid(1.);
    current
}
#[test]
fn velvet_smooth_power_and_solar_updates() {
    let from = State {
        solar: Solar {
            phase: 0.999,
            night: 1.,
            ..Default::default()
        },
        amp: 0.42,
        oled: true,
        fps: 30,
        dim: false,
    };
    let to = State {
        amp: 0.7,
        solar: Solar {
            phase: 0.001,
            ..Default::default()
        },
        fps: 12,
        ..from
    };
    let frame = transition(from, to, 1. / 30.);
    assert!(frame.solar.phase > 0.99 && frame.solar.night > 0.9 && frame.solar.night < 1.);
    assert!(frame.amp > from.amp && frame.amp < to.amp);
    for (mut shown, target) in [(from, to), (to, from)] {
        for _ in 0..(6 * target.fps) {
            shown = transition(shown, target, 1. / target.fps as f32);
        }
        assert_eq!(shown.solar.night, target.solar.night);
    }
    assert_eq!(
        transition(
            frame,
            State {
                amp: 0.,
                fps: 0,
                ..to
            },
            0.1
        )
        .amp,
        0.
    );
}
#[test]
fn explicit_wallpaper_disable_cancels_backoff() {
    let mut controller = Controller {
        retry: Some(Instant::now() + Duration::from_secs(30)),
        ..Controller::default()
    };
    controller
        .ready
        .store(true, std::sync::atomic::Ordering::Release);
    controller.disable();
    assert!(!controller.ready.load(std::sync::atomic::Ordering::Acquire));
    assert!(controller.retry.is_none());
}
fn run(rx: Receiver<Option<State>>, ready: &std::sync::atomic::AtomicBool) -> crate::Result<()> {
    let _worker = glass_sys::status::Worker::new()?;
    let path = glass_core::settings_dir()
        .ok_or("settings")?
        .join("Velvet.jpg");
    let mut surface: Option<host::Panel> = None;
    let mut trim_at = None;
    let mut t = 0f64;
    let mut still = None;
    let mut light = 1f32;
    let mut speed = 1f32;
    let mut displayed = None;
    let mut previous = Instant::now();
    let mut next = previous;
    let mut state = None;
    let mut last = previous;
    loop {
        match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(value) => {
                state = value;
                last = Instant::now();
                if value.is_some()
                    && surface.is_some()
                    && next > last
                    && still.is_none()
                    && value.is_some_and(|s| s.fps != 0)
                {
                    continue;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        // Like V1 Spectrum, release the renderer while nobody can see it.
        let Some(s) =
            state.filter(|_| !glass_sys::screen::off() && last.elapsed() < Duration::from_secs(4))
        else {
            ready.store(false, std::sync::atomic::Ordering::Release);
            surface = None;
            displayed = None;
            still = None;
            next = Instant::now() + Duration::from_secs(2);
            continue;
        };
        // Release driver scratch once the mip upload has completed. Also runs
        // when a maximized window keeps the first frame stationary.
        if let Some(panel) = &surface
            && trim_at.is_some_and(|t| Instant::now() >= t)
        {
            panel.trim();
            trim_at = None;
        }
        let target = if s.dim { 0.67 } else { 1. };
        // When going still, finish the brightness fade first. Never advance
        // the wave phase while motion is paused.
        let fading = s.fps == 0 && surface.is_some() && (target - light).abs() > 0.001;
        let key = (s.oled, s.dim, s.amp);
        if s.fps == 0
            && !fading
            && still.is_some_and(|(at, k): (Instant, _)| {
                k == key && at.elapsed() < Duration::from_secs(30)
            })
        {
            if let Some(panel) = &surface {
                panel.pump()?;
            }
            next = Instant::now() + Duration::from_secs(2);
            continue;
        }

        still = (s.fps == 0 && !fading).then(|| (Instant::now(), key));
        let panel = match &mut surface {
            Some(p) => p,
            None => {
                let panel = surface.insert(host::Panel::open(&path)?);
                trim_at = Some(Instant::now() + Duration::from_secs(1));
                panel
            }
        };
        let now = Instant::now();
        let dt = now.duration_since(previous).as_secs_f32().min(0.12);
        previous = now;
        let s = transition(displayed.unwrap_or(s), s, dt);
        displayed = Some(s);

        light += (target - light) * (1. - (-dt * if s.dim { 1.5 } else { 12. }).exp());
        if s.fps > 0 {
            let wanted = if s.fps == 12 { 0.65 } else { 1. };
            speed += (wanted - speed) * (1. - (-dt * 2.).exp());
            t = (t + f64::from(dt * s.amp / 0.42 * speed)).rem_euclid(8000. * std::f64::consts::PI);
        } else if !fading {
            light = target;
        }
        panel.draw(s.params(t as f32, light))?;

        ready.store(true, std::sync::atomic::Ordering::Release);
        let step = Duration::from_secs_f64(1. / if fading { 12. } else { s.fps.max(1) as f64 });
        next += step;
        if next < Instant::now() || next > now + step {
            next = now + step
        }
    }
}
#[test]
fn velvet_sunrise_rollover_and_power() {
    for (r, e) in [(6., 18.), (17., 4.)] {
        assert_eq!(daylight_curve(e, r, e).night, 1.);
        let samples: Vec<_> = (-85..260)
            .map(|m| daylight_curve(r + f64::from(m) / 60., r, e).night)
            .collect();
        assert!(
            samples
                .windows(2)
                .all(|p| p[0] >= p[1] && p[0] - p[1] < 0.006)
        );
        assert_eq!(samples[0], 1.);
        assert_eq!(samples.last(), Some(&0.));
    }
    assert_eq!(rate(true, "gentle", 0.42, false, false), 30);
    assert_eq!(rate(false, "gentle", 0.42, false, false), 12);
    assert_eq!(rate(false, "still", 0.42, false, false), 0);
    assert_eq!(rate(true, "normal", 0., false, false), 0);
    assert_eq!(rate(false, "gentle", 0.42, true, false), 0);
    assert_eq!(rate(false, "gentle", 0.42, false, true), 0);
    assert_eq!(rate(false, "normal", 0.42, false, true), 30);
}

/// True when the windows together leave no part of `area` showing.
fn covered(area: RECT, windows: &[RECT]) -> bool {
    let real = |r: &RECT| r.right > r.left && r.bottom > r.top;
    if !real(&area) {
        return false;
    }
    let mut showing = vec![area];
    for w in windows {
        showing = showing
            .into_iter()
            .flat_map(|r| {
                if w.left >= r.right || w.right <= r.left || w.top >= r.bottom || w.bottom <= r.top
                {
                    return vec![r];
                }
                let (top, bottom) = (r.top.max(w.top), r.bottom.min(w.bottom));
                [
                    RECT { bottom: w.top, ..r },
                    RECT { top: w.bottom, ..r },
                    RECT {
                        right: w.left,
                        top,
                        bottom,
                        ..r
                    },
                    RECT {
                        left: w.right,
                        top,
                        bottom,
                        ..r
                    },
                ]
                .into_iter()
                .filter(real)
                .collect()
            })
            .collect();
        if showing.is_empty() {
            return true;
        }
    }
    false
}
/// The frames of other apps' solid windows. Anything see-through, shaped, cloaked, minimized
/// or part of the desktop or taskbar does not count, so a doubt keeps the wallpaper moving.
/// Rectangles only: no names, titles or pixels.
fn over_the_wallpaper() -> Vec<RECT> {
    use windows::Win32::{
        Graphics::{Dwm::*, Gdi::GetWindowRgnBox},
        UI::WindowsAndMessaging::*,
    };
    let me = std::process::id();
    let windows = glass_sys::desktop::windows().unwrap_or_default();
    windows
        .into_iter()
        .filter(|w| !w.minimized && w.pid != me)
        .filter_map(|w| {
            // SAFETY: read-only queries on a borrowed handle with local outputs.
            unsafe {
                let ex = GetWindowLongPtrW(w.hwnd, GWL_EXSTYLE) as u32;
                let mut class = [0u16; 32];
                let n = GetClassNameW(w.hwnd, &mut class).max(0) as usize;
                let shell = [
                    "WorkerW",
                    "Progman",
                    "Shell_TrayWnd",
                    "Shell_SecondaryTrayWnd",
                ]
                .iter()
                .any(|name| class[..n].iter().copied().eq(name.encode_utf16()));
                let mut cloak = 0u32;
                let mut frame = RECT::default();
                let solid = !shell
                    && ex & (WS_EX_LAYERED | WS_EX_TRANSPARENT).0 == 0
                    && GetWindowRgnBox(w.hwnd, &mut RECT::default()).0 == 0
                    && DwmGetWindowAttribute(w.hwnd, DWMWA_CLOAKED, (&raw mut cloak).cast(), 4)
                        .is_ok()
                    && cloak == 0
                    // The drawn frame, without the invisible resize borders.
                    && DwmGetWindowAttribute(
                        w.hwnd,
                        DWMWA_EXTENDED_FRAME_BOUNDS,
                        (&raw mut frame).cast(),
                        size_of::<RECT>() as u32,
                    )
                    .is_ok();
                solid.then_some(frame)
            }
        })
        .collect()
}
#[test]
fn velvet_stops_only_when_no_part_of_the_screen_shows() {
    let r = |left, top, right, bottom| RECT {
        left,
        top,
        right,
        bottom,
    };
    let area = r(0, 0, 100, 100);
    assert!(covered(area, &[r(-8, -8, 52, 108), r(50, -8, 108, 108)]));
    assert!(covered(
        area,
        &[r(0, 0, 100, 40), r(0, 40, 60, 100), r(60, 40, 100, 100)]
    ));
    assert!(
        !covered(area, &[r(0, 0, 50, 100), r(51, 0, 100, 100)]),
        "one column shows"
    );
    assert!(!covered(
        area,
        &[r(0, 0, 100, 40), r(0, 40, 60, 100), r(60, 40, 100, 99)]
    ));
    assert!(!covered(area, &[]));
    assert!(!covered(r(0, 0, 0, 0), &[r(0, 0, 9, 9)]), "no screen");
    let src = include_str!("velvet.rs");
    assert!(src.contains(concat!("covered(area, ", "&over_the_wallpaper())")));
}
#[test]
fn velvet_uses_the_shared_screen_signal_and_the_low_power_gpu() {
    let src = include_str!("velvet.rs");
    assert!(src.contains(concat!("glass_sys::screen::", "off()")));
    assert!(!src.contains(concat!("PowerSettingRegister", "Notification")));
    assert!(
        include_str!("velvet/gpu.rs").contains(concat!("DXGI_GPU_PREFERENCE_", "MINIMUM_POWER"))
    );
}
