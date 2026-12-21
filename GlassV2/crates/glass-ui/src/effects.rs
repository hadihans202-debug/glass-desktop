//! Event-triggered transitions. Sampled loops run entirely in the compositor.
use crate::{Curve, Host, Motion, Transform};
use windows::{
    Foundation::TimeSpan,
    UI::Composition::{AnimationIterationBehavior, CompositionEasingFunction},
    Win32::Foundation::E_INVALIDARG,
    core::{Interface, Result, h},
};
use windows_numerics::Vector3;
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Loop {
    Height,
    Pulse,
    Sweep,
    Wobble,
    /// A ring that grows and fades out, then starts again (FRIDAY listening).
    Ripple,
    /// Text caret: on 0.5 s, off 0.5 s with 100 ms fades. Calling `cycle` again
    /// restarts it visible (after each key press).
    Blink,
    /// A gentle up-and-down bob of ±2 DIP (download arrow). It moves the layer's
    /// "Shift" translation, so layout and FLIP keep its offset.
    Bob,
}
const RIPPLE: f32 = 0.7;
impl Loop {
    /// Spec period in seconds; `Host::cycle` takes the surface's own.
    pub fn period(self) -> f32 {
        match self {
            Self::Height | Self::Blink => 1.,
            Self::Pulse => 1.6,
            Self::Ripple | Self::Bob => 1.2,
            Self::Sweep | Self::Wobble => 2.,
        }
    }
}
/// How a layer enters or leaves: a fade plus an optional offset (DIP) and
/// scale, after `delay` ms. `ms <= 0` means no animation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Appear {
    pub ms: f32,
    pub delay: f32,
    pub offset: [f32; 2],
    pub scale: f32,
    pub curve: Curve,
}
impl Appear {
    /// Default for a new keyed node: fade 150 ms and scale 0.96 to 1.
    pub const ENTER: Self = Self {
        ms: 150.,
        delay: 0.,
        offset: [0., 0.],
        scale: 0.96,
        curve: Curve::Out,
    };
    /// Default for every departing keyed node: 120 ms fade.
    pub const EXIT: Self = Self {
        ms: 120.,
        delay: 0.,
        offset: [0., 0.],
        scale: 1.,
        curve: Curve::Leave,
    };
    pub const NONE: Self = Self {
        ms: 0.,
        ..Self::EXIT
    };
}
fn has_translation(v: &ContainerVisual) -> Result<bool> {
    let mut t = Vector3::default();
    Ok(v.Properties()?.TryGetVector3(h!("Shift"), &mut t)?
        == windows::UI::Composition::CompositionGetValueStatus::Succeeded)
}
/// A translation on top of the layout offset, so FLIP and layout keep `Offset`.
/// Raw visuals ignore "Translation", so the matrix follows a "Shift" property.
pub(crate) fn shift(
    v: &ContainerVisual,
) -> Result<windows::UI::Composition::CompositionPropertySet> {
    let props = v.Properties()?;
    if !has_translation(v)? {
        props.InsertVector3(h!("Shift"), Vector3::default())?;
        let follow = v.Compositor()?.CreateExpressionAnimationWithExpression(h!(
            "Matrix4x4.CreateFromTranslation(p.Shift)"
        ))?;
        follow.SetReferenceParameter(h!("p"), &props)?;
        v.StartAnimation(h!("TransformMatrix"), &follow)?;
    }
    Ok(props)
}
/// Run `a` on `v` (physical scale `s`). `from_current` continues from the presented
/// value instead of the entry start. Returns the total duration.
pub(crate) fn appear(
    v: &ContainerVisual,
    a: Appear,
    out: bool,
    from_current: bool,
    motion: Motion,
    s: f32,
) -> Result<TimeSpan> {
    let c = v.Compositor()?;
    let still = motion.fade;
    let delay = if still { 0. } else { a.delay.max(0.) };
    let ms = if still { 150. } else { a.ms };
    let total = time(delay + ms, motion);
    let hold = delay / (delay + ms);
    let ease = a.curve.easing(&c)?;
    let current = from_current || out;
    let fade = c.CreateScalarKeyFrameAnimation()?;
    if current {
        if hold > 0. {
            fade.InsertExpressionKeyFrame(hold, h!("this.StartingValue"))?;
        }
    } else {
        fade.InsertKeyFrame(0., 0.)?;
        fade.InsertKeyFrame(hold, 0.)?;
    }
    fade.InsertKeyFrameWithEasingFunction(1., if out { 0. } else { 1. }, &ease)?;
    fade.SetDuration(total)?;
    v.StartAnimation(h!("Opacity"), &fade)?;
    let vectors = |target: &windows::UI::Composition::CompositionObject,
                   key: &windows::core::HSTRING,
                   from: Vector3,
                   to: Vector3|
     -> Result<()> {
        let anim = c.CreateVector3KeyFrameAnimation()?;
        if current {
            if hold > 0. {
                anim.InsertExpressionKeyFrame(hold, h!("this.StartingValue"))?;
            }
        } else {
            anim.InsertKeyFrame(0., from)?;
            anim.InsertKeyFrame(hold, from)?;
        }
        anim.InsertKeyFrameWithEasingFunction(1., to, &ease)?;
        anim.SetDuration(total)?;
        target.StartAnimation(key, &anim)
    };
    let moved = Vector3::new(a.offset[0] * s, a.offset[1] * s, 0.);
    if !still && (a.offset != [0., 0.] || has_translation(v)?) {
        let (from, to) = if out {
            (Vector3::default(), moved)
        } else {
            (moved, Vector3::default())
        };
        vectors(&shift(v)?.cast()?, h!("Shift"), from, to)?;
    }
    let one = Vector3::new(1., 1., 1.);
    if !still && (a.scale != 1. || v.Scale()? != one) {
        let size = v.Size()?;
        v.SetCenterPoint(Vector3::new(size.X / 2., size.Y / 2., 0.))?;
        let small = Vector3::new(a.scale, a.scale, 1.);
        let (from, to) = if out { (one, small) } else { (small, one) };
        vectors(&v.cast()?, h!("Scale"), from, to)?;
    }
    Ok(total)
}
/// Keys per period and whether the compositor interpolates between them.
/// shortcut: 48 linear keys per period; use analytic expressions if a curve shows facets.
fn loop_keys(seconds: f32, fps: u32, mains: bool) -> (u32, bool) {
    if mains {
        (48, true)
    } else {
        ((fps as f32 * seconds).round().max(2.) as u32, false)
    }
}
fn value(kind: Loop, t: f32) -> f32 {
    let a = std::f32::consts::TAU * t;
    match kind {
        Loop::Height => 0.69 + 0.2 * a.sin() + 0.11 * (a * 3.).cos(),
        Loop::Wobble => 0.014 * (a * 4.).sin(),
        Loop::Pulse => 0.725 + 0.275 * a.sin(),
        Loop::Sweep => 0.55 + 0.45 * (0.5 + 0.5 * a.cos()).powi(4),
        // Opacity; the scale grows by RIPPLE over the same cycle.
        Loop::Ripple => 0.85 * (1. - t.rem_euclid(1.)),
        // DIP of translation, not a factor.
        Loop::Bob => 2. * a.sin(),
        Loop::Blink => {
            let t = t.rem_euclid(1.);
            ((0.55 - t) / 0.1)
                .clamp(0., 1.)
                .max(((t - 0.9) / 0.1).clamp(0., 1.))
        }
    }
}
impl Host<'_> {
    /// Lift only the artwork, never the label or its hit region. The Press
    /// spring shares ownership with layout, so fast reversals keep velocity.
    /// Some callers retire the previous icon while changing pages.
    pub fn icon_depth(&mut self, id: usize, active: bool, motion: Motion) -> Result<()> {
        if self.layer(id).is_err() {
            return Ok(());
        }
        let lift = active && motion.live && !motion.instant && !motion.fade;
        self.press(id, lift, 1.08, motion)?;
        let layer = self.layer(id)?;
        if !motion.live || motion.instant || motion.fade {
            layer.StopAnimation(h!("RotationAngle"))?;
            return layer.SetRotationAngle(0.);
        }
        layer.SetRotationAxis(Vector3::new(0.8, -0.6, 0.))?;
        self.ease(
            id,
            "RotationAngle",
            if lift { 0.24 } else { 0. },
            if lift { 100. } else { 200. },
            Curve::Out,
            motion,
        )
    }

    /// A partial download has no known fraction. Only the compositor ticks.
    pub fn download(&self, id: usize, motion: Motion) -> Result<()> {
        let v = self.layer(id)?;
        let size = v.Size()?;
        v.SetCenterPoint(Vector3::new(size.X / 2., size.Y / 2., 0.))?;
        let key = h!("RotationAngle");
        v.StopAnimation(key)?;
        v.SetRotationAngle(0.)?;
        v.StopAnimation(h!("Opacity"))?;
        v.SetOpacity(1.)?;
        if motion.instant {
            return Ok(());
        }
        if !motion.live || motion.fade {
            return self.repeat(id, Loop::Pulse, 0., 15, true);
        }
        let c = v.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0., 0.)?;
        a.InsertKeyFrameWithEasingFunction(
            1.,
            std::f32::consts::TAU,
            &c.CreateLinearEasingFunction()?,
        )?;
        a.SetDuration(TimeSpan {
            Duration: 12_000_000,
        })?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        v.StartAnimation(key, &a)
    }
    pub fn refresh_icon(&self, id: usize, motion: Motion, hover: bool) -> Result<()> {
        if motion.instant {
            return Ok(());
        }
        let layer = self.layer(id)?;
        let c = layer.Compositor()?;
        let fade = c.CreateScalarKeyFrameAnimation()?;
        fade.InsertKeyFrame(0., 1.)?;
        fade.InsertKeyFrame(0.45, 0.28)?;
        fade.InsertKeyFrame(0.75, 1.)?;
        fade.InsertKeyFrame(1., if hover { 1. } else { 0. })?;
        fade.SetDuration(time(310., motion))?;
        layer.StartAnimation(h!("Opacity"), &fade)?;
        if !motion.fade && motion.live {
            layer.SetCenterPoint(Vector3::new(layer.Size()?.X / 2., layer.Size()?.Y / 2., 0.))?;
            let spin = c.CreateScalarKeyFrameAnimation()?;
            spin.InsertKeyFrame(0., 0.)?;
            spin.InsertKeyFrame(1., std::f32::consts::TAU)?;
            spin.SetDuration(time(310., motion))?;
            layer.StartAnimation(h!("RotationAngle"), &spin)?;
        }
        Ok(())
    }
    pub fn bell(&self, id: usize, motion: Motion) -> Result<()> {
        if !motion.live || motion.instant || motion.fade {
            return Ok(());
        }
        let v = self.layer(id)?;
        v.SetCenterPoint(Vector3::new(v.Size()?.X / 2., 0., 0.))?;
        let a = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
        for (i, x) in [0., -0.24, 0.20, -0.12, 0.07, -0.03, 0.]
            .into_iter()
            .enumerate()
        {
            a.InsertKeyFrame(i as f32 / 6., x)?
        }
        a.SetDuration(time(460., motion))?;
        v.StartAnimation(h!("RotationAngle"), &a)
    }
    pub fn conceal(&self) {
        self.clear_lens();
        use windows::Win32::UI::WindowsAndMessaging::*;
        // SAFETY: only the calling host's owned window is hidden.
        unsafe {
            let _ = ShowWindow(self.hwnd(), SW_HIDE);
        }
    }
    /// Ease one scalar layer property ("Opacity", "Offset.Y", "Scale.X", "RotationAngle")
    /// to `to` over exactly `ms` on a named curve, from its presented value. Reduce motion
    /// sets movement at once and fades opacity in 150 ms.
    pub fn ease(
        &self,
        id: usize,
        key: &str,
        to: f32,
        ms: f32,
        curve: Curve,
        motion: Motion,
    ) -> Result<()> {
        if !to.is_finite() || !(0. ..=10_000.).contains(&ms) {
            return Err(E_INVALIDARG.into());
        }
        crate::motion::touch(false);
        let v = self.layer(id)?;
        let key = windows::core::HSTRING::from(key);
        let opacity = key == *h!("Opacity");
        let c = v.Compositor()?;
        if motion.instant || ms == 0. || (motion.fade && !opacity) {
            // A sub-frame keyframe replaces a running one without a stale base value.
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrame(0., to)?;
            a.InsertKeyFrame(1., to)?;
            a.SetDuration(TimeSpan { Duration: 10_000 })?;
            return v.StartAnimation(&key, &a);
        }
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrameWithEasingFunction(1., to, &curve.easing(&c)?)?;
        a.SetDuration(if motion.fade {
            motion.fade_duration()
        } else {
            time(ms, motion)
        })?;
        v.StartAnimation(&key, &a)
    }
    /// Fade-only list stagger: 30 ms per index, at most 8 steps. Use
    /// `transition` for a rise, a start scale or another spacing.
    pub fn stagger(&self, id: usize, index: usize, out: bool, motion: Motion) -> Result<()> {
        let a = Appear {
            ms: 170.,
            delay: index.min(8) as f32 * 30.,
            scale: 1.,
            offset: [0., 0.],
            curve: if out { Curve::Leave } else { Curve::Out },
        };
        self.transition(id, a, out, motion)
    }
    /// Move a layer in from `a` (fade, offset, scale) or out to it. A layer that is
    /// still moving continues from its presented value; nothing restarts from zero.
    pub fn transition(&self, id: usize, a: Appear, out: bool, motion: Motion) -> Result<()> {
        let v = self.layer(id)?;
        if !(0.01..=2.).contains(&a.scale) || !a.offset.iter().all(|x| x.is_finite()) {
            return Err(E_INVALIDARG.into());
        }
        if motion.instant || a.ms <= 0. || !a.ms.is_finite() {
            self.settling.borrow_mut().remove(&(id, false));
            v.StopAnimation(h!("Opacity"))?;
            v.SetOpacity(if out { 0. } else { 1. })?;
            if has_translation(v)? {
                let props = v.Properties()?;
                // `arrive` springs the axes on their own.
                for key in [h!("Shift"), h!("Shift.X"), h!("Shift.Y")] {
                    props.StopAnimation(key)?;
                }
                let s = self.scale();
                let at = if out { a.offset } else { [0., 0.] };
                props.InsertVector3(h!("Shift"), Vector3::new(at[0] * s, at[1] * s, 0.))?;
            }
            v.StopAnimation(h!("Scale"))?;
            let k = if out { a.scale } else { 1. };
            return v.SetScale(Vector3::new(k, k, 1.));
        }
        let now = std::time::Instant::now();
        let moving = self
            .settling
            .borrow()
            .get(&(id, false))
            .is_some_and(|end| *end > now);
        let total = appear(v, a, out, moving, motion, self.scale())?;
        self.settling.borrow_mut().insert(
            (id, false),
            now + std::time::Duration::from_nanos(total.Duration as u64 * 100),
        );
        Ok(())
    }
    /// Spring a layer in from `from` (DIP, relative to where layout put it) to its
    /// place. It moves the layer's "Shift" translation, never its layout `Offset`, so
    /// it works on positioned layers (tiles, rows), not only inner (0, 0) layers.
    /// One still in flight retargets from its presented position.
    pub fn arrive(&self, id: usize, from: [f32; 2], motion: Motion) -> Result<()> {
        if !from.iter().all(|x| x.is_finite()) {
            return Err(E_INVALIDARG.into());
        }
        let layer = self.layer(id)?;
        layer.SetOpacity(1.)?;
        let props = shift(layer)?;
        if motion.instant || motion.fade {
            if motion.fade && !motion.instant {
                self.stagger(id, 0, false, motion)?;
            }
            self.settling.borrow_mut().remove(&(id, true));
            for key in [h!("Shift"), h!("Shift.X"), h!("Shift.Y")] {
                props.StopAnimation(key)?;
            }
            return props.InsertVector3(h!("Shift"), Vector3::default());
        }
        use windows::Foundation::{IReference, PropertyValue};
        let spring = layer.Compositor()?.CreateSpringScalarAnimation()?;
        let (period, damping) = motion.preset.params();
        spring.SetPeriod(TimeSpan {
            Duration: (period / motion.speed / std::f32::consts::TAU * 1e7) as i64,
        })?;
        spring.SetDampingRatio(damping)?;
        let zero: IReference<f32> = PropertyValue::CreateSingle(0.)?.cast()?;
        spring.SetFinalValue(&zero)?;
        // A fresh arrival starts at its edge; one still in flight retargets from
        // its presented shift (no InitialValue) instead of jumping back.
        let now = std::time::Instant::now();
        let moving = self
            .settling
            .borrow()
            .get(&(id, true))
            .is_some_and(|end| *end > now);
        // StartAnimation snapshots the spring, so both axes can share it.
        for (key, v) in [(h!("Shift.X"), from[0]), (h!("Shift.Y"), from[1])] {
            if !moving {
                let start: IReference<f32> =
                    PropertyValue::CreateSingle(v * self.scale())?.cast()?;
                spring.SetInitialValue(&start)?;
            }
            props.StartAnimation(key, &spring)?;
        }
        self.settling.borrow_mut().insert(
            (id, true),
            now + std::time::Duration::from_secs_f32(2. * period / motion.speed),
        );
        Ok(())
    }
    /// Seed a hidden layer once, before its first compositor commit. Use this (or
    /// `Node::entering(Appear::NONE)`) to start a new keyed layer in your own state.
    pub fn seed(&self, id: usize, scale: f32, opacity: f32) -> Result<()> {
        if !(0.01..=2.).contains(&scale) || !(0.0..=1.).contains(&opacity) {
            return Err(E_INVALIDARG.into());
        }
        let layer = self.layer(id)?;
        // The seed wins over a default entrance started by the same update.
        self.settling.borrow_mut().remove(&(id, false));
        layer.StopAnimation(h!("Scale"))?;
        layer.StopAnimation(h!("Opacity"))?;
        layer.SetScale(Vector3::new(scale, scale, 1.))?;
        layer.SetOpacity(opacity)
    }

    /// Scale a bottom-anchored meter independently of its existing Scale.Y loop.
    /// No keyframes, property sets or layout changes per level.
    pub fn meter_height(&self, id: usize, factor: f32) -> Result<()> {
        if !(0.0..=1.0).contains(&factor) {
            return Err(E_INVALIDARG.into());
        }
        let bar = self.layer(id)?;
        let mut m = windows_numerics::Matrix4x4::translation(0., bar.Size()?.Y * (1. - factor), 0.);
        m.M22 = factor;
        bar.SetTransformMatrix(m)
    }
    /// A loop at its spec period (`Loop::period`). See `cycle`.
    pub fn repeat(&self, id: usize, kind: Loop, phase: f32, fps: u32, on: bool) -> Result<()> {
        self.cycle(id, kind, phase, kind.period(), fps, on)
    }
    /// A compositor loop with a period in seconds. On AC the compositor interpolates
    /// between keys at the display rate; on battery it steps at `fps` (15 or 30).
    /// Stopping eases back to rest in 200 ms instead of snapping.
    pub fn cycle(
        &self,
        id: usize,
        kind: Loop,
        phase: f32,
        seconds: f32,
        fps: u32,
        on: bool,
    ) -> Result<()> {
        if !matches!(fps, 15 | 30) || !phase.is_finite() || !(0.1..=10.).contains(&seconds) {
            return Err(E_INVALIDARG.into());
        }
        let layer = self.layer(id)?;
        let c = layer.Compositor()?;
        let height = kind == Loop::Height;
        let wobble = kind == Loop::Wobble;
        let ripple = kind == Loop::Ripple;
        let bob = kind == Loop::Bob;
        let target: windows::UI::Composition::CompositionObject = if bob {
            shift(layer)?.cast()?
        } else {
            layer.cast()?
        };
        let unit = if bob { self.scale() } else { 1. };
        let key = if wobble {
            h!("RotationAngle")
        } else if bob {
            h!("Shift.Y")
        } else if height {
            h!("Scale.Y")
        } else {
            h!("Opacity")
        };
        let period = TimeSpan {
            Duration: (seconds * 10_000_000.) as i64,
        };
        if !on {
            let rest = c.CreateScalarKeyFrameAnimation()?;
            let ease = Curve::Out.easing(&c)?;
            let at_rest = if wobble || bob { 0. } else { 1. };
            rest.InsertKeyFrameWithEasingFunction(1., at_rest, &ease)?;
            rest.SetDuration(TimeSpan {
                Duration: 2_000_000,
            })?;
            target.StartAnimation(key, &rest)?;
            if ripple {
                let grow = c.CreateVector3KeyFrameAnimation()?;
                grow.InsertKeyFrameWithEasingFunction(1., Vector3::new(1., 1., 1.), &ease)?;
                grow.SetDuration(TimeSpan {
                    Duration: 2_000_000,
                })?;
                layer.StartAnimation(h!("Scale"), &grow)?;
            }
            return Ok(());
        }
        let size = layer.Size()?;
        if height {
            layer.SetCenterPoint(Vector3::new(0., size.Y, 0.))?
        } else if wobble || ripple {
            layer.SetCenterPoint(Vector3::new(size.X / 2., size.Y / 2., 0.))?
        }
        let (n, ease) = loop_keys(seconds, fps, crate::liquid::on_mains());
        let ease = if ease {
            c.CreateLinearEasingFunction()?
                .cast::<CompositionEasingFunction>()?
        } else {
            c.CreateStepEasingFunctionWithStepCount(1)?.cast()?
        };
        let a = c.CreateScalarKeyFrameAnimation()?;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            a.InsertKeyFrameWithEasingFunction(t, value(kind, t + phase) * unit, &ease)?;
        }
        a.SetDuration(period)?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        target.StartAnimation(key, &a)?;
        if ripple {
            let grow = c.CreateVector3KeyFrameAnimation()?;
            for i in 0..=n {
                let k = 1. + RIPPLE * (i as f32 / n as f32 + phase).rem_euclid(1.);
                grow.InsertKeyFrameWithEasingFunction(
                    i as f32 / n as f32,
                    Vector3::new(k, k, 1.),
                    &ease,
                )?;
            }
            grow.SetDuration(period)?;
            grow.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            layer.StartAnimation(h!("Scale"), &grow)?;
        }
        Ok(())
    }
    /// One damped shake, followed by a compositor-only breathing loop.
    pub fn attention(
        &self,
        id: usize,
        on: bool,
        shake: bool,
        motion: Motion,
        fps: u32,
    ) -> Result<()> {
        let v = self.layer(id)?;
        v.StopAnimation(h!("RotationAngle"))?;
        v.SetRotationAngle(0.)?;
        let enabled = on && motion.live && !motion.instant && !motion.fade;
        self.repeat(id, Loop::Pulse, 0.25, fps, enabled)?;
        if enabled && shake {
            let size = v.Size()?;
            v.SetCenterPoint(Vector3::new(size.X * 0.5, size.Y * 0.5, 0.))?;
            let a = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
            for (i, value) in [0., -0.042, 0.036, -0.024, 0.013, -0.006, 0.]
                .into_iter()
                .enumerate()
            {
                a.InsertKeyFrame(i as f32 / 6., value)?;
            }
            a.SetDuration(time(350., motion))?;
            v.StartAnimation(h!("RotationAngle"), &a)?;
        }
        Ok(())
    }
    pub fn reveal(&mut self, id: usize, roll: bool, motion: Motion) -> Result<()> {
        self.reveal_inner(id, roll, motion, 0)
    }
    pub fn reveal_after_layout(&mut self, id: usize, motion: Motion) -> Result<()> {
        self.reveal_inner(id, false, motion, label_hold(motion))
    }
    fn reveal_inner(&mut self, id: usize, roll: bool, motion: Motion, hold: i64) -> Result<()> {
        if motion.instant {
            return Ok(());
        }
        let old = self.outgoing.remove(&id);
        let layer = self.layer(id)?;
        let c = layer.Compositor()?;
        let sprite = layer.Children()?.First()?.Current()?;
        let transition =
            |visual: &windows::UI::Composition::Visual, entering: bool| -> Result<()> {
                let fade = c.CreateScalarKeyFrameAnimation()?;
                let (from, to) = if entering { (0., 1.) } else { (1., 0.) };
                fade.InsertKeyFrame(0., from)?;
                fade.InsertKeyFrame(1., to)?;
                let mut duration = motion.fade_duration();
                if entering && hold > 0 {
                    duration.Duration += hold;
                    fade.InsertKeyFrame(hold as f32 / duration.Duration as f32, 0.)?;
                }
                fade.SetDuration(duration)?;
                visual.StartAnimation(h!("Opacity"), &fade)?;
                if roll && !motion.fade {
                    let shift = c.CreateScalarKeyFrameAnimation()?;
                    let dy = layer.Size()?.Y * 0.34;
                    shift.InsertKeyFrame(0., if entering { dy } else { 0. })?;
                    shift.InsertKeyFrame(1., if entering { 0. } else { -dy })?;
                    shift.SetDuration(motion.fade_duration())?;
                    visual.StartAnimation(h!("Offset.Y"), &shift)?;
                }
                Ok(())
            };
        transition(&sprite, true)?;
        if let Some(old) = old {
            layer.Children()?.InsertAtBottom(&old)?;
            transition(&old, false)?;
        }
        Ok(())
    }
    /// Use on a stable inner layer. Its parent owns the hit area and layout.
    pub fn anchored(&self, id: usize, pivot: [f32; 2]) -> Result<Transform> {
        let layer = self.layer(id)?;
        let size = layer.Size()?;
        layer.SetCenterPoint(Vector3::new(size.X * pivot[0], size.Y * pivot[1], 0.))?;
        Transform::new(layer)
    }
}
#[test]
fn smooth_loop() {
    for effect in [Loop::Height, Loop::Pulse, Loop::Sweep] {
        for tick in 0..=60 {
            let f = tick as f32 / 60.;
            let amplitude = value(effect, f);
            assert!((0.35..=1.0001).contains(&amplitude));
            assert!((value(effect, f + 1.) - amplitude).abs() < 0.00001)
        }
    }
}

