//! Velvet uses the existing shell power / game check. No files, allocation,
//! window enumeration or synchronous desktop reads in the animation loop.
mod accent;
pub(crate) mod depth;
pub mod engine;
mod gpu;
mod host;
mod scene;
use crate::appearance::{Sun, day_of_year, event};
use depth::Clock;
use glass_core::Settings;
use gpu::Uniform;
use scene::Scene;
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::RECT,
    Graphics::Dxgi::Common::{
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM,
    },
};

#[derive(Clone, Copy, Default)]
struct Solar {
    night: f32,
    sun: f32,
    phase: f32,
    morning: f32,
    /// How much of the day (0..1) or of the night (1..2) has passed: where the sun or moon is.
    share: f32,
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
            share: 1.5,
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
        share: if u < day {
            (u / day) as f32
        } else {
            (1. + (u - day) / (24. - day).max(0.001)) as f32
        },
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
            share: 1.5,
            ..Default::default()
        },
        _ => Solar {
            share: 0.5,
            ..Default::default()
        },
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
    scene: Scene,
    solar: Solar,
    /// The moon's age as a share of its 29.5 days: 0 new, 0.5 full.
    moon: f32,
    amp: f32,
    oled: bool,
    fps: u32,
    dim: bool,
    ac: bool,
    /// Depth: the subject follows the pointer.
    follow: bool,
    clock: Clock,
    /// Reduce transparency: the clock's digits are solid white.
    solid: bool,
    /// Depth: the box drawn round the subject, and the picture it was drawn on.
    hint: Option<(u64, [f32; 4])>,
    /// What falls on the desktop (`widget_data::wet`), 0 = nothing.
    wet: u8,
    /// Windows cover the desktop: hold one still frame.
    held: bool,
}
/// Windows' "Animation effects" is off or `velvet_motion` is 0: nothing moves or falls.
pub(crate) fn reduced(s: &Settings) -> bool {
    amp(|k| s.get(k), glass_ui::windows_motion().unwrap_or(true)) == 0.
}
/// The box as saved, with the picture's version it belongs to.
fn saved_box(v: Option<&str>) -> Option<(u64, [f32; 4])> {
    let version = v?.split_once(':')?.0.parse().ok()?;
    Some((version, depth::parse_box(v, version)?))
}
/// The moon's age as a share of its month, from the new moon of 2000-01-06 18:14 UTC.
fn moon(unix: i64) -> f32 {
    ((unix - 947_182_440) as f64 / (29.530_588_853 * 86_400.)).rem_euclid(1.) as f32
}
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
impl State {
    fn read(s: &Settings, power: Option<&glass_sys::status::Power>) -> Self {
        let ac = power.is_some_and(|p| p.ac == Some(true));
        let saver = power.is_none_or(|p| p.saver);
        let off = |k: &str| matches!(s.get(k), Some("0" | "off" | "false"));
        let oled = !off("oled_protection");
        let amp = amp(|k| s.get(k), glass_ui::windows_motion().unwrap_or(true));
        // SAFETY: uptime counter only.
        let tick = unsafe { windows::Win32::System::SystemInformation::GetTickCount() };
        let dim = oled
            && glass_ui::diagnostics::last_input().is_ok_and(|t| tick.wrapping_sub(t) >= 180000);
        let scene = Scene::parse(s.get("wall_scene"));
        let policy = s.get("velvet_battery").unwrap_or("gentle");
        Self {
            scene,
            solar: solar(s),
            moon: moon(unix_now()),
            amp,
            oled,
            dim,
            fps: scene.rate(ac, policy, amp, dim, saver),
            ac,
            follow: amp > 0. && !off("depth_motion"),
            clock: Clock::parse(s.get("depth_clock")),
            solid: matches!(s.get("solid_glass"), Some("1" | "true" | "on")),
            hint: saved_box(s.get("depth_box")),
            wet: 0,
            held: false,
        }
    }
    /// Velvet's own twelve numbers (`shader.hlsl`), the picture's fit first.
    fn velvet(self, t: f32, light: f32, fit: [f32; 2]) -> Uniform {
        let Solar {
            night,
            sun,
            phase,
            morning,
            ..
        } = self.solar;
        let mut out = [0.; 24];
        out[..12].copy_from_slice(&[
            fit[0],
            fit[1],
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
        ]);
        out
    }
    /// The `Scene` buffer of `scenes.hlsl` for a target of `size` px at `scale` px a DIP.
    fn uniform(self, t: f32, light: f32, frame: &Frame) -> Uniform {
        // Bright shapes move by a pixel a minute, so none rests on the same dots.
        let turn = (frame.minute % 8) as f32 * std::f32::consts::FRAC_PI_4;
        let nudge = if self.oled {
            [turn.cos(), turn.sin()]
        } else {
            [0.; 2]
        };
        let away = if self.scene == Scene::Fireflies && frame.pointer_on {
            frame.pointer
        } else {
            [-1e5; 2]
        };
        [
            frame.size[0] as f32,
            frame.size[1] as f32,
            t,
            self.amp,
            self.solar.night,
            self.solar.sun,
            self.solar.share,
            self.solar.morning,
            self.moon,
            light,
            frame.scale,
            u8::from(self.oled) as f32,
            away[0],
            away[1],
            frame.lean[0],
            frame.lean[1],
            frame.fit[0],
            frame.fit[1],
            f32::from(frame.clock),
            u8::from(self.solid) as f32,
            0.,
            0.,
            nudge[0],
            nudge[1],
        ]
    }
}
/// What a frame is drawn into, and what moves in it.
struct Frame {
    size: [u32; 2],
    scale: f32,
    fit: [f32; 2],
    /// 0 none, 1 behind the subject, 2 in front.
    clock: u8,
    lean: [f32; 2],
    /// DIP on the screen.
    pointer: [f32; 2],
    pointer_on: bool,
    minute: u64,
}
/// The weather's own pass over `scene`.
fn wet_over(mut scene: Uniform, t: f32, kind: u8, strength: f32) -> Uniform {
    (scene[2], scene[20], scene[21]) = (t, f32::from(kind), strength);
    scene
}
/// Everything that changes a resting picture.
#[derive(Clone, Copy, Default, PartialEq)]
struct Key {
    scene: Scene,
    oled: bool,
    dim: bool,
    amp: f32,
    minute: u64,
    picture: u64,
    wet: u8,
    night: f32,
}
/// A resting picture is drawn again only when something in it changed; the living sky also
/// every 30 s, and Velvet's art so its colours follow the sun.
fn due(was: Option<(Instant, Key)>, key: Key, now: Instant) -> bool {
    let Some((at, old)) = was else {
        return true;
    };
    // The sun's place alone is no reason: it moves every second, and the picture ignores it.
    let changed = Key { night: 0., ..old } != Key { night: 0., ..key };
    changed
        || !matches!(key.scene, Scene::Depth | Scene::Photo)
            && now.saturating_duration_since(at) >= Duration::from_secs(30)
}
#[derive(Default)]
pub(crate) struct Controller {
    tx: Option<SyncSender<Msg>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
    accent: accent::Accent,
    retry: Option<Instant>,
    guard: glass_sys::desktop::Fullscreen,
    manual: String,
    games: Vec<String>,
    weather: crate::weather::Weather,
    /// The engine stays a moment after the rain, so it fades out.
    fell: Option<Instant>,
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
        if let Some(tx) = self.tx.take() {
            // The flag first: a full channel wakes the worker all the same, so a stop is
            // never lost behind a pointer or a stale frame.
            self.stop.store(true, std::sync::atomic::Ordering::Release);
            let _ = tx.try_send(Msg::State(None));
        }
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
        let wet = self.weather.tick(s, power, pause);
        if wet > 0 {
            self.fell = Some(Instant::now());
        }
        let falling = self
            .fell
            .is_some_and(|at| at.elapsed() < Duration::from_secs(4));
        if !enabled && !falling {
            self.disable();
            if !game {
                self.accent.tick(None)
            }
            return false;
        }
        let scene = if enabled {
            Scene::parse(s.get("wall_scene"))
        } else {
            Scene::Photo
        };
        // Only Velvet tints Windows: rain over the owner's picture changes no colour of his.
        let tints = enabled && scene == Scene::Velvet;
        if !pause && self.tx.is_none() && self.retry.is_none_or(|at| Instant::now() >= at) {
            self.retry = Some(Instant::now() + Duration::from_secs(30));
            let (tx, rx) = mpsc::sync_channel(2);
            self.ready = Default::default();
            self.stop = Default::default();
            let (ready, stop, back) = (self.ready.clone(), self.stop.clone(), tx.clone());
            if std::thread::Builder::new()
                .name("velvet".into())
                .spawn(move || {
                    let _ = run(rx, back, &ready, &stop);
                    ready.store(false, std::sync::atomic::Ordering::Release);
                })
                .is_ok()
            {
                self.tx = Some(tx)
            }
        }
        let ready = self.ready.load(std::sync::atomic::Ordering::Acquire);
        if let Some(tx) = &self.tx {
            let state = (!pause).then(|| {
                let mut frame = State::read(s, power);
                (frame.scene, frame.wet) = (scene, wet);
                if !enabled {
                    (frame.fps, frame.follow) = (0, false);
                }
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
                        frame.held = true;
                    }
                    // Also covered by windows that are not in front, alone or together.
                    if !frame.held
                        && glass_sys::desktop::work_area()
                            .is_ok_and(|area| covered(area, &over_the_wallpaper()))
                    {
                        frame.held = true;
                    }
                }
                if frame.held {
                    (frame.fps, frame.follow) = (0, false);
                }
                frame
            });
            let stopping = state.is_none();
            match tx.try_send(Msg::State(state)) {
                Err(mpsc::TrySendError::Full(_)) if stopping => {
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
            if !tints {
                if !game {
                    self.accent.tick(None)
                }
            } else if let Some(state) = state
                && ready
            {
                self.accent.tick(
                    matches!(s.get("velvet_accent"), Some("1" | "true" | "on"))
                        .then(|| state.solar.accent()),
                )
            }
        }
        tints
            && !pause
            && self.tx.is_some()
            && ready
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
        ..State::read(&no_settings(), None)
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
    let (tx, rx) = mpsc::sync_channel(2);
    let mut controller = Controller {
        tx: Some(tx.clone()),
        retry: Some(Instant::now() + Duration::from_secs(30)),
        ..Controller::default()
    };
    controller
        .ready
        .store(true, std::sync::atomic::Ordering::Release);
    // Also with the channel full of pointer messages the worker learns of the stop.
    while tx.try_send(Msg::Pointer).is_ok() {}
    let stop = controller.stop.clone();
    controller.disable();
    assert!(!controller.ready.load(std::sync::atomic::Ordering::Acquire));
    assert!(controller.retry.is_none() && controller.tx.is_none());
    assert!(stop.load(std::sync::atomic::Ordering::Acquire));
    assert!(rx.try_recv().is_ok(), "something still wakes it");
}
/// What wakes the worker: the second's state, or the pointer it waits for.
enum Msg {
    State(Option<State>),
    Pointer,
}
fn picture_path(scene: Scene) -> Option<std::path::PathBuf> {
    if scene.photo() {
        Some(
            std::path::PathBuf::from(std::env::var_os("APPDATA")?)
                .join(r"Microsoft\Windows\Themes\TranscodedWallpaper"),
        )
    } else {
        Some(glass_core::settings_dir()?.join("Velvet.jpg"))
    }
}
/// Pixels per DIP of the primary screen.
fn dpi() -> f32 {
    glass_sys::preview::display().percent.clamp(100, 400) as f32 / 100.
}
/// The pointer, when it is over the free desktop.
fn on_desktop() -> Option<[i32; 2]> {
    let mut p = windows::Win32::Foundation::POINT::default();
    // SAFETY: a stack output.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) }.ok()?;
    crate::corners::on_wallpaper(&crate::corners::class_under([p.x, p.y])).then_some([p.x, p.y])
}
/// Settings' "Main subject" row says it when there is no clear one (a change only is written).
fn tell_subject(found: bool) {
    let value = if found { "0" } else { "1" };
    if let Ok(mut s) = glass_core::shared()
        && s.get("depth_no_subject").unwrap_or("0") != value
    {
        let _ = s.set("depth_no_subject", value);
    }
}

