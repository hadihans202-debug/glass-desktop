use std::time::Instant;
use windows::{
    Foundation::TimeSpan,
    UI::Composition::*,
    Win32::UI::WindowsAndMessaging::*,
    core::{Interface, Result, h},
};
use windows_numerics::Vector3;

/// Named springs (response s, damping ratio). `Default` is `Smooth`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Preset {
    Default,
    Snappy,
    Bouncy,
    Gentle,
    /// Press down/up, knobs, magnify follow.
    Press,
    Smooth,
}
impl Preset {
    pub fn params(self) -> (f32, f32) {
        match self {
            Self::Default | Self::Smooth => (0.35, 1.),
            Self::Snappy => (0.22, 1.),
            Self::Bouncy => (0.40, 0.72),
            Self::Gentle => (0.5, 1.),
            Self::Press => (0.18, 0.86),
        }
    }
}
/// Named fixed-duration curves for the owner's exact millisecond picks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// Emphasized decelerate: popups rising, full screens opening.
    Enter,
    /// Emphasized accelerate: full screens closing.
    Exit,
    /// Standard accelerate: popup and menu close.
    Leave,
    Standard,
    /// Ease-out cubic: fades in, hover in, count-up.
    Out,
    Linear,
}
impl Curve {
    pub fn bezier(self) -> Option<[f32; 4]> {
        match self {
            Self::Enter => Some([0.05, 0.7, 0.1, 1.]),
            Self::Exit => Some([0.3, 0., 0.8, 0.15]),
            Self::Leave => Some([0.3, 0., 1., 1.]),
            Self::Standard => Some([0.2, 0., 0., 1.]),
            Self::Out => Some([0.33, 1., 0.68, 1.]),
            Self::Linear => None,
        }
    }
    /// Eased progress for CPU-side values (count-up numbers), 0..=1 in and out.
    pub fn at(self, t: f32) -> f32 {
        let t = t.clamp(0., 1.);
        let Some([x1, y1, x2, y2]) = self.bezier() else {
            return t;
        };
        let axis = |a: f32, b: f32, u: f32| {
            3. * a * u * (1. - u).powi(2) + 3. * b * u * u * (1. - u) + u.powi(3)
        };
        // x(u) is monotonic for these control points: bisect for the parameter.
        let (mut lo, mut hi) = (0f32, 1f32);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.;
            if axis(x1, x2, mid) < t {
                lo = mid
            } else {
                hi = mid
            }
        }
        axis(y1, y2, (lo + hi) / 2.)
    }
    pub(crate) fn easing(self, c: &Compositor) -> Result<CompositionEasingFunction> {
        use windows_numerics::Vector2;
        match self.bezier() {
            Some([a, b, x, y]) => Ok(c
                .CreateCubicBezierEasingFunction(Vector2::new(a, b), Vector2::new(x, y))?
                .cast()?),
            None => Ok(c.CreateLinearEasingFunction()?.cast()?),
        }
    }
}
#[test]
fn curves() {
    for c in [
        Curve::Enter,
        Curve::Exit,
        Curve::Leave,
        Curve::Standard,
        Curve::Out,
        Curve::Linear,
    ] {
        assert!(c.at(0.).abs() < 1e-4 && (c.at(1.) - 1.).abs() < 1e-4);
        let mut last = 0.;
        for i in 1..=50 {
            let v = c.at(i as f32 / 50.);
            assert!(v + 1e-4 >= last, "{c:?} not monotonic");
            last = v;
        }
    }
    // Ease-out is ahead of linear at mid-time; accelerate curves are behind.
    assert!(Curve::Out.at(0.5) > 0.8 && Curve::Leave.at(0.5) < 0.5 && Curve::Exit.at(0.5) < 0.5);
}
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub preset: Preset,
    pub fade: bool,
    pub live: bool,
    pub instant: bool,
    pub speed: f32,
}
pub fn windows_motion() -> Result<bool> {
    let mut on = 0u32;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes a single BOOL into on.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?
    }
    Ok(on != 0)
}
impl Motion {
    /// Reduce motion crossfades in 150 ms; otherwise 120 ms scaled by speed.
    pub(crate) fn fade_duration(self) -> TimeSpan {
        TimeSpan {
            Duration: if self.fade {
                1_500_000
            } else {
                (1200000. / self.speed) as i64
            },
        }
    }
    /// Re-read Windows animations, power and the game gate now. Call on open and on
    /// every settings, AC/battery or game change instead of caching one resolve.
    pub fn current<'a>(preset: Preset, id: &str, read: impl Fn(&str) -> Option<&'a str>) -> Self {
        Self::resolve(
            preset,
            id,
            read,
            windows_motion().unwrap_or(true),
            {
                crate::liquid::invalidate_supply();
                !crate::liquid::on_mains()
            },
            glass_sys::desktop::game_holds_screen(),
        )
    }
    pub fn resolve<'a>(
        preset: Preset,
        id: &str,
        read: impl Fn(&str) -> Option<&'a str>,
        windows: bool,
        battery: bool,
        game: bool,
    ) -> Self {
        let on = |key: &str| !matches!(read(key), Some("0" | "false" | "off"));
        let local = format!("anim_{id}");
        let instant = !on("anim") || !on(&local) || (game && on("anim_game_pause"));
        let fade = matches!(read("reduce_motion"), Some("1" | "true" | "on"))
            || (!windows && on("anim_follow_windows"));
        let simple = battery && id != "battery_low" && on("anim_battery_simple");
        let speed = read(&format!("{local}_speed"))
            .and_then(|v| v.parse().ok())
            .filter(|v| (0.5..=2.).contains(v))
            .unwrap_or(1.);
        // shortcut: map individual V1 styles in phases 1-3.
        let preset = if simple {
            Preset::Default
        } else if read(&format!("{local}_style"))
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|v| v >= 1)
        {
            Preset::Gentle
        } else {
            preset
        };
        Self {
            preset,
            fade,
            live: !simple && !instant && !fade,
            instant,
            speed,
        }
    }
}
// Closed form of the damped oscillator. Only evaluated at a change of target.
struct Flight {
    start: Instant,
    from: Vector3,
    to: Vector3,
    velocity: Vector3,
    period: f32,
    damping: f32,
}
impl Flight {
    fn state(&self, t: f32) -> (Vector3, Vector3) {
        let w = std::f32::consts::TAU / self.period;
        let a = w * self.damping;
        let b = w * (1. - self.damping * self.damping).sqrt();
        let (sin, cos) = (b * t).sin_cos();
        let k = if b == 0. { t } else { sin / b };
        let d = self.from - self.to;
        let e = (-a * t).exp();
        (
            self.to + (d * cos + (self.velocity + d * a) * k) * e,
            (self.velocity * cos - (self.velocity * a + d * (w * w)) * k) * e,
        )
    }
}
/// The same oscillator as linear keyframes, from `skip` seconds into it: how long they run
/// (s) and the (progress, value) corners, within a thousandth of the swing. `start` and
/// `speed` (per second) are where an interrupted flight is (`Flight::state`).
fn baked(
    [start, to, speed]: [f32; 3],
    skip: f32,
    period: f32,
    damping: f32,
) -> (f32, Vec<(f32, f32)>) {
    let w = std::f32::consts::TAU / period;
    let swing = (to - start).abs().max(speed.abs() / w);
    // Turned round right at the target: measured from a hair beside it.
    let least = swing * 1e-4;
    let d = if (to - start).abs() < least {
        least
    } else {
        to - start
    };
    let curve = crate::bake::bake(w * w, 2. * damping * w, speed / d, 1e-3 * swing / d.abs());
    let skip = (skip / curve.duration).min(0.5);
    let after = curve.frames.partition_point(|f| f.0 <= skip);
    let [(t0, x0), (t1, x1)] = [curve.frames[after - 1], curve.frames[after]];
    let first = (skip, x0 + (x1 - x0) * (skip - t0) / (t1 - t0));
    let frames = std::iter::once(first)
        .chain(curve.frames[after..].iter().copied())
        .map(|(t, x)| ((t - skip) / (1. - skip), to + d * (x - 1.)))
        .collect();
    (curve.duration * (1. - skip), frames)
}
#[test]
fn baked_press_is_the_same_spring() {
    let (period, damping) = Preset::Press.params();
    let go = |from: f32, to: f32, speed: f32| Flight {
        start: Instant::now(),
        from: Vector3::new(from, 0., 0.),
        to: Vector3::new(to, 0., 0.),
        velocity: Vector3::new(speed, 0., 0.),
        period,
        damping,
    };
    // What the keyframes show at `t`, against the spring itself.
    let check = |f: &Flight, swing: f32| {
        let (start, to) = (f.from.X, f.to.X);
        let skip = 1. / 120.;
        let (length, frames) = baked([start, to, f.velocity.X], skip, period, damping);
        assert_eq!(frames[0].0, 0.);
        assert!((0.05..0.6).contains(&length), "{length} s");
        assert_eq!(frames.last(), Some(&(1., to)));
        for i in 0..=600 {
            let t = i as f32 / 1000.;
            let mut a = frames[0];
            let mut shown = to;
            for &b in &frames[1..] {
                if t / length <= b.0 {
                    shown = a.1 + (b.1 - a.1) * (t / length - a.0) / (b.0 - a.0);
                    break;
                }
                a = b;
            }
            let off = (shown - f.state(t + skip).0.X).abs();
            assert!(
                off < 1.2e-3 * swing,
                "{off} off at {t} s from {start} to {to}"
            );
        }
    };
    let press = go(1., 0.94, 0.);
    check(&press, 0.06);
    // Released at any moment, and pressed again during that.
    for ms in 1..250 {
        let (p, v) = press.state(ms as f32 / 1000.);
        let release = go(p.X, 1., v.X);
        check(&release, 0.06);
        let (p, v) = release.state(0.03);
        check(&go(p.X, 0.94, v.X), 0.06);
    }
    // Turned round exactly at the target, still moving.
    check(&go(0.97, 0.97, -0.8), 0.8 * period);
}
#[test]
fn switching_refresh_mid_flight_preserves_motion_and_reversal() {
    for preset in [
        Preset::Default,
        Preset::Snappy,
        Preset::Gentle,
        Preset::Bouncy,
        Preset::Press,
        Preset::Smooth,
    ] {
        let (period, damping) = preset.params();
        let initial = Flight {
            start: Instant::now(),
            from: Vector3::default(),
            to: Vector3::new(96., 0., 0.),
            velocity: Vector3::default(),
            period,
            damping,
        };
        for (before, after) in [(120, 60), (60, 120)] {
            let switch = (before / 10) as f32 / before as f32;
            let (from, velocity) = initial.state(switch);
            let continued = Flight {
                from,
                velocity,
                ..initial
            };
            let reversed = Flight {
                to: Vector3::default(),
                ..continued
            };
            for n in 0..=after {
                let t = n as f32 / after as f32;
                let (p, v) = continued.state(t);
                let (expected, speed) = initial.state(switch + t);
                assert!((p.X - expected.X).abs() < 0.001);
                assert!((v.X - speed.X).abs() < 0.002);
                let (back, rate) = reversed.state(t);
                assert!(back.X.is_finite() && rate.X.is_finite());
                if n == 0 {
                    assert!((back.X - from.X).abs() < 0.001 && (rate.X - velocity.X).abs() < 0.002);
                }
                if n == after {
                    assert!(back.X.abs() < 0.02);
                }
            }
        }
    }
}
/// Physical bounds relative to the same stationary parent.
#[derive(Clone, Copy)]
pub struct Bounds {
    pub origin: [f32; 2],
    pub size: [f32; 2],
}
impl Bounds {
    pub fn inverse(self, last: Self) -> Result<([f32; 2], [f32; 2])> {
        if !self
            .size
            .into_iter()
            .chain(last.size)
            .all(|x| x.is_finite() && x >= 1.)
            || !self
                .origin
                .into_iter()
                .chain(last.origin)
                .all(|x| x.is_finite())
        {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let delta = std::array::from_fn(|i| self.origin[i].round() - last.origin[i].round());
        let ratio = std::array::from_fn(|i| self.size[i].round() / last.size[i].round());
        Ok((delta, ratio))
    }
}
#[test]
fn flip_bounds() -> Result<()> {
    let first = Bounds {
        origin: [-3.2, 6.6],
        size: [50., 40.],
    };
    let last = Bounds {
        origin: [11., 3.],
        size: [100., 20.],
    };
    assert_eq!(first.inverse(last)?, ([-14., 4.], [0.5, 2.]));
    assert!(
        first
            .inverse(Bounds {
                size: [0., 4.],
                ..last
            })
            .is_err()
    );
    Ok(())
}
pub struct Transform {
    template: SpringScalarNaturalMotionAnimation,
    layer: ContainerVisual,
    offset: Option<Flight>,
    scale: Option<Flight>,
    size: Option<Flight>,
    tilt: Option<Flight>,
    /// When the running `Host::turn` lands.
    pub(crate) turning: Option<Instant>,
    // The depth of a held press: a FLIP while held keeps it instead of ending it.
    held: Option<f32>,
}
thread_local! {
    /// Presses ([0]) and any visual change ([1]) made on this UI thread, so the input
    /// engine can tell whether a surface answered an event with its own feedback.
    static TOUCHED: std::cell::Cell<[u32; 2]> = const { std::cell::Cell::new([0; 2]) };
}
pub(crate) fn touched() -> [u32; 2] {
    TOUCHED.get()
}
pub(crate) fn touch(press: bool) {
    let [p, v] = TOUCHED.get();
    TOUCHED.set([p.wrapping_add(press.into()), v.wrapping_add(1)]);
}
const OWN: &windows::core::HSTRING = h!("GlassOwnPress");
/// A surface drives this layer's transform itself (`Transform::new`, `Host::anchored`):
/// the engine's default press stays off it and its parents' hit areas.
pub(crate) fn surface_owned(layer: &ContainerVisual) -> bool {
    let mut v = 0.;
    layer
        .Properties()
        .and_then(|p| p.TryGetScalar(OWN, &mut v))
        .is_ok_and(|s| s == CompositionGetValueStatus::Succeeded)
}
impl Transform {
    /// Its geometry was dropped with a remount: the next resize starts from the new one.
    pub(crate) fn forget_size(&mut self) {
        self.size = None;
    }
    pub fn new(layer: &ContainerVisual) -> Result<Self> {
        layer.Properties()?.InsertScalar(OWN, 1.)?;
        Self::owned(layer)
    }
    /// The engine's own transform (FLIP, press, pop): it leaves the layer unmarked.
    pub(crate) fn owned(layer: &ContainerVisual) -> Result<Self> {
        Ok(Self {
            template: layer.Compositor()?.CreateSpringScalarAnimation()?,
            layer: layer.clone(),
            offset: None,
            scale: None,
            size: None,
            tilt: None,
            turning: None,
            held: None,
        })
    }
    pub(crate) fn drives(&self, layer: &ContainerVisual) -> bool {
        self.layer == *layer
    }
    /// Ends a running offset flight at its target; scale and size go on.
    pub(crate) fn land(&mut self) -> Result<()> {
        let Some(f) = self.offset.take() else {
            return Ok(());
        };
        let layer: CompositionObject = self.layer.cast()?;
        constant(&layer, h!("Offset.X"), f.to.X)?;
        constant(&layer, h!("Offset.Y"), f.to.Y)
    }
    /// Where the offset is heading (px).
    pub(crate) fn aim(&self) -> [f32; 2] {
        self.offset.as_ref().map_or([0.; 2], |f| [f.to.X, f.to.Y])
    }
    /// Spring the "RX" and "RY" angles of `Host::tilt`; `None` lays it flat at once.
    pub(crate) fn lean(
        &mut self,
        props: &CompositionPropertySet,
        to: Option<[f32; 2]>,
        motion: Motion,
    ) -> Result<()> {
        let Some([rx, ry]) = to else {
            self.tilt = None;
            constant(&props.cast()?, h!("RX"), 0.)?;
            return constant(&props.cast()?, h!("RY"), 0.);
        };
        // The angles are written here only, so with no track they are at rest at 0.
        Self::channel(
            &self.template,
            &props.cast()?,
            &mut self.tilt,
            (Vector3::default(), Vector3::new(rx, ry, 0.)),
            [h!("RX"), h!("RY")],
            motion,
            None,
        )
    }
    /// Spring the "Over" of `Host::turn_over` (0 or 1), or take it as already there (`None`).
    pub(crate) fn over(
        &mut self,
        props: &CompositionPropertySet,
        to: f32,
        motion: Option<Motion>,
    ) -> Result<()> {
        let at = |x| Vector3::new(x, 0., 0.);
        let Some(motion) = motion else {
            self.tilt = Some(Flight {
                start: Instant::now(),
                from: at(to),
                to: at(to),
                velocity: Vector3::default(),
                period: 1.,
                damping: 1.,
            });
            return Ok(());
        };
        let key = h!("Over");
        Self::channel(
            &self.template,
            &props.cast()?,
            &mut self.tilt,
            (at(1. - to), at(to)),
            [key, key],
            motion,
            None,
        )
    }
    /// Estimate an interrupted spring at pointer-down without blocking for a GPU readback.
    pub fn moving_origin(&self) -> Option<[f32; 2]> {
        self.offset.as_ref().map(|flight| {
            let (p, _) = flight.state(flight.start.elapsed().as_secs_f32());
            [p.X, p.Y]
        })
    }
    /// Apply to the already prepared final-sized layer before its first commit.
    pub fn flip(&mut self, first: Bounds, last: Bounds, motion: Motion) -> Result<()> {
        let (delta, _) = first.inverse(last)?;
        if self.offset.is_none() && self.scale.is_none() && !motion.fade && !motion.instant {
            self.layer.SetOffset(Vector3::new(
                last.origin[0].round() + delta[0],
                last.origin[1].round() + delta[1],
                0.,
            ))?;
        }
        let k = self.held.unwrap_or(1.);
        self.target(last.origin, [k, k], motion)
    }
    /// Animate only scale. Layout owns the offset, even during a press. A FLIP
    /// while the press is held moves the layer and keeps the pressed scale.
    pub fn press(&mut self, scale: f32, motion: Motion) -> Result<()> {
        if !(0.1..=2.).contains(&scale) {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        touch(true);
        self.held = (scale != 1. && !motion.instant && !motion.fade).then_some(scale);
        if motion.instant || motion.fade {
            self.scale = None;
            self.layer.StopAnimation(h!("Scale.X"))?;
            self.layer.StopAnimation(h!("Scale.Y"))?;
            self.layer.SetScale(Vector3::new(1., 1., 1.))?;
            return self.opacity(if motion.fade && scale < 1. { 0.75 } else { 1. }, motion);
        }
        Self::channel(
            &self.template,
            &self.layer.cast()?,
            &mut self.scale,
            (self.layer.Scale()?, Vector3::new(scale, scale, 1.)),
            [h!("Scale.X"), h!("Scale.Y")],
            motion,
            None,
        )
    }
    /// Spring the scale from `from` to 1 on `motion.preset` (a pop). A pop while
    /// the scale is still moving restarts from `from`, like a fresh press.
    pub(crate) fn pop(&mut self, from: f32, motion: Motion) -> Result<()> {
        if !(0.1..=2.).contains(&from) {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        self.held = None;
        if motion.instant || motion.fade {
            return self.press(1., motion);
        }
        use windows::Foundation::{IReference, PropertyValue};
        let (period, damping) = motion.preset.params();
        let period = period / motion.speed;
        // A fresh spring: the shared template must never carry an InitialValue.
        let spring = self.layer.Compositor()?.CreateSpringScalarAnimation()?;
        spring.SetPeriod(TimeSpan {
            Duration: (period / std::f32::consts::TAU * 1e7) as i64,
        })?;
        spring.SetDampingRatio(damping)?;
        let one: IReference<f32> = PropertyValue::CreateSingle(1.)?.cast()?;
        let start: IReference<f32> = PropertyValue::CreateSingle(from)?.cast()?;
        spring.SetFinalValue(&one)?;
        spring.SetInitialValue(&start)?;
        self.layer.StartAnimation(h!("Scale.X"), &spring)?;
        self.layer.StartAnimation(h!("Scale.Y"), &spring)?;
        self.scale = Some(Flight {
            start: Instant::now(),
            from: Vector3::new(from, from, 1.),
            to: Vector3::new(1., 1., 1.),
            velocity: Vector3::default(),
            period,
            damping,
        });
        Ok(())
    }
    /// Keyframed offset through `keys` (physical offset, ms from now), e.g. a launch
    /// hop: up on `Curve::Out`, falls on `Curve::Leave`. It ends on the last key and
    /// hands that value back to the spring, so a later `target` retargets from it.
    /// Reduce motion and instant go straight to the last key.
    pub fn hop(&mut self, keys: &[([f32; 2], f32)], motion: Motion) -> Result<()> {
        let valid = !keys.is_empty()
            && keys.len() <= 16
            && keys.windows(2).all(|w| w[1].1 > w[0].1)
            && keys
                .iter()
                .all(|(v, ms)| v.iter().all(|x| x.is_finite()) && (1. ..=10_000.).contains(ms));
        if !valid {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let end = keys[keys.len() - 1].0;
        let rest = Vector3::new(end[0].round(), end[1].round(), 0.);
        let obj: CompositionObject = self.layer.cast()?;
        if motion.instant || motion.fade {
            constant(&obj, h!("Offset.X"), rest.X)?;
            constant(&obj, h!("Offset.Y"), rest.Y)?;
            self.offset = None;
            return Ok(());
        }
        let c = self.layer.Compositor()?;
        let (up, down) = (Curve::Out.easing(&c)?, Curve::Leave.easing(&c)?);
        let total = keys[keys.len() - 1].1;
        let length = crate::effects::time(total, motion);
        let mut last = self
            .moving_origin()
            .unwrap_or_else(|| self.layer.Offset().map(|o| [o.X, o.Y]).unwrap_or_default());
        let x = c.CreateScalarKeyFrameAnimation()?;
        let y = c.CreateScalarKeyFrameAnimation()?;
        for (v, ms) in keys {
            // Away from the resting end it decelerates; back towards it, it falls.
            let away =
                (v[0] - end[0]).hypot(v[1] - end[1]) > (last[0] - end[0]).hypot(last[1] - end[1]);
            let ease = if away { &up } else { &down };
            x.InsertKeyFrameWithEasingFunction(ms / total, v[0].round(), ease)?;
            y.InsertKeyFrameWithEasingFunction(ms / total, v[1].round(), ease)?;
            last = *v;
        }
        for (key, a) in [(h!("Offset.X"), x), (h!("Offset.Y"), y)] {
            a.SetDuration(length)?;
            obj.StartAnimation(key, &a)?;
        }
        let (period, damping) = motion.preset.params();
        self.offset = Some(Flight {
            start: Instant::now() + std::time::Duration::from_nanos(length.Duration as u64 * 100),
            from: rest,
            to: rest,
            velocity: Vector3::default(),
            period: period / motion.speed,
            damping,
        });
        Ok(())
    }
    pub fn opacity(&self, opacity: f32, motion: Motion) -> Result<()> {
        if !(0.0..=1.0).contains(&opacity) {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        if motion.instant {
            return self.layer.SetOpacity(opacity);
        }
        let c = self.layer.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrameWithEasingFunction(1., opacity, &Curve::Out.easing(&c)?)?;
        a.SetDuration(motion.fade_duration())?;
        self.layer.StartAnimation(h!("Opacity"), &a)
    }
    /// A drag's release: spring from where the finger left the layer (`from`, as the
    /// instant drag set it) to `to`, carrying the finger's `velocity` (px/s), so the
    /// motion continues instead of restarting from rest. Scale settles at 1.
    pub fn fling(
        &mut self,
        from: [f32; 2],
        to: [f32; 2],
        velocity: [f32; 2],
        motion: Motion,
    ) -> Result<()> {
        if !from.iter().chain(&velocity).all(|v| v.is_finite()) {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        if motion.fade || motion.instant {
            return self.target(to, [1.; 2], motion);
        }
        let (period, damping) = motion.preset.params();
        let at = Vector3::new(from[0].round(), from[1].round(), 0.);
        self.offset = Some(Flight {
            start: Instant::now(),
            from: at,
            to: at,
            velocity: Vector3::new(velocity[0], velocity[1], 0.),
            period: period / motion.speed,
            damping,
        });
        let frame =
            crate::diagnostics::refresh_grid().map_or(1. / 120., |(_, p, _)| p as f32 / 1e7);
        let obj: &CompositionObject = &self.layer.cast()?;
        let to = Vector3::new(to[0].round(), to[1].round(), 0.);
        Self::channel(
            &self.template,
            obj,
            &mut self.offset,
            (self.layer.Offset()?, to),
            [h!("Offset.X"), h!("Offset.Y")],
            motion,
            Some(frame),
        )?;
        Self::channel(
            &self.template,
            obj,
            &mut self.scale,
            (self.layer.Scale()?, Vector3::new(1., 1., 1.)),
            [h!("Scale.X"), h!("Scale.Y")],
            motion,
            None,
        )
    }
    /// Offsets in physical pixels, scale about the visual origin. For FLIP, start at
    /// the old bounds and target the new layout origin and unit scale.
    pub fn target(&mut self, xy: [f32; 2], size: [f32; 2], motion: Motion) -> Result<()> {
        if !xy.iter().all(|x| x.is_finite())
            || !size.iter().all(|x| x.is_finite() && *x > 0.)
            || !(0.5..=2.).contains(&motion.speed)
        {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let pos = Vector3::new(xy[0].round(), xy[1].round(), 0.);
        let scale = Vector3::new(size[0], size[1], 1.);
        let v = &self.layer;
        if motion.fade || motion.instant {
            if self.offset.is_none()
                && self.scale.is_none()
                && pos == v.Offset()?
                && scale == v.Scale()?
            {
                return Ok(());
            }
            // Stopping a spring and writing its base in one commit can restore stale
            // values. Replace each active channel with a constant, sub-frame keyframe.
            for (key, end) in [
                (h!("Offset.X"), pos.X),
                (h!("Offset.Y"), pos.Y),
                (h!("Scale.X"), scale.X),
                (h!("Scale.Y"), scale.Y),
            ] {
                constant(&v.cast()?, key, end)?;
            }
            self.offset = None;
            self.scale = None;
            if motion.instant {
                v.StopAnimation(h!("Opacity"))?;
                return v.SetOpacity(1.);
            }
            let fade = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
            fade.InsertKeyFrame(0., 0.45)?;
            fade.InsertKeyFrame(1., 1.)?;
            fade.SetDuration(motion.fade_duration())?;
            return v.StartAnimation(h!("Opacity"), &fade);
        }
        let obj: &CompositionObject = &v.cast()?;
        Self::channel(
            &self.template,
            obj,
            &mut self.offset,
            (v.Offset()?, pos),
            [h!("Offset.X"), h!("Offset.Y")],
            motion,
            None,
        )?;
        Self::channel(
            &self.template,
            obj,
            &mut self.scale,
            (v.Scale()?, scale),
            [h!("Scale.X"), h!("Scale.Y")],
            motion,
            None,
        )
    }
    pub(crate) fn resize(
        &mut self,
        geo: &CompositionRoundedRectangleGeometry,
        first: [f32; 2],
        last: [f32; 2],
        motion: Motion,
    ) -> Result<()> {
        use windows_numerics::Vector2;
        if motion.instant || motion.fade {
            self.size = None;
            constant(&geo.cast()?, h!("Size.X"), last[0])?;
            constant(&geo.cast()?, h!("Size.Y"), last[1])?;
            return Ok(());
        }
        if self.size.is_none() {
            geo.SetSize(Vector2::new(first[0], first[1]))?;
        }
        let vec = |v: [f32; 2]| Vector3::new(v[0], v[1], 0.);
        Self::channel(
            &self.template,
            &geo.cast()?,
            &mut self.size,
            (vec(first), vec(last)),
            [h!("Size.X"), h!("Size.Y")],
            motion,
            // A remounted plate (iPhone corners) is already at its end size: start the spring from
            // the flight's own value, or the glass snaps while only its shadow travels.
            Some(0.),
        )
    }
    fn channel(
        template: &SpringScalarNaturalMotionAnimation,
        v: &CompositionObject,
        track: &mut Option<Flight>,
        (base, to): (Vector3, Vector3),
        keys: [&windows::core::HSTRING; 2],
        motion: Motion,
        lead: Option<f32>,
    ) -> Result<()> {
        let now = Instant::now();
        let (period, damping) = motion.preset.params();
        let period = period / motion.speed;
        if track.as_ref().is_some_and(|f| f.to == to) || (track.is_none() && base == to) {
            return Ok(());
        }
        let (from, velocity) = track
            .as_ref()
            .map(|f| f.state(now.duration_since(f.start).as_secs_f32()))
            .unwrap_or((base, Vector3::default()));
        use windows::{
            Foundation::{IReference, PropertyValue},
            core::Interface,
        };
        let flight = Flight {
            start: now,
            from,
            to,
            velocity,
            period,
            damping,
        };
        // Windows' own spring stands still for one refresh when it takes over from another
        // motion. The spring under the finger plays the same curve as linear keyframes, from
        // one refresh along, because its start is the picture that is already on screen.
        // shortcut: only `Press`; bake the longer springs too if one is ever seen to stall.
        if motion.preset == Preset::Press {
            let c = v.Compositor()?;
            let linear = c.CreateLinearEasingFunction()?;
            let frame =
                crate::diagnostics::refresh_grid().map_or(1. / 120., |(_, p, _)| p as f32 / 1e7);
            let mut ready = None;
            for (key, start, goal, speed) in [
                (keys[0], from.X, to.X, velocity.X),
                (keys[1], from.Y, to.Y, velocity.Y),
            ] {
                if start == goal && speed == 0. {
                    continue;
                }
                let params = [start, goal, speed];
                let shared = ready.take().filter(|(p, _)| *p == params);
                let a = if let Some((_, a)) = shared {
                    a
                } else {
                    let a = c.CreateScalarKeyFrameAnimation()?;
                    let (length, frames) = baked(params, frame, period, damping);
                    for (at, value) in frames {
                        a.InsertKeyFrameWithEasingFunction(at, value, &linear)?;
                    }
                    a.SetDuration(TimeSpan {
                        Duration: (length * 1e7) as i64,
                    })?;
                    a
                };
                v.StartAnimation(key, &a)?;
                ready = Some((params, a));
            }
            *track = Some(flight);
            return Ok(());
        }
        // StartAnimation snapshots the template. Uniform press scales share
        // one setup, including the boxed target, even on rapid reversals.
        template.SetPeriod(TimeSpan {
            Duration: (period / std::f32::consts::TAU * 1e7) as i64,
        })?;
        template.SetDampingRatio(damping)?;
        let mut prepared = None;
        for (key, start, value, speed) in [
            (keys[0], from.X, to.X, velocity.X),
            (keys[1], from.Y, to.Y, velocity.Y),
        ] {
            if start == value && speed == 0. {
                continue;
            }
            // Omit InitialValue to start at the compositor's current value.
            // A lead starts one frame on, so each axis may need a different start.
            let first = lead.map(|dt| start + speed * dt);
            let params = (value, speed, first);
            if prepared != Some(params) {
                let goal: IReference<f32> = PropertyValue::CreateSingle(value)?.cast()?;
                template.SetFinalValue(&goal)?;
                template.SetInitialVelocity(speed)?;
                let initial = first
                    .map(|v| PropertyValue::CreateSingle(v)?.cast::<IReference<f32>>())
                    .transpose()?;
                template.SetInitialValue(initial.as_ref())?;
                prepared = Some(params);
            }
            v.StartAnimation(key, template)?;
        }
        *track = Some(flight);
        Ok(())
    }
}
#[test]
fn continuity() {
    for p in [
        Preset::Default,
        Preset::Snappy,
        Preset::Gentle,
        Preset::Bouncy,
        Preset::Press,
        Preset::Smooth,
    ] {
        let (period, damping) = p.params();
        let f = Flight {
            start: Instant::now(),
            from: Vector3::default(),
            to: Vector3::new(100., 0., 0.),
            velocity: Vector3::default(),
            period,
            damping,
        };
        for pct in [0.25, 0.5, 0.75] {
            let (from, velocity) = f.state(period * pct);
            let reverse = Flight {
                from,
                velocity,
                to: f.from,
                ..f
            };
            assert_eq!(reverse.state(0.), (from, velocity));
            let (from, velocity) = reverse.state(0.033);
            let again = Flight {
                from,
                velocity,
                ..f
            };
            assert_eq!(again.state(0.), (from, velocity));
            assert!(reverse.state(2.).0.X.abs() < 0.01);
        }
        assert_eq!(
            f.state(period * 0.65).0.X > 100.,
            matches!(p, Preset::Bouncy)
        );
        // Overshoot per spec: bouncy about 4-6 %, press about 1 %, the rest none.
        let peak = (1..400)
            .map(|i| f.state(i as f32 * 0.005).0.X)
            .fold(0f32, f32::max);
        let want = match p {
            Preset::Bouncy => 103.0..107.,
            Preset::Press => 100.0..101.5,
            _ => 99.0..100.01,
        };
        assert!(want.contains(&peak), "{p:?} peaks at {peak}");
    }
}
/// A layer that FLIPs while its press is held keeps the pressed scale; release ends it.
#[test]
fn flip_keeps_a_held_press() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let layer = ui.c.CreateContainerVisual()?;
    layer.SetSize(windows_numerics::Vector2::new(40., 20.))?;
    let m = Motion {
        preset: Preset::Press,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut t = Transform::new(&layer)?;
    let at = |x: f32| Bounds {
        origin: [x, 0.],
        size: [40., 20.],
    };
    let to = |t: &Transform| t.scale.as_ref().map(|f| f.to.X);
    t.press(0.96, m)?;
    t.flip(at(0.), at(30.), m)?;
    assert_eq!(to(&t), Some(0.96));
    t.press(1., m)?;
    t.flip(at(30.), at(60.), m)?;
    assert_eq!(to(&t), Some(1.));
    Ok(())
}
#[test]
fn settings() {
    let policy = |k: &str, v: &str, w, b, g| {
        Motion::resolve(Preset::Default, "test", |x| (x == k).then_some(v), w, b, g)
    };
    for key in ["anim", "anim_test"] {
        assert!(policy(key, "0", true, false, false).instant)
    }
    assert!(policy("reduce_motion", "1", true, false, false).fade);
    assert!(policy("", "", false, false, false).fade);
    assert!(!policy("anim_follow_windows", "0", false, false, false).fade);
    let simple = policy("", "", true, true, false);
    assert!(!simple.fade && !simple.live);
    assert!(policy("", "", true, false, true).instant);
    for (v, s) in [("0.49", 1.), ("0.5", 0.5), ("2", 2.), ("2.01", 1.)] {
        assert_eq!(policy("anim_test_speed", v, true, false, false).speed, s)
    }
}

pub(crate) fn constant(
    v: &CompositionObject,
    key: &windows::core::HSTRING,
    end: f32,
) -> Result<()> {
    let a = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrame(0., end)?;
    a.InsertKeyFrame(1., end)?;
    a.SetDuration(TimeSpan { Duration: 10000 })?;
    v.StartAnimation(key, &a)
}
/// Hidden compositor proof: a release halfway through a press turns round where the layer
/// is, and what is drawn follows the spring the engine computes with.
#[test]
fn a_release_mid_press_turns_round_without_a_jump() -> Result<()> {
    use crate::{Input, Kind, Node, Paint, diagnostics::Observer};
    use std::time::Duration;
    let ui = crate::Ui::new_proof()?;
    let white = Paint::Rect {
        argb: u32::MAX,
        radius: 0.,
        border: None,
    };
    let tree = Node::leaf(200, 40, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![(0, 0, Node::leaf(200, 40, white)?.keyed(2))])?;
    let m = Motion {
        preset: Preset::Press,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut host = ui.host(Kind::Bar, &tree, 100, false)?;
    let mut observer = Observer::proof(&host)?;
    // One clock for both watches: the first can run over its 45 ms on a busy machine.
    let clock = Instant::now();
    let mut watch = |host: &crate::Host, ms| -> Result<Vec<(f32, f32)>> {
        let (mut out, start) = (vec![], Instant::now());
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(1))?;
            observer.inspect_press(|w, _, px| {
                let row = &px[(20 * w * 4) as usize..(21 * w * 4) as usize];
                let wide: u32 = row.as_chunks::<4>().0.iter().map(|p| p[3] as u32).sum();
                out.push((clock.elapsed().as_secs_f32() * 1000., wide as f32 / 255.));
            })?;
        }
        Ok(out)
    };
    watch(&host, 300)?;
    host.press(2, true, 0.5, m)?;
    let down = watch(&host, 45)?;
    host.press(2, false, 1., m)?;
    let mut all = down;
    all.extend(watch(&host, 500)?);
    eprintln!("press for 45 ms, then the release: {all:.1?}");
    let turn = all.iter().map(|s| s.1).fold(200., f32::min);
    assert!((102. ..195.).contains(&turn), "not halfway: {all:?}");
    // The spring's top speed here is about 1.4 px per ms: a jump is far beyond it.
    for w in all.windows(2) {
        let room = 6. + 1.8 * (w[1].0 - w[0].0 + 8.4);
        assert!((w[1].1 - w[0].1).abs() < room, "jumped at {w:?}: {all:?}");
    }
    assert!(all.last().is_some_and(|s| (s.1 - 200.).abs() < 0.5));
    Ok(())
}