use std::sync::{Arc, Mutex};
use windows::UI::Composition::{CompositionBatchTypes, CompositionScopedBatch, ContainerVisual};

/// A departing layer stays in its parent until its exit lands (scoped batch, no
/// timer). A label in a resizing parent holds until the spring lands, so the
/// clip hides it; everything else runs its `Appear` exit. A reappearing key
/// revives the layer and continues from its presented value.
pub(crate) struct Exit {
    batch: CompositionScopedBatch,
    token: i64,
    layer: Arc<Mutex<Option<ContainerVisual>>>,
}
fn detach(layer: &ContainerVisual) {
    if let Ok(parent) = layer.Parent().and_then(|p| p.Children()) {
        let _ = parent.Remove(layer);
    }
}
impl Exit {
    pub(crate) fn finished(&self) -> bool {
        self.layer.lock().is_ok_and(|v| v.is_none())
    }
    /// Take the layer back before its exit lands. None once it has been removed.
    pub(crate) fn revive(&self) -> Option<ContainerVisual> {
        let _ = self.batch.RemoveCompleted(self.token);
        self.layer.lock().ok().and_then(|mut v| v.take())
    }
    pub(crate) fn new(
        v: &ContainerVisual,
        a: Option<Appear>,
        motion: Motion,
        s: f32,
    ) -> Result<Self> {
        let c = v.Compositor()?;
        let layer = Arc::new(Mutex::new(Some(v.clone())));
        let item = layer.clone();
        let batch = c.CreateScopedBatch(CompositionBatchTypes::Animation)?;
        let start = if let Some(a) = a {
            appear(v, a, true, true, motion, s).map(|_| ())
        } else {
            let fade = c.CreateScalarKeyFrameAnimation()?;
            if !motion.fade {
                fade.InsertKeyFrame(0.74, 1.)?
            }
            fade.InsertKeyFrame(1., 0.)?;
            fade.SetDuration(if motion.fade {
                motion.fade_duration()
            } else {
                TimeSpan {
                    Duration: (motion.preset.params().0 * 10_000_000. / motion.speed) as i64,
                }
            })?;
            v.StartAnimation(h!("Opacity"), &fade)
        };
        let token = batch.Completed(&windows::Foundation::TypedEventHandler::new(move |_, _| {
            if let Some(v) = item.lock().ok().and_then(|mut v| v.take()) {
                detach(&v);
            }
            Ok(())
        }));
        batch.End()?;
        start?;
        Ok(Self {
            batch,
            token: token?,
            layer,
        })
    }
}
impl Drop for Exit {
    fn drop(&mut self) {
        let _ = self.batch.RemoveCompleted(self.token);
        if let Some(v) = self.layer.lock().ok().and_then(|mut v| v.take()) {
            detach(&v);
        }
    }
}