/// The depth wallpaper's layers and clock, as uploaded to a `Gpu`.
#[derive(Default)]
struct Deep {
    /// The picture and box the layers were made for.
    made: Option<(u64, Option<[f32; 4]>)>,
    layers: Option<depth::Layers>,
    /// The minute and mode the clock was drawn for, and whether it stands in front.
    clock: Option<(u64, Clock, bool)>,
}
impl Deep {
    /// Makes what is missing: the layers per picture and box, the clock per minute.
    fn prepare(
        &mut self,
        gpu: &mut gpu::Gpu,
        s: &State,
        version: u64,
        minute: u64,
    ) -> crate::Result<()> {
        let screen = screen_of(gpu);
        let hint = s.hint.filter(|h| h.0 == version).map(|h| h.1);
        if self.made != Some((version, hint)) {
            let size = [
                depth::SMALL,
                (depth::SMALL * screen[1] / screen[0].max(1)).max(8),
            ];
            let picture = glass_sys::wallpaper::small(size).ok_or("picture")?;
            let layers = depth::layers(&picture, size, hint);
            tell_subject(layers.subject);
            gpu.upload(1, size, DXGI_FORMAT_B8G8R8A8_UNORM, &layers.fill, false)?;
            gpu.upload(2, size, DXGI_FORMAT_R8G8_UNORM, &layers.pairs, false)?;
            (self.made, self.layers, self.clock) = (Some((version, hint)), Some(layers), None);
        }
        if self.clock.is_none_or(|c| (c.0, c.1) != (minute, s.clock)) {
            let mut front = s.clock == Clock::Front;
            if s.clock != Clock::Off {
                let t = glass_sys::preview::time();
                let words = depth::words(
                    t.wHour,
                    t.wMinute,
                    t.wDayOfWeek,
                    t.wDay,
                    t.wMonth,
                    glass_sys::preview::clock_24h(),
                );
                let scale =
                    dpi() * screen[0] as f32 / glass_sys::preview::screen_width().max(1) as f32;
                let (glyphs, rows) = depth::draw_clock(screen, scale, &words).ok_or("clock")?;
                if let Some(layers) = &self.layers {
                    front |= depth::hidden_digit(&glyphs, screen, rows, layers);
                }
                gpu.upload(3, screen, DXGI_FORMAT_R8_UNORM, &glyphs, true)?;
            }
            self.clock = Some((minute, s.clock, front));
        }
        Ok(())
    }
    fn mode(&self) -> u8 {
        match self.clock {
            None | Some((_, Clock::Off, _)) => 0,
            Some((_, _, false)) => 1,
            Some((_, _, true)) => 2,
        }
    }
}
/// The screen a `Gpu` fills (its half-size scenes draw at half of it).
fn screen_of(gpu: &gpu::Gpu) -> [u32; 2] {
    let size = gpu.size();
    if gpu.scene.half_size() {
        size.map(|v| v * 2)
    } else {
        size
    }
}
/// The crossfade to a new scene or picture: `Curve::Standard`, 450 ms.
const FADE: Duration = Duration::from_millis(450);
fn run(
    rx: Receiver<Msg>,
    back: SyncSender<Msg>,
    ready: &std::sync::atomic::AtomicBool,
    stop: &std::sync::atomic::AtomicBool,
) -> crate::Result<()> {
    use std::sync::atomic::Ordering::{Acquire, Release};
    let _worker = glass_sys::status::Worker::new()?;
    let wake = glass_sys::raw_input::PointerWake::new(move || {
        let _ = back.try_send(Msg::Pointer);
    });
    let started = Instant::now();
    let mut surface: Option<host::Panel> = None;
    let mut deep = Deep::default();
    let mut trim_at = None;
    let mut t = 0f64;
    let mut still = None;
    let mut light = 1f32;
    let mut speed = 1f32;
    let mut displayed: Option<State> = None;
    let mut previous = Instant::now();
    let mut next = previous;
    let mut state: Option<State> = None;
    let mut last = previous;
    let mut picture = (None::<Instant>, None::<u64>);
    let mut shown_picture = 0u64;
    let mut faded: Option<Instant> = None;
    let mut strength = 0f32;
    let mut falling = 1u8;
    let (mut lean, mut pointer) = (depth::Spring::default(), depth::Spring::default());
    let (mut aim, mut over, mut arm_at) = ([0f32; 2], false, None::<Instant>);
    loop {
        let mut woken = false;
        match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(Msg::State(value)) => {
                let changed = state.map(|s| (s.scene, s.held)) != value.map(|s| (s.scene, s.held));
                state = value;
                last = Instant::now();
                if value.is_some()
                    && surface.is_some()
                    && next > last
                    && still.is_none()
                    && !changed
                    && value.is_some_and(|s| s.fps != 0)
                {
                    continue;
                }
            }
            Ok(Msg::Pointer) => woken = true,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if stop.load(Acquire) {
            return Ok(());
        }
        // Like V1 Spectrum, release the renderer while nobody can see it.
        let Some(s) =
            state.filter(|_| !glass_sys::screen::off() && last.elapsed() < Duration::from_secs(4))
        else {
            ready.store(false, Release);
            wake.disarm();
            (surface, deep) = (None, Deep::default());
            displayed = None;
            still = None;
            next = Instant::now() + Duration::from_secs(2);
            continue;
        };
        let now = Instant::now();
        // The Windows picture, looked at once a second: a new one is faded to.
        if s.scene.photo()
            && picture
                .0
                .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(1))
        {
            picture = (Some(now), glass_sys::wallpaper::version());
        }
        let version = if s.scene.photo() { picture.1 } else { Some(0) };
        // A picture that does not "Fill" the screen cannot be laid under it: show Windows' own.
        let Some(version) = version else {
            ready.store(false, Release);
            (surface, deep) = (None, Deep::default());
            still = None;
            picture.0 = None;
            next = now + Duration::from_secs(2);
            continue;
        };
        // Release driver scratch once the mip upload has completed. Also runs
        // when a maximized window keeps the first frame stationary.
        if let Some(panel) = &surface
            && trim_at.is_some_and(|t| now >= t)
        {
            panel.trim();
            trim_at = None;
        }
        let panel = match &mut surface {
            Some(panel) => {
                if panel.gpu.scene != s.scene || shown_picture != version {
                    panel.gpu.keep_old()?;
                    panel
                        .gpu
                        .set_scene(s.scene, picture_path(s.scene).as_deref())?;
                    deep = Deep::default();
                    (faded, still) = (Some(now), None);
                    trim_at = Some(now + Duration::from_secs(1));
                }
                panel
            }
            None => {
                let panel = surface.insert(host::Panel::open(
                    s.scene,
                    picture_path(s.scene).as_deref(),
                )?);
                deep = Deep::default();
                trim_at = Some(now + Duration::from_secs(1));
                panel
            }
        };
        shown_picture = version;
        let local = glass_sys::preview::time();
        let minute = unix_now().div_euclid(60) as u64;
        if s.scene == Scene::Depth {
            deep.prepare(&mut panel.gpu, &s, version, minute)?;
        }
        let dt = now.duration_since(previous).as_secs_f32().min(0.12);
        previous = now;
        let s = transition(displayed.unwrap_or(s), s, dt);
        displayed = Some(s);

        // The pointer: the depth layers lean to it, the fireflies give way to it.
        let follows = match s.scene {
            Scene::Depth => s.follow,
            Scene::Fireflies => s.fps > 0,
            _ => false,
        };
        let screen = screen_of(&panel.gpu);
        let dip = dpi();
        if follows && (woken || over) {
            match on_desktop() {
                Some(p) => {
                    over = true;
                    aim = [0, 1].map(|i| p[i] as f32 / dip);
                }
                None => {
                    // Not for us: look again a little later, not on every move elsewhere.
                    if woken {
                        arm_at = Some(now + Duration::from_millis(200));
                    }
                    over = false;
                }
            }
        }
        over &= follows;
        let leaning = if s.scene == Scene::Depth {
            let to = if over {
                [0, 1].map(|i| (aim[i] * dip * 2. / screen[i] as f32 - 1.).clamp(-1., 1.))
            } else {
                [0.; 2]
            };
            lean.step(to, dt.min(1. / 30.))
        } else {
            lean = depth::Spring::default();
            false
        };
        if s.scene == Scene::Fireflies && over {
            if pointer.at == [0.; 2] {
                pointer.at = aim;
            }
            pointer.step(aim, dt.min(1. / 15.));
        }

        let target = if s.dim { 0.67 } else { 1. };
        // When going still, finish the brightness fade first. Never advance
        // the wave phase while motion is paused.
        let fading = s.fps == 0 && (target - light).abs() > 0.001 && displayed.is_some();
        light += (target - light) * (1. - (-dt * if s.dim { 1.5 } else { 12. }).exp());
        if s.fps > 0 {
            let wanted = if s.fps <= 12 { 0.65 } else { 1. };
            speed += (wanted - speed) * (1. - (-dt * 2.).exp());
            let pace = if s.amp > 0. { s.amp / 0.42 } else { 0. };
            t = (t + f64::from(dt * pace * speed)).rem_euclid(8000. * std::f64::consts::PI);
        } else if !fading {
            light = target;
        }
        // Rain and snow come and go over 3 s; under windows they are simply not drawn.
        if s.wet > 0 {
            falling = s.wet;
        }
        let want = f32::from(u8::from(s.wet > 0 && !s.held));
        let ramping = strength != want;
        strength = if s.held {
            0.
        } else {
            strength + (want - strength).clamp(-dt / 3., dt / 3.)
        };
        let show_fade = faded.map_or(0., |at| {
            let x = at.elapsed().as_secs_f32() / FADE.as_secs_f32();
            if x >= 1. {
                0.
            } else {
                1. - glass_ui::Curve::Standard.at(x)
            }
        });
        let crossing = show_fade > 0.;
        let moving = s.fps > 0 || fading || ramping || strength > 0. || crossing || leaning;
        let key = Key {
            scene: s.scene,
            oled: s.oled,
            dim: s.dim,
            amp: s.amp,
            minute: match s.scene {
                Scene::Depth if s.clock != Clock::Off => minute,
                _ => 0,
            },
            picture: version,
            wet: s.wet,
            night: s.solar.night,
        };
        if !moving && faded.is_none() && !due(still, key, now) {
            panel.pump()?;
        } else {
            let size = panel.gpu.size();
            let frame = Frame {
                size,
                scale: dip * size[0] as f32 / glass_sys::preview::screen_width().max(1) as f32,
                fit: panel.gpu.fit,
                clock: deep.mode(),
                lean: lean.at,
                pointer: pointer.at,
                pointer_on: over,
                minute,
            };
            let numbers = s.uniform(t as f32, light, &frame);
            let uniform = if s.scene == Scene::Velvet {
                s.velvet(t as f32, light, frame.fit)
            } else {
                numbers
            };
            let over_it = gpu::Over {
                wet: (strength > 0.).then(|| {
                    let clock = started.elapsed().as_secs_f32() % 3600.;
                    wet_over(numbers, clock, falling, strength)
                }),
                fade: show_fade,
            };
            // The spring and the crossfade are paced by the screen: 60 frames plugged in.
            let sync = match (leaning || crossing, s.ac) {
                (true, true) => 2,
                (true, false) => 4,
                _ => 1,
            };
            panel.draw(uniform, over_it, sync)?;
            if !crossing {
                faded = None;
            }
            still = (!moving).then_some((now, key));
        }
        ready.store(true, Release);

        // Sleep until the next frame, the next minute, or the pointer.
        let step = if leaning || crossing {
            Duration::ZERO
        } else if ramping || strength > 0. {
            Duration::from_secs_f64(1. / 30.)
        } else if s.fps > 0 || fading {
            Duration::from_secs_f64(1. / if fading { 12. } else { f64::from(s.fps) })
        } else if key.minute != 0 {
            depth::to_next_minute(local.wSecond, local.wMilliseconds).min(Duration::from_secs(2))
        } else {
            Duration::from_secs(2)
        };
        next += step;
        if next < Instant::now() || next > now + step {
            next = now + step
        }
        if follows && !leaning && !s.held {
            match arm_at {
                Some(at) if at > Instant::now() => next = next.min(at),
                _ => {
                    arm_at = None;
                    wake.arm();
                }
            }
        } else {
            wake.disarm();
        }
    }
}
/// The scene `setting` as it stands now, `size` px, packed BGRA: the Settings tiles and the
/// little screen of the 3D laptop. Its own graphics device, all freed; call it on a worker.
/// None when it has no picture to show (no art, or the Windows picture does not "Fill").
pub fn still(setting: &str, size: [u32; 2]) -> Option<Vec<u8>> {
    let _worker = glass_sys::status::Worker::new().ok()?;
    let settings = glass_core::shared().ok()?;
    let mut state = State::read(&settings, glass_sys::status::power().ok().as_ref());
    state.scene = Scene::parse(Some(setting));
    draw_still(&state, size).ok()
}
fn draw_still(state: &State, [w, h]: [u32; 2]) -> crate::Result<Vec<u8>> {
    let version = if state.scene.photo() {
        glass_sys::wallpaper::version().ok_or("picture")?
    } else {
        0
    };
    let path = picture_path(state.scene);
    let mut gpu = gpu::Gpu::new(None, w, h, state.scene, path.as_deref())?;
    let minute = unix_now().div_euclid(60) as u64;
    let mut deep = Deep::default();
    if state.scene == Scene::Depth {
        deep.prepare(&mut gpu, state, version, minute)?;
    }
    let frame = Frame {
        size: [w, h],
        scale: dpi() * w as f32 / glass_sys::preview::screen_width().max(1) as f32,
        fit: gpu.fit,
        clock: deep.mode(),
        lean: [0.; 2],
        pointer: [0.; 2],
        pointer_on: false,
        minute,
    };
    let numbers = if state.scene == Scene::Velvet {
        state.velvet(20., 1., gpu.fit)
    } else {
        state.uniform(20., 1., &frame)
    };
    gpu.draw(numbers, gpu::Over::default(), 0)?;
    Ok(gpu.pixels()?)
}
#[test]
fn velvet_sunrise_rollover() {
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
#[cfg(test)]
fn no_settings() -> Settings {
    let dir = std::env::temp_dir().join(format!("glass-velvet-{}", std::process::id()));
    Settings::open(&dir, None).expect("settings in the temp folder")
}
/// The moon's month, the box of one picture and when a resting wallpaper is drawn again.
#[test]
fn a_resting_wallpaper_draws_only_when_something_changed() {
    let new_moon = 947_182_440;
    assert!(moon(new_moon) < 0.001);
    assert!((moon(new_moon + 1_275_721) - 0.5).abs() < 0.001, "full");
    assert_eq!(
        saved_box(Some("9:0.1,0.1,0.2,0.2")),
        Some((9, [0.1, 0.1, 0.2, 0.2]))
    );
    assert_eq!(saved_box(Some("junk")), None);
    let t = Instant::now();
    let key = |scene, minute, night| Key {
        scene,
        minute,
        night,
        ..Key::default()
    };
    let depth = key(Scene::Depth, 5, 0.);
    assert!(due(None, depth, t));
    // Ten idle seconds, and hours: not one frame until the minute turns.
    for s in [1, 10, 3600] {
        assert!(!due(Some((t, depth)), depth, t + Duration::from_secs(s)));
    }
    // Nor while the light fades at dawn and dusk.
    for scene in [Scene::Depth, Scene::Photo] {
        let was = Some((t, key(scene, 5, 0.4)));
        assert!(!due(was, key(scene, 5, 0.41), t + Duration::from_secs(1)));
    }
    assert!(due(Some((t, depth)), key(Scene::Depth, 6, 0.), t));
    let sky = key(Scene::Sky, 0, 0.2);
    let was = Some((t, sky));
    assert!(!due(
        was,
        key(Scene::Sky, 0, 0.21),
        t + Duration::from_secs(29)
    ));
    assert!(due(was, sky, t + Duration::from_secs(30)));
}
/// Rain over the owner's own picture never tints Windows.
#[test]
fn only_velvet_tints_windows() {
    let src = include_str!("velvet.rs");
    assert!(src.contains(concat!(
        "let tints = enabled && ",
        "scene == Scene::Velvet;"
    )));
    assert!(src.contains(concat!("tints\n            && ", "!pause")));
}
/// Every scene off screen, at noon and at midnight: the pictures are in `GLASS_V6_PROOF`.
/// None of them needs the art file.
#[test]
fn every_scene_draws_off_screen() -> crate::Result<()> {
    if glass_sys::desktop::game_holds_screen() {
        return Ok(());
    }
    let _worker = glass_sys::status::Worker::new()?;
    let (w, h) = (480u32, 300u32);
    let proof = std::env::var_os("GLASS_V6_PROOF").map(std::path::PathBuf::from);
    let mut state = State::read(&no_settings(), None);
    (state.amp, state.oled) = (0.42, true);
    for (name, scene) in [
        ("sky", Scene::Sky),
        ("aurora", Scene::Aurora),
        ("drift", Scene::Drift),
        ("ocean", Scene::Ocean),
        ("fireflies", Scene::Fireflies),
    ] {
        let mut gpu = gpu::Gpu::new(None, w, h, scene, None)?;
        let mut shot = |at: f64, t: f32, label: &str| -> crate::Result<Vec<u8>> {
            state.scene = scene;
            state.solar = daylight_curve(at, 6., 18.);
            state.moon = 0.4;
            let frame = Frame {
                size: [w, h],
                scale: 1.,
                fit: [1.; 2],
                clock: 0,
                lean: [0.; 2],
                pointer: [0.; 2],
                pointer_on: false,
                minute: 3,
            };
            gpu.draw(state.uniform(t, 1., &frame), gpu::Over::default(), 0)?;
            let px = gpu.pixels()?;
            if let Some(dir) = &proof {
                glass_ui::diagnostics::png(
                    &dir.join(format!("{name}-{label}.png")),
                    w,
                    h,
                    px.clone(),
                )?;
            }
            Ok(px)
        };
        let noon = shot(12., 10., "noon")?;
        let night = shot(0., 10., "night")?;
        assert!(noon != night, "{name}");
        assert!(
            night == shot(0., 10., "night")?,
            "{name}: the same time, the same picture"
        );
        assert!(
            noon.as_chunks::<4>().0.iter().any(|p| p[..] != noon[..4]),
            "{name}: one colour"
        );
        // Dark enough at midnight for the icon names, and for the OLED.
        let light: u64 = night
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| u64::from(p[0]) * 7 + u64::from(p[1]) * 72 + u64::from(p[2]) * 21)
            .sum();
        let mean = light as f64 / (f64::from(w * h) * 100. * 255.);
        assert!(mean < 0.15, "{name}: {mean}");
        // Living sky moves with the sun alone; the others on their own.
        let later = shot(0., 17., "night-later")?;
        if scene != Scene::Sky {
            assert!(night != later, "{name} stands still");
        }
    }
    // The weather over a scene, and the frame before fading over it.
    let mut gpu = gpu::Gpu::new(None, w, h, Scene::Drift, None)?;
    let frame = Frame {
        size: [w, h],
        scale: 1.,
        fit: [1.; 2],
        clock: 0,
        lean: [0.; 2],
        pointer: [0.; 2],
        pointer_on: false,
        minute: 3,
    };
    state.scene = Scene::Drift;
    let numbers = state.uniform(3., 1., &frame);
    let mut draw = |wet: Option<Uniform>| -> crate::Result<Vec<u8>> {
        gpu.draw(numbers, gpu::Over { wet, fade: 0. }, 0)?;
        Ok(gpu.pixels()?)
    };
    let dry = draw(None)?;
    assert!(
        dry == draw(Some(wet_over(numbers, 2., 2, 0.)))?,
        "no strength, no change"
    );
    let snow = draw(Some(wet_over(numbers, 2., 2, 1.)))?;
    let rain = draw(Some(wet_over(numbers, 2., 1, 1.)))?;
    assert!(snow != dry && rain != dry && snow != rain);
    for (name, px) in [("snow", &snow), ("rain", &rain)] {
        let same = dry
            .as_chunks::<4>()
            .0
            .iter()
            .zip(px.as_chunks::<4>().0.iter())
            .filter(|(a, b)| a == b)
            .count();
        assert!(same * 2 > (w * h) as usize, "{name} covers the picture");
        if let Some(dir) = &proof {
            glass_ui::diagnostics::png(
                &dir.join(format!("weather-{name}.png")),
                w,
                h,
                px.to_vec(),
            )?;
        }
    }
    gpu.keep_old()?;
    gpu.set_scene(Scene::Sky, None)?;
    gpu.draw(
        numbers,
        gpu::Over {
            wet: None,
            fade: 1.,
        },
        0,
    )?;
    assert!(
        gpu.pixels()? == dry,
        "a fade starts on the scene that was there"
    );
    Ok(())
}
/// The layered wallpaper off screen: at rest exactly the picture, the clock behind the subject,
/// and a lean that moves it.
#[test]
fn the_depth_layers_draw_the_picture_and_the_clock() -> crate::Result<()> {
    if glass_sys::desktop::game_holds_screen() {
        return Ok(());
    }
    let _worker = glass_sys::status::Worker::new()?;
    let (w, h) = (480u32, 300u32);
    // A disc on a sky over dark ground, its top in the clock's place.
    let disc = |x: u32, y: u32| x.abs_diff(240).pow(2) + y.abs_diff(190).pow(2) <= 90 * 90;
    let picture: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            if disc(x, y) {
                [40, 60, 220, 255]
            } else if y > 230 {
                [40, 70, 50, 255]
            } else {
                [230, 180 - (y / 6) as u8, 120, 255]
            }
        })
        .collect();
    let file = std::env::temp_dir().join(format!("glass-depth-{}.png", std::process::id()));
    glass_ui::diagnostics::png(&file, w, h, picture.clone())?;
    let mut gpu = gpu::Gpu::new(None, w, h, Scene::Depth, Some(&file))?;
    let layers = depth::layers(&picture, [w, h], None);
    let words = ["10:48", "Sunday, 27 December"].map(String::from);
    let (glyphs, _) = depth::draw_clock([w, h], 0.7, &words).ok_or("clock")?;
    gpu.upload(1, [w, h], DXGI_FORMAT_B8G8R8A8_UNORM, &layers.fill, false)?;
    gpu.upload(2, [w, h], DXGI_FORMAT_R8G8_UNORM, &layers.pairs, false)?;
    gpu.upload(3, [w, h], DXGI_FORMAT_R8_UNORM, &glyphs, true)?;
    let mut state = State::read(&no_settings(), None);
    (state.scene, state.solid) = (Scene::Depth, false);
    let mut shot = |clock: u8, lean: [f32; 2]| -> crate::Result<Vec<u8>> {
        let frame = Frame {
            size: [w, h],
            scale: 0.7,
            fit: gpu.fit,
            clock,
            lean,
            pointer: [0.; 2],
            pointer_on: false,
            minute: 0,
        };
        gpu.draw(state.uniform(0., 1., &frame), gpu::Over::default(), 0)?;
        Ok(gpu.pixels()?)
    };
    let (rest, behind, front, leaned) = (
        shot(0, [0.; 2])?,
        shot(1, [0.; 2])?,
        shot(2, [0.; 2])?,
        shot(1, [1., 0.])?,
    );
    let _ = std::fs::remove_file(&file);
    let apart =
        |a: &[u8], b: &[u8], i: usize| (0..3).any(|c| a[i * 4 + c].abs_diff(b[i * 4 + c]) > 2);
    let count = |a: &[u8], b: &[u8]| (0..(w * h) as usize).filter(|&i| apart(a, b, i)).count();
    // Only the disc's own soft edge may differ from the photo.
    assert!(count(&rest, &picture) < 700, "{}", count(&rest, &picture));
    let inside = (100 * w + 240) as usize;
    assert!(
        disc(240, 100) && !apart(&behind, &rest, inside),
        "the disc hides the clock"
    );
    assert!(count(&behind, &rest) > 1500, "the clock shows beside it");
    assert!(
        count(&front, &behind) > 200,
        "in front it lies over the disc"
    );
    assert!(
        count(&leaned, &behind) > 500,
        "the pointer moves the layers"
    );
    if let Some(dir) = std::env::var_os("GLASS_V6_PROOF").map(std::path::PathBuf::from) {
        for (name, px) in [("behind", behind), ("front", front), ("leaned", leaned)] {
            glass_ui::diagnostics::png(&dir.join(format!("depth-{name}.png")), w, h, px)?;
        }
    }
    Ok(())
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