/// A temporary accent owns its overlay. Replacing it or dropping the
/// controller releases the visual even if its animation was interrupted.
pub struct Accent {
    parent: windows::UI::Composition::VisualCollection,
    visual: windows::UI::Composition::ContainerVisual,
}
impl Drop for Accent {
    fn drop(&mut self) {
        let _ = self.parent.Remove(&self.visual);
    }
}
pub(crate) fn time(ms: f32, motion: Motion) -> TimeSpan {
    TimeSpan {
        Duration: (10_000. * ms / motion.speed.clamp(0.5, 2.)) as i64,
    }
}
fn wave(t: f32) -> (f32, f32) {
    let phase = t.rem_euclid(1.);
    (0.45 + phase * 0.93, (1. - phase).powi(2))
}

impl Host<'_> {
    /// Animate the painted child, leaving the parent for layout FLIP and
    /// the separate hit target for direct manipulation. The implicit first
    /// key starts from the presentation value on an interruption.
    pub fn swell(&self, id: usize, peak: [f32; 2], motion: Motion) -> Result<()> {
        if !peak.into_iter().all(|v| (0.5..=1.5).contains(&v)) {
            return Err(E_INVALIDARG.into());
        }
        let layer = self.layer(id)?;
        let visual = layer.Children()?.First()?.Current()?;
        let c = layer.Compositor()?;
        if motion.instant || motion.fade {
            visual.StopAnimation(h!("Scale"))?;
            visual.SetScale(Vector3::new(1., 1., 1.))?;
            if motion.instant {
                return visual.SetOpacity(1.);
            }
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrame(0.3, 0.72)?;
            a.InsertKeyFrame(1., 1.)?;
            a.SetDuration(motion.fade_duration())?;
            return visual.StartAnimation(h!("Opacity"), &a);
        }
        let size = layer.Size()?;
        visual.SetCenterPoint(Vector3::new(size.X * 0.5, size.Y * 0.5, 0.))?;
        let a = c.CreateVector3KeyFrameAnimation()?;
        let easing = c.CreateCubicBezierEasingFunction(
            windows_numerics::Vector2::new(0.18, 0.72),
            windows_numerics::Vector2::new(0.26, 1.),
        )?;
        a.InsertKeyFrameWithEasingFunction(0.32, Vector3::new(peak[0], peak[1], 1.), &easing)?;
        if matches!(motion.preset, crate::Preset::Bouncy) {
            a.InsertKeyFrameWithEasingFunction(
                0.62,
                Vector3::new(1. + (1. - peak[0]) * 0.25, 1. + (1. - peak[1]) * 0.25, 1.),
                &easing,
            )?;
        }
        a.InsertKeyFrameWithEasingFunction(1., Vector3::new(1., 1., 1.), &easing)?;
        a.SetDuration(time(
            if matches!(motion.preset, crate::Preset::Snappy) {
                160.
            } else {
                240.
            },
            motion,
        ))?;
        visual.StartAnimation(h!("Scale"), &a)
    }
    /// Draw an entering mark left to right. Only clips its sprite, never
    /// the control's hit area or layout geometry.
    pub fn draw_mark(&self, id: usize, motion: Motion) -> Result<()> {
        if motion.instant || motion.fade {
            return self.swell(id, [1., 1.], motion);
        }
        let layer = self.layer(id)?;
        let visual = layer.Children()?.First()?.Current()?;
        let c = layer.Compositor()?;
        let clip = c.CreateInsetClip()?;
        let animation = c.CreateScalarKeyFrameAnimation()?;
        animation.InsertKeyFrame(0., layer.Size()?.X)?;
        animation.InsertKeyFrame(1., 0.)?;
        animation.SetDuration(time(175., motion))?;
        clip.StartAnimation(h!("RightInset"), &animation)?;
        visual.SetClip(&clip)
    }
    /// Ease the painted child sideways, independent of the parent's position.
    pub fn slide_content(&self, id: usize, distance: f32, motion: Motion) -> Result<()> {
        if !distance.is_finite() {
            return Err(E_INVALIDARG.into());
        }
        if motion.instant || motion.fade {
            return self.swell(id, [1., 1.], motion);
        }
        let layer = self.layer(id)?;
        let visual = layer.Children()?.First()?.Current()?;
        let c = layer.Compositor()?;
        let shift = c.CreateScalarKeyFrameAnimation()?;
        shift.InsertKeyFrame(0.22, distance * self.scale())?;
        shift.InsertKeyFrame(1., 0.)?;
        shift.SetDuration(time(210., motion))?;
        visual.StartAnimation(h!("Offset.X"), &shift)
    }
    /// Three staggered wave fronts at a normalized position along a track.
    /// Leave the track geometry alone while it follows pointer input 1:1.
    pub fn waves(&self, id: usize, position: f32, motion: Motion) -> Result<Option<Accent>> {
        use windows_numerics::Vector2;
        if !(0.0..=1.).contains(&position) {
            return Err(E_INVALIDARG.into());
        }
        if motion.instant || motion.fade {
            self.swell(id, [1., 1.], motion)?;
            return Ok(None);
        }
        let layer = self.layer(id)?;
        let size = layer.Size()?;
        let c = layer.Compositor()?;
        let radius = size.Y * 0.48;
        let center = Vector2::new(
            (size.X * position).clamp(
                radius.min(size.X * 0.5),
                (size.X - radius).max(size.X * 0.5),
            ),
            size.Y * 0.5,
        );
        let visual = c.CreateContainerVisual()?;
        visual.SetSize(size)?;
        let brush = c.CreateColorBrushWithColor(windows::UI::Color {
            A: 210,
            R: 255,
            G: 255,
            B: 255,
        })?;
        for i in 0..3 {
            let circle = c.CreateEllipseGeometry()?;
            circle.SetCenter(center)?;
            let r = radius * (0.4 + 0.29 * i as f32);
            circle.SetRadius(Vector2::new(r, r))?;
            let shape = c.CreateSpriteShapeWithGeometry(&circle)?;
            shape.SetStrokeBrush(&brush)?;
            shape.SetStrokeThickness(self.scale().max(1.))?;
            let ring = c.CreateShapeVisual()?;
            ring.SetSize(size)?;
            ring.Shapes()?.Append(&shape)?;
            let a = c.CreateScalarKeyFrameAnimation()?;
            let t = i as f32 * 0.15;
            a.InsertKeyFrame(t, 0.)?;
            a.InsertKeyFrame(t + 0.17, 1.)?;
            a.InsertKeyFrame(t + 0.70, 0.)?;
            a.SetDuration(time(265., motion))?;
            ring.SetOpacity(0.)?;
            ring.StartAnimation(h!("Opacity"), &a)?;
            visual.Children()?.InsertAtTop(&ring)?;
        }
        let parent = layer.Children()?;
        parent.InsertAtTop(&visual)?;
        Ok(Some(Accent { parent, visual }))
    }
    /// A clipped sweep or paired ripples while work is pending. Interpolated on AC;
    /// on battery `fps` is sampled once at state change, never from a UI thread timer.
    pub fn searching(&self, id: usize, phase: Option<f32>, fps: u32, motion: Motion) -> Result<()> {
        use windows::UI::Composition::{AnimationIterationBehavior, CompositionClip};
        if !matches!(fps, 15 | 30) || phase.is_some_and(|v| !v.is_finite()) {
            return Err(E_INVALIDARG.into());
        }
        let layer = self.layer(id)?;
        let c = layer.Compositor()?;
        let size = layer.Size()?;
        if !motion.live {
            layer.StopAnimation(h!("Scale"))?;
            layer.StopAnimation(h!("Opacity"))?;
            layer.SetScale(Vector3::new(1., 1., 1.))?;
            layer.SetClip(None::<&CompositionClip>)?;
            return layer.SetOpacity(if phase.is_some() { 0.55 } else { 0.65 });
        }
        let duration = time(1100., motion);
        let (steps, smooth) = loop_keys(
            duration.Duration as f32 / 10_000_000.,
            fps,
            crate::liquid::on_mains(),
        );
        let step: CompositionEasingFunction = if smooth {
            c.CreateLinearEasingFunction()?.cast()?
        } else {
            c.CreateStepEasingFunctionWithStepCount(1)?.cast()?
        };
        let opacity = c.CreateScalarKeyFrameAnimation()?;
        let zoom = c.CreateVector3KeyFrameAnimation()?;
        let left = c.CreateScalarKeyFrameAnimation()?;
        let right = c.CreateScalarKeyFrameAnimation()?;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            if let Some(phase) = phase {
                let (v, a) = wave(t + phase);
                zoom.InsertKeyFrameWithEasingFunction(t, Vector3::new(v, v, 1.), &step)?;
                opacity.InsertKeyFrameWithEasingFunction(t, a, &step)?;
            } else {
                left.InsertKeyFrameWithEasingFunction(
                    t,
                    size.X * (1.32 * t - 0.32).max(0.),
                    &step,
                )?;
                right.InsertKeyFrameWithEasingFunction(
                    t,
                    size.X * (1. - 1.32 * t).max(0.),
                    &step,
                )?;
            }
        }
        if phase.is_some() {
            layer.SetCenterPoint(Vector3::new(size.X * 0.5, size.Y * 0.5, 0.))?;
            zoom.SetDuration(duration)?;
            zoom.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            opacity.SetDuration(duration)?;
            opacity.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            layer.StartAnimation(h!("Scale"), &zoom)?;
            layer.StartAnimation(h!("Opacity"), &opacity)?;
        } else {
            layer.SetOpacity(1.)?;
            let clip = c.CreateInsetClip()?;
            for (key, a) in [(h!("LeftInset"), left), (h!("RightInset"), right)] {
                a.SetDuration(duration)?;
                a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
                clip.StartAnimation(key, &a)?;
            }
            layer.SetClip(&clip)?;
        }
        Ok(())
    }
}
#[test]
fn search_phases() {
    for i in 0..120 {
        let phase = i as f32 / 120.;
        let (v, a) = wave(phase);
        assert!((0.45..=1.38).contains(&v) && (0.0..=1.).contains(&a));
        assert!((wave(phase + 1.).0 - v).abs() < 0.0001);
        assert_ne!(wave(phase), wave(phase + 0.5));
    }
}

fn label_hold(m: Motion) -> i64 {
    if m.fade || m.instant {
        0
    } else {
        (m.preset.params().0 * 0.8 / m.speed * 10_000_000.) as i64
    }
}
#[test]
fn label_wait_tracks_layout_only() {
    let mut m = Motion {
        preset: crate::Preset::Default,
        fade: false,
        instant: false,
        live: true,
        speed: 1.,
    };
    assert_eq!(label_hold(m), 2_800_000);
    m.speed = 2.;
    assert_eq!(label_hold(m), 1_400_000);
    m.fade = true;
    assert_eq!(label_hold(m), 0);
    m.fade = false;
    m.instant = true;
    assert_eq!(label_hold(m), 0);
}

impl Host<'_> {
    /// Independent retained widget motion. Offsets are relative to the layout
    /// origin in DIP, so resize/DPI changes do not accumulate translations.
    fn widget_origin(&self, id: usize) -> Result<Vector3> {
        // Weather sprites are direct children of the tile. Their retained
        // layout survives cycles, interruption, DPI and size changes.
        let Some(n) = self.tree.children.iter().find(|n| n.key == Some(id)) else {
            return self.layer(id)?.Offset();
        };
        let s = self.scale();
        let pos = Vector3::new((n.x as f32 * s).round(), (n.y as f32 * s).round(), 0.);
        let v = self.layer(id)?;
        v.StopAnimation(h!("Offset"))?;
        v.SetOffset(pos)?;
        Ok(pos)
    }
    pub fn widget_travel(
        &self,
        id: usize,
        from: [f32; 2],
        to: [f32; 2],
        seconds: f32,
        cycle: bool,
    ) -> Result<()> {
        let v = self.layer(id)?;
        let c = v.Compositor()?;
        let origin = self.widget_origin(id)?;
        let pos = |[x, y]: [f32; 2]| {
            Vector3::new(
                origin.X + x * self.scale(),
                origin.Y + y * self.scale(),
                origin.Z,
            )
        };
        let key = h!("Offset");
        if seconds <= 0. {
            return Ok(());
        }
        let a = c.CreateVector3KeyFrameAnimation()?;
        a.InsertKeyFrame(0., pos(from))?;
        a.InsertKeyFrameWithEasingFunction(1., pos(to), &c.CreateLinearEasingFunction()?)?;
        a.SetDuration(TimeSpan {
            Duration: (seconds * 10_000_000.) as i64,
        })?;
        if cycle {
            a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        }
        v.StartAnimation(key, &a)
    }
    pub fn widget_bob(&self, id: usize, enabled: bool) -> Result<()> {
        let v = self.layer(id)?;
        let key = h!("Offset");
        let base = self.widget_origin(id)?;
        if !enabled {
            return Ok(());
        }
        let a = v.Compositor()?.CreateVector3KeyFrameAnimation()?;
        a.InsertKeyFrame(0., base)?;
        a.InsertKeyFrame(
            0.5,
            Vector3::new(
                base.X - 3. * self.scale(),
                base.Y + 2. * self.scale(),
                base.Z,
            ),
        )?;
        a.InsertKeyFrame(1., base)?;
        a.SetDuration(TimeSpan {
            Duration: 58_000_000,
        })?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        v.StartAnimation(key, &a)
    }
    pub fn widget_turn(&self, id: usize, angle: f32, seconds: f32) -> Result<()> {
        let v = self.layer(id)?;
        let c = v.Compositor()?;
        let size = v.Size()?;
        v.SetCenterPoint(Vector3::new(size.X / 2., size.Y / 2., 0.))?;
        let key = h!("RotationAngle");
        v.StopAnimation(key)?;
        v.SetRotationAngle(angle)?;
        if seconds <= 0. {
            return Ok(());
        }
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0., angle)?;
        a.InsertKeyFrameWithEasingFunction(
            1.,
            angle + std::f32::consts::TAU,
            &c.CreateLinearEasingFunction()?,
        )?;
        a.SetDuration(TimeSpan {
            Duration: (seconds * 10_000_000.) as i64,
        })?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        v.StartAnimation(key, &a)
    }
    pub fn widget_fade(&self, id: usize, alpha: f32, ms: i64) -> Result<()> {
        let v = self.layer(id)?;
        let key = h!("Opacity");
        if ms == 0 {
            v.StopAnimation(key)?;
            return v.SetOpacity(alpha);
        }
        // Start at the current presentation value on reversals.
        let a = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(1., alpha)?;
        a.SetDuration(TimeSpan {
            Duration: ms * 10_000,
        })?;
        v.StartAnimation(key, &a)
    }
}

#[test]
fn loops_interpolate_on_ac_and_step_on_battery() {
    // AC: the compositor interpolates between keys at the display rate.
    assert_eq!(loop_keys(1.6, 15, true), (48, true));
    assert_eq!(loop_keys(0.45, 30, true), (48, true));
    // Battery: stepped at the caller's rate over the caller's period.
    assert_eq!(loop_keys(1.6, 15, false), (24, false));
    assert_eq!(loop_keys(0.45, 30, false), (14, false));
    assert_eq!(
        [Loop::Pulse, Loop::Ripple, Loop::Height].map(Loop::period),
        [1.6, 1.2, 1.]
    );
    // Charging pulse breathes 1 to 0.45.
    let pulse: Vec<f32> = (0..400)
        .map(|i| value(Loop::Pulse, i as f32 / 400.))
        .collect();
    let (lo, hi) = pulse
        .iter()
        .fold((1f32, 0f32), |(l, h), v| (l.min(*v), h.max(*v)));
    assert!((lo - 0.45).abs() < 1e-3 && (hi - 1.).abs() < 1e-3);
    // Download-arrow bob: ±2 DIP around rest, 1.2 s, seamless.
    let bob: Vec<f32> = (0..=400)
        .map(|i| value(Loop::Bob, i as f32 / 400.))
        .collect();
    let peak = bob.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!((peak - 2.).abs() < 1e-3 && bob[0].abs() < 1e-6 && bob[400].abs() < 1e-4);
    assert_eq!(Loop::Bob.period(), 1.2);
}

/// A synchronous reflow while a rounded card is still shrinking must paint
/// its whole destination, including the part beyond the old animated clip.
#[test]
fn interrupted_layout() -> Result<()> {
    use crate::{Input, Kind, Node, Paint, Preset, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    let page = |top, height| -> Result<Node> {
        let card = Node::leaf(
            300,
            height,
            Paint::Rect {
                argb: u32::MAX,
                radius: 16.,
                border: None,
            },
        )?
        .keyed(2);
        Node::leaf(320, 760, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(10, top, card)])
    };
    let mut host = ui.host(Kind::Popup, &page(0, 760)?, 200, false)?;
    let mut observer = Observer::proof(&host)?;
    let mut sample = |ms| -> Result<Option<(usize, usize)>> {
        let mut last = None;
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            std::thread::sleep(Duration::from_millis(5));
            observer.inspect_fixture(None, |w, _, px| {
                let mut rows = px
                    .chunks_exact(w as usize * 4)
                    .enumerate()
                    .filter(|(_, r)| r[w as usize * 2 + 3] > 200)
                    .map(|(y, _)| y);
                last = rows.next().map(|a| (a, rows.next_back().unwrap_or(a)));
            })?;
        }
        Ok(last)
    };
    let initial = sample(220)?;
    assert!(
        initial.is_some_and(|(a, b)| a <= 1 && b >= 1518),
        "initial bounds {initial:?}"
    );
    for reposition in [false, true] {
        host.animate_tree(
            page(220, 320)?,
            Motion {
                preset: Preset::Gentle,
                fade: false,
                live: true,
                instant: false,
                speed: 1.,
            },
        )?;
        let mid = sample(95)?;
        if reposition {
            host.set_tree_at(page(10, 740)?, [1120, 140])?;
        } else {
            host.set_tree(page(10, 740)?)?;
        }
        let end = sample(550)?;
        assert!(
            end.is_some_and(|(a, b)| a.abs_diff(20) <= 1 && b.abs_diff(1499) <= 1),
            "reposition={reposition} bounds {mid:?} -> {end:?}"
        );
    }
    Ok(())
}
/// Hidden compositor proof: entrance, exit-before-remove, retarget and stagger timing.
#[test]
fn appear_exit_and_retarget_frames() -> Result<()> {
    use crate::{Input, Kind, Node, Paint, Preset, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    let white = |key| -> Result<Node> {
        Ok(Node::leaf(
            40,
            40,
            Paint::Rect {
                argb: u32::MAX,
                radius: 0.,
                border: None,
            },
        )?
        .keyed(key))
    };
    let tree = |extra: Option<Node>| -> Result<Node> {
        let mut kids = vec![(10, 10, white(2)?)];
        kids.extend(extra.map(|n| (100, 10, n)));
        Node::leaf(200, 60, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(kids)
    };
    let m = Motion {
        preset: Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut host = ui.host(Kind::Bar, &tree(None)?, 100, false)?;
    let mut observer = Observer::proof(&host)?;
    let path = std::env::temp_dir().join("glass-ui-appear-proof.png");
    // (rect 2 alpha at x 30, first x >= 60 with alpha, its alpha)
    let mut watch = |host: &crate::Host, ms: u64| -> Result<Vec<(u8, i32, u8)>> {
        let mut out = vec![];
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(3))?;
            observer.inspect_bar(&path, |w, _, px| {
                let row = &px[(30 * w * 4) as usize..(31 * w * 4) as usize];
                let a = |x: usize| row[x * 4 + 3];
                let first = (60..w as usize).find(|&x| a(x) > 8);
                out.push((
                    a(30),
                    first.map_or(-1, |x| x as i32),
                    first.map_or(0, |x| a((x + 2).min(w as usize - 1))),
                ))
            })?;
        }
        Ok(out)
    };
    watch(&host, 150)?;
    // Entrance: rect 3 slides in from +30 px and fades in, then rests at x 100.
    let enter = Appear {
        ms: 500.,
        offset: [30., 0.],
        scale: 1.,
        ..Appear::ENTER
    };
    host.animate_tree(tree(Some(white(3)?.entering(enter)))?, m)?;
    let seen = watch(&host, 800)?;
    assert!(
        seen.iter()
            .any(|&(_, x, a)| x > 104 && (16..240).contains(&a)),
        "no sliding, fading entrance: {seen:?}"
    );
    assert_eq!(seen.last().map(|s| (s.1, s.2 > 250)), Some((100, true)));
    // Arrive is relative: the positioned rect springs in from +30 px back to x 100
    // (it used to spring its layout offset to 0).
    host.arrive(3, [30., 0.], m)?;
    let seen = watch(&host, 900)?;
    assert!(seen.iter().any(|s| s.1 > 110), "no arrival: {seen:?}");
    assert_eq!(seen.last().map(|s| s.1), Some(100), "{seen:?}");
    // Notification Center retains its host between opens. The window can
    // report full bounds even when the compositor shows only the edge.
    for _ in 0..2 {
        host.panel_visible(false, 192.)?;
        watch(&host, 100)?;
        host.arrive(1, [192., 0.], m)?;
        host.panel_visible(true, 192.)?;
        let shown = watch(&host, 850)?;
        assert_eq!(
            shown.last().map(|s| (s.0, s.1)),
            Some((255, 100)),
            "panel did not return: {shown:?}"
        );
    }
    // Exit before remove: the removed rect stays visible while it fades.
    host.animate_tree(tree(None)?, m)?;
    let seen = watch(&host, 500)?;
    assert!(
        seen.iter()
            .any(|&(_, x, a)| x == 100 && (16..240).contains(&a)),
        "{seen:?}"
    );
    assert_eq!(seen.last().map(|s| s.1), Some(-1));
    assert!(host.departing.values().all(|e| e.finished()));
    // Retarget: out, then in mid-flight, continues from the presented opacity.
    let slow = Appear {
        ms: 600.,
        scale: 1.,
        curve: Curve::Linear,
        ..Appear::EXIT
    };
    host.transition(2, slow, true, m)?;
    let before = watch(&host, 200)?;
    host.transition(2, slow, false, m)?;
    let after = watch(&host, 700)?;
    let low = before.last().map_or(255, |s| s.0);
    assert!((60..250).contains(&low), "{before:?}");
    assert!(
        after.iter().all(|s| s.0.saturating_add(40) >= low),
        "restarted from 0: {low} {after:?}"
    );
    assert!(after.last().is_some_and(|s| s.0 > 250));
    // Stagger timing: 30 ms per index, capped at 8 steps.
    for (index, ms) in [(0, 170), (3, 260), (20, 410)] {
        let now = Instant::now();
        host.stagger(2, index, false, m)?;
        let end = host.settling.borrow()[&(2, false)];
        let took = end.duration_since(now).as_millis() as i64;
        assert!((took - ms).abs() <= 2, "{index}: {took}");
        watch(&host, 450)?;
    }
    Ok(())
}

/// Hidden compositor proof: on AC a loop changes every captured frame, not at 15 fps.
#[test]
fn loop_frames_follow_display_rate() -> Result<()> {
    use crate::{Input, Kind, Node, Paint, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    let dot = Node::leaf(
        40,
        40,
        Paint::Rect {
            argb: u32::MAX,
            radius: 0.,
            border: None,
        },
    )?
    .keyed(2);
    let tree = Node::leaf(200, 60, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![(10, 10, dot)])?;
    let host = ui.host(Kind::Bar, &tree, 100, false)?;
    let mut observer = Observer::proof(&host)?;
    host.cycle(2, Loop::Pulse, 0., 1.6, 15, true)?;
    let mut saved = Vec::new();
    let mut dims = (0, 0);
    let (mut frames, mut values) = (0, std::collections::BTreeSet::new());
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(800) {
        Input::pump(&mut [])?;
        Input::wait(&host, Duration::from_millis(2))?;
        observer.inspect_press(|w, h, px| {
            dims = (w, h);
            saved.clear();
            saved.extend_from_slice(px);
            frames += 1;
            values.insert(px[((30 * w + 30) * 4 + 3) as usize]);
        })?;
    }
    if !saved.is_empty() {
        crate::diagnostics::png(
            &std::env::temp_dir().join("glass-ui-loop-proof.png"),
            dims.0,
            dims.1,
            saved,
        )?;
    }
    eprintln!(
        "loop proof: {frames} frames, {} distinct alphas",
        values.len()
    );
    if crate::liquid::on_mains() {
        // Stepped at 15 fps this would be at most 13 values in 800 ms.
        assert!(values.len() > 20, "{frames} frames, {values:?}");
    }
    Ok(())
}

/// How long `Done` waits for a batch that never completes (closed compositor).
const FALLBACK: std::time::Duration = std::time::Duration::from_secs(2);
/// The end of every animation started inside one `Host::batched` call. The
/// compositor's scoped batch decides it (no timer) and wakes the thread's pump.
pub struct Done {
    batch: CompositionScopedBatch,
    token: i64,
    done: Arc<std::sync::atomic::AtomicBool>,
    until: std::time::Instant,
}
impl Done {
    /// True once every animation in the batch has landed. If the compositor never
    /// reports it (device or compositor lost), true after a 2 s fallback.
    pub fn finished(&self) -> bool {
        self.done.load(std::sync::atomic::Ordering::Acquire)
            || std::time::Instant::now() >= self.until
    }
    /// Longest wait before `finished` turns true on its own: use it as the
    /// `Input::wait` timeout so the fallback is never missed.
    pub fn left(&self) -> std::time::Duration {
        if self.finished() {
            std::time::Duration::ZERO
        } else {
            self.until
                .saturating_duration_since(std::time::Instant::now())
        }
    }
}
impl Drop for Done {
    fn drop(&mut self) {
        let _ = self.batch.RemoveCompleted(self.token);
    }
}
/// A stroked progress ring drawn on an empty layer, starting at 12 o'clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    /// Filled share, 0..=1.
    pub progress: f32,
    pub argb: u32,
    /// Stroke width in DIP.
    pub width: f32,
    /// Glide to `progress` over this many ms (0 snaps). `Curve::Linear` is time
    /// driven (countdowns: not scaled by the animation speed); other curves are.
    pub ms: f32,
    pub curve: Curve,
}
/// Duration of a glide: linear glides follow the clock, eased ones the speed setting.
pub(crate) fn glide_time(ms: f32, curve: Curve, motion: Motion) -> TimeSpan {
    if curve == Curve::Linear {
        TimeSpan {
            Duration: (ms * 10_000.) as i64,
        }
    } else {
        time(ms, motion)
    }
}
/// Run a scalar glide on `key` from its presented value, or set it at once.
pub(crate) fn glide(
    target: &windows::UI::Composition::CompositionObject,
    key: &windows::core::HSTRING,
    to: f32,
    ms: f32,
    curve: Curve,
    motion: Motion,
) -> Result<()> {
    let c = target.Compositor()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    if motion.instant || ms < 1. {
        // A sub-frame constant replaces a running glide without a stale base value.
        a.InsertKeyFrame(0., to)?;
        a.InsertKeyFrame(1., to)?;
        a.SetDuration(TimeSpan { Duration: 10_000 })?;
    } else {
        a.InsertKeyFrameWithEasingFunction(1., to, &curve.easing(&c)?)?;
        a.SetDuration(glide_time(ms, curve, motion))?;
    }
    target.StartAnimation(key, &a)
}
impl Host<'_> {
    /// Run `f` inside one compositor scoped batch and get its end: hide, park or
    /// drop a window when `Done::finished` turns true (the pump is woken then),
    /// never on a timer. Covers `transition`, `ease`, `animate_tree`, springs.
    pub fn batched(&mut self, f: impl FnOnce(&mut Self) -> Result<()>) -> Result<Done> {
        let batch = self
            .ui
            .c
            .CreateScopedBatch(CompositionBatchTypes::Animation)?;
        let run = f(self);
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = done.clone();
        // SAFETY: only the numeric ID of this STA is kept, to wake its pump.
        let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        let token = batch.Completed(&windows::Foundation::TypedEventHandler::new(move |_, _| {
            use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
            flag.store(true, std::sync::atomic::Ordering::Release);
            // SAFETY: WM_NULL has no side effects or pointer payload.
            unsafe {
                let _ = PostThreadMessageW(tid, WM_NULL, WPARAM(0), LPARAM(0));
            }
            Ok(())
        }));
        // Always end the batch, or it would capture every later animation.
        batch.End()?;
        run?;
        Ok(Done {
            batch,
            token: token?,
            done,
            until: std::time::Instant::now() + FALLBACK,
        })
    }
    /// A stroked progress ring on the empty layer `id`. Each call glides the arc
    /// from its presented length (TrimEnd); a new colour crossfades in 200 ms.
    pub fn ring(&self, id: usize, r: Ring, motion: Motion) -> Result<()> {
        use windows::UI::Composition::CompositionStrokeCap;
        use windows_numerics::Vector2;
        if !(0.0..=1.).contains(&r.progress)
            || !(0.5..=64.).contains(&r.width)
            || !(0. ..=600_000.).contains(&r.ms)
        {
            return Err(E_INVALIDARG.into());
        }
        let layer = self.layer(id)?;
        let c = layer.Compositor()?;
        let size = layer.Size()?;
        let stroke = r.width * self.scale();
        let mut rings = self.rings.borrow_mut();
        let fresh = !rings.contains_key(&id);
        if fresh {
            let geo = c.CreateEllipseGeometry()?;
            geo.SetTrimEnd(r.progress)?;
            let shape = c.CreateSpriteShapeWithGeometry(&geo)?;
            let brush = c.CreateColorBrushWithColor(crate::native::rgba(r.argb))?;
            shape.SetStrokeBrush(&brush)?;
            shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
            shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
            let visual = c.CreateShapeVisual()?;
            visual.Shapes()?.Append(&shape)?;
            rings.insert(id, (visual, shape, geo, brush, r.argb, r.progress));
        }
        let (visual, shape, geo, brush, argb, progress) = rings.get_mut(&id).ok_or(E_INVALIDARG)?;
        // A remount empties the layer: put the ring back under the child layers.
        if visual.Parent().ok().as_ref() != Some(layer) {
            layer.Children()?.InsertAtBottom(&*visual)?;
        }
        visual.SetSize(size)?;
        let centre = Vector2::new(size.X / 2., size.Y / 2.);
        let radius = ((size.X.min(size.Y) - stroke) / 2.).max(0.5);
        geo.SetCenter(centre)?;
        geo.SetRadius(Vector2::new(radius, radius))?;
        shape.SetStrokeThickness(stroke)?;
        // The ellipse path runs anticlockwise from 3 o'clock: reflect it about the
        // diagonal through the centre, so it runs clockwise from 12.
        let k = centre.X + centre.Y;
        shape.SetTransformMatrix(windows_numerics::Matrix3x2 {
            M11: 0.,
            M12: -1.,
            M21: -1.,
            M22: 0.,
            M31: k,
            M32: k,
        })?;
        if !fresh && (*progress != r.progress || motion.instant && geo.TrimEnd()? != r.progress) {
            glide(
                &geo.cast()?,
                h!("TrimEnd"),
                r.progress,
                r.ms,
                r.curve,
                motion,
            )?;
            *progress = r.progress;
        }
        if *argb != r.argb {
            *argb = r.argb;
            let to = crate::native::rgba(r.argb);
            if motion.instant {
                brush.StopAnimation(h!("Color"))?;
                brush.SetColor(to)?;
            } else {
                let a = c.CreateColorKeyFrameAnimation()?;
                a.InsertKeyFrameWithEasingFunction(1., to, &Curve::Standard.easing(&c)?)?;
                a.SetDuration(if motion.fade {
                    motion.fade_duration()
                } else {
                    time(200., motion)
                })?;
                brush.StartAnimation(h!("Color"), &a)?;
            }
        }
        Ok(())
    }
    /// Reveal the left `fraction` of layer `id` through an inset clip that glides
    /// on the compositor (karaoke highlight: a bright copy over the dim line,
    /// `Curve::Linear` to the next word's time). `ms` 0 sets it at once. The clip
    /// replaces any other clip on that layer: use a plain Text/Image leaf.
    pub fn clip_to(
        &self,
        id: usize,
        fraction: f32,
        ms: f32,
        curve: Curve,
        motion: Motion,
    ) -> Result<()> {
        if !(0.0..=1.).contains(&fraction) || !(0. ..=600_000.).contains(&ms) {
            return Err(E_INVALIDARG.into());
        }
        let layer = self.layer(id)?;
        let mut clips = self.clips.borrow_mut();
        let current = layer.Clip().ok();
        let clip = match clips.get(&id) {
            Some(clip) if current.as_ref() == Some(&clip.cast()?) => clip.clone(),
            _ => {
                let clip = layer.Compositor()?.CreateInsetClip()?;
                clip.SetRightInset(layer.Size()?.X)?;
                layer.SetClip(&clip)?;
                clips.insert(id, clip.clone());
                clip
            }
        };
        let to = layer.Size()?.X * (1. - fraction);
        glide(&clip.cast()?, h!("RightInset"), to, ms, curve, motion)
    }
}

/// Hidden compositor proof: completion without a timer, glides (fill, seek, clip,
/// ring, tint), blink, pop and hop, sampled frame by frame.
#[test]
fn completion_and_glide_frames() -> Result<()> {
    use crate::{Input, Kind, Node, Paint, Preset, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    let rect = |w: u32, h: u32| {
        Node::leaf(
            w,
            h,
            Paint::Rect {
                argb: u32::MAX,
                radius: 0.,
                border: None,
            },
        )
    };
    let tree = |fill: f32| -> Result<Node> {
        Node::leaf(200, 60, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![
                (10, 5, rect(100, 10)?.keyed(2).filled(fill)?),
                (10, 25, rect(100, 10)?.keyed(3)),
                (150, 15, Node::leaf(30, 30, Paint::Empty)?.keyed(4)),
            ])
    };
    let m = Motion {
        preset: Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut host = ui.host(Kind::Bar, &tree(0.)?, 100, false)?;
    let mut observer = Observer::proof(&host)?;
    let path = std::env::temp_dir().join("glass-ui-glide-proof.png");
    // Per frame: (fill width, clip width, ring top-left, ring top-right, ring bottom,
    // alpha at (20, 30), first lit y >= 16 in column 60).
    // A still picture brings no new capture frame: repeat the last one.
    type Frame = (usize, usize, u8, u8, u8, u8, usize);
    let mut last: Option<Frame> = None;
    let mut watch = |host: &crate::Host, ms: u64, stop: &dyn Fn() -> bool| {
        let mut out: Vec<Frame> = vec![];
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) && !stop() {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(3))?;
            observer.inspect_bar(&path, |w, _, px| {
                let a = |x: u32, y: u32| px[((y * w + x) * 4 + 3) as usize];
                let lit = |y| (0..140.min(w)).filter(|&x| a(x, y) > 128).count();
                let top = (16..60).find(|&y| a(60, y) > 128).unwrap_or(99) as usize;
                out.push((
                    lit(10),
                    lit(30),
                    a(156, 21),
                    a(174, 21),
                    a(165, 43),
                    a(20, 30),
                    top,
                ))
            })?;
        }
        if out.is_empty() {
            out.extend(last);
        }
        last = out.last().copied();
        Ok::<_, windows::core::Error>(out)
    };
    let never = || false;
    watch(&host, 150, &never)?;
    let ring = |progress, ms| Ring {
        progress,
        argb: u32::MAX,
        width: 3.,
        ms,
        curve: Curve::Linear,
    };
    host.ring(4, ring(0.25, 0.), m)?;
    host.clip_to(3, 0., 0., Curve::Linear, m)?;
    let f = *watch(&host, 120, &never)?.last().expect("frames");
    assert!(f.0 == 0 && f.1 == 0, "empty fill, clipped rect: {f:?}");
    assert!(
        f.3 > 128 && f.2 < 64 && f.4 < 64,
        "quarter ring from 12 o'clock: {f:?}"
    );
    // One batch, three glides: Done lands when they do, well before the fallback.
    let start = Instant::now();
    let done = host.batched(|h| {
        h.fill_track_to(2, 1., 400., Curve::Linear, m)?;
        h.clip_to(3, 1., 400., Curve::Linear, m)?;
        h.ring(4, ring(1., 400.), m)
    })?;
    assert!(!done.finished() && done.left() > Duration::from_millis(1500));
    let seen = watch(&host, 1900, &|| done.finished())?;
    let took = start.elapsed();
    assert!(
        done.finished() && (350..1500).contains(&took.as_millis()),
        "{took:?}"
    );
    for (name, widths) in [
        ("fill", seen.iter().map(|f| f.0).collect::<Vec<_>>()),
        ("clip", seen.iter().map(|f| f.1).collect()),
    ] {
        let middle: std::collections::BTreeSet<_> =
            widths.iter().filter(|w| (5..95).contains(*w)).collect();
        assert!(middle.len() >= 4, "{name} snapped: {widths:?}");
        assert!(
            widths.windows(2).all(|p| p[1] + 1 >= p[0]),
            "{name}: {widths:?}"
        );
    }
    let f = *watch(&host, 60, &never)?.last().expect("frames");
    assert!(f.0 >= 99 && f.1 >= 99 && f.2 > 128, "landed: {f:?}");
    // A re-render with the glide's own value keeps it; a seek glides linearly on.
    host.animate_tree(tree(1.)?, m)?;
    host.fill_track_to(2, 0.5, 0., Curve::Linear, m)?;
    assert_eq!(watch(&host, 80, &never)?.last().map(|f| f.0), Some(50));
    host.fill_seek(2, 0.5, 0.5, m)?;
    let seen = watch(&host, 500, &never)?;
    host.animate_tree(tree(0.55)?, m)?;
    let after = watch(&host, 100, &never)?;
    let at = seen.last().map_or(0, |f| f.0);
    assert!((68..=84).contains(&at), "seek at 0.5 s: {at} {seen:?}");
    assert!(
        after.iter().all(|f| f.0 + 1 >= at),
        "stale sample snapped: {after:?}"
    );
    // Exact-length tint, then the caret blink, a pop and a hop.
    let tint = host.batched(|h| h.tint_to(3, 0x00ff_ffff, 300., Curve::Linear, m))?;
    let seen = watch(&host, 1000, &|| tint.finished())?;
    let fades: std::collections::BTreeSet<_> = seen
        .iter()
        .map(|f| f.5)
        .filter(|a| (20..230).contains(a))
        .collect();
    assert!(fades.len() >= 3 && tint.finished(), "{seen:?}");
    host.tint_to(3, u32::MAX, 0., Curve::Linear, m)?;
    host.cycle(3, Loop::Blink, 0., 1., 15, true)?;
    let seen = watch(&host, 1100, &never)?;
    assert!(seen.iter().any(|f| f.5 > 240) && seen.iter().any(|f| f.5 < 15));
    host.cycle(3, Loop::Blink, 0., 1., 15, false)?;
    watch(&host, 260, &never)?;
    host.pop(3, 0.6, Preset::Bouncy, m)?;
    let seen = watch(&host, 700, &never)?;
    assert!(seen.first().is_some_and(|f| f.1 < 90) && seen.last().is_some_and(|f| f.1 >= 99));
    let mut lift = host.anchored(3, [0.5, 0.5])?;
    let s = host.scale();
    // Offsets are the layer's own (layout at 10, 25): up 12, then back down.
    lift.hop(&[([10. * s, 13. * s], 120.), ([10. * s, 25. * s], 260.)], m)?;
    let seen = watch(&host, 500, &never)?;
    let tops: Vec<_> = seen.iter().map(|f| f.6).collect();
    assert!(
        tops.iter().any(|y| *y <= 18) && tops.last() == Some(&25),
        "{tops:?}"
    );
    Ok(())
}

/// Hidden proof: a paused seek bar re-rendered and re-sampled holds still; a playing one
/// moves at 1 s of track per s and never runs ahead to the end (live bug, 2026-12-20).
#[test]
fn seek_bar_holds_paused_and_runs_at_real_speed() -> Result<()> {
    use crate::{Input, Kind, Node, Paint, Preset, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    let tree = |fill: f32| -> Result<Node> {
        let bar = Node::leaf(
            100,
            10,
            Paint::Rect {
                argb: u32::MAX,
                radius: 0.,
                border: None,
            },
        )?;
        Node::leaf(200, 30, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(10, 5, bar.keyed(2).filled(fill)?)])
    };
    let m = Motion {
        preset: Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut host = ui.host(Kind::Bar, &tree(0.53)?, 100, false)?;
    let mut observer = Observer::proof(&host)?;
    let path = std::env::temp_dir().join("glass-ui-seek-proof.png");
    let mut watch = |host: &crate::Host, ms: u64| {
        let mut out = vec![];
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(3))?;
            observer.inspect_bar(&path, |w, _, px| {
                out.push(
                    (0..140.min(w))
                        .filter(|&x| px[((10 * w + x) * 4 + 3) as usize] > 128)
                        .count(),
                )
            })?;
        }
        Ok::<_, windows::core::Error>(out)
    };
    // Paused: the card re-renders and re-samples (hover, timeline events) many times.
    host.fill_seek(2, 0.53, 0., m)?;
    let mut seen = watch(&host, 300)?;
    for _ in 0..6 {
        host.animate_tree(tree(0.53)?, m)?;
        seen.extend(watch(&host, 150)?);
        host.fill_seek(2, 0.53, 0., m)?;
        seen.extend(watch(&host, 150)?);
    }
    assert!(
        seen.iter().all(|w| (51..=55).contains(w)),
        "paused moved: {seen:?}"
    );
    // Playing a 10 s track: 0.1 per s; after ~1 s it is near 0.63, nowhere near the end.
    host.fill_seek(2, 0.53, 0.1, m)?;
    let mut seen = watch(&host, 500)?;
    host.animate_tree(tree(0.53)?, m)?;
    host.fill_seek(2, 0.58, 0.1, m)?;
    seen.extend(watch(&host, 500)?);
    assert!(
        seen.windows(2).all(|p| p[1] + 1 >= p[0]),
        "went back: {seen:?}"
    );
    let last = *seen.last().expect("frames");
    assert!((59..=67).contains(&last), "speed: {seen:?}");
    Ok(())
}
