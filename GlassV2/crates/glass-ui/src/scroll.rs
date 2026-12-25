use crate::{Host, Motion};
use std::time::{Duration, Instant};
use windows::{
    Foundation::TimeSpan,
    UI::Composition::Interactions::*,
    core::{Result, h},
};
use windows_numerics::Vector3;

/// Apply only the available distance, passing the remainder to an enclosing list.
fn consume(start: f32, delta: f32, limit: f32) -> (f32, f32) {
    let end = (start + delta).clamp(0., limit);
    (end, delta - (end - start))
}

use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use windows::core::{Ref, implement};
// Tracker.Position can return only the last committed endpoint while a
// spring is running. Retain the compositor's actual sample for input.
#[implement(IInteractionTrackerOwner)]
struct Position(Arc<AtomicU32>, Arc<std::sync::atomic::AtomicBool>, u32);
impl IInteractionTrackerOwner_Impl for Position_Impl {
    fn CustomAnimationStateEntered(
        &self,
        _: Ref<InteractionTracker>,
        _: Ref<InteractionTrackerCustomAnimationStateEnteredArgs>,
    ) -> Result<()> {
        Ok(())
    }
    fn IdleStateEntered(
        &self,
        _: Ref<InteractionTracker>,
        _: Ref<InteractionTrackerIdleStateEnteredArgs>,
    ) -> Result<()> {
        Ok(())
    }
    fn InertiaStateEntered(
        &self,
        _: Ref<InteractionTracker>,
        _: Ref<InteractionTrackerInertiaStateEnteredArgs>,
    ) -> Result<()> {
        Ok(())
    }
    fn InteractingStateEntered(
        &self,
        _: Ref<InteractionTracker>,
        _: Ref<InteractionTrackerInteractingStateEnteredArgs>,
    ) -> Result<()> {
        Ok(())
    }
    fn RequestIgnored(
        &self,
        _: Ref<InteractionTracker>,
        _: Ref<InteractionTrackerRequestIgnoredArgs>,
    ) -> Result<()> {
        Ok(())
    }

    fn ValuesChanged(
        &self,
        _: Ref<InteractionTracker>,
        args: Ref<InteractionTrackerValuesChangedArgs>,
    ) -> Result<()> {
        self.0
            .store(args.ok()?.Position()?.Y.to_bits(), Ordering::Relaxed);
        self.1.store(true, Ordering::Release);
        use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
        // SAFETY: WM_NULL has no side effects or pointer payload; wakes the pump.
        unsafe {
            let _ = PostThreadMessageW(self.2, WM_NULL, WPARAM(0), LPARAM(0));
        }
        Ok(())
    }
}
pub struct Scroll {
    sample: Arc<AtomicU32>,
    moved: Arc<std::sync::atomic::AtomicBool>,
    _owner: IInteractionTrackerOwner,
    rows: windows::UI::Composition::ContainerVisual,
    tracker: InteractionTracker,
    margin: f32,
    fine_goal: Option<(f32, Instant)>,
    pull: Option<(f32, Instant)>,
    pending: Option<Curve>,
    limit: f32,
}
impl Scroll {
    /// The content node must be the viewport's only child, at origin (0,0).
    pub fn attach(host: &Host, viewport: usize, content: usize) -> Result<Self> {
        let frame = host.layer(viewport)?;
        let rows = host.layer(content)?;
        let c = frame.Compositor()?;
        frame.SetClip(&c.CreateInsetClip()?)?;
        let sample = Arc::new(AtomicU32::new(0));
        let moved = Arc::new(std::sync::atomic::AtomicBool::new(false));
        // SAFETY: only the numeric ID of this STA is kept, to wake its pump.
        let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        let owner: IInteractionTrackerOwner = Position(sample.clone(), moved.clone(), tid).into();
        let tracker = InteractionTracker::CreateWithOwner(&c, &owner)?;
        let mut scroll = Self {
            sample,
            moved,
            _owner: owner,
            rows: rows.clone(),
            tracker,
            margin: 0.,
            fine_goal: None,
            pull: None,
            pending: None,
            limit: 0.,
        };
        scroll.resize(host, viewport, content)?;
        host.scrolls
            .borrow_mut()
            .insert(content, Arc::downgrade(&scroll.sample));
        Ok(scroll)
    }
    pub fn resize(&mut self, host: &Host, viewport: usize, content: usize) -> Result<()> {
        let offset = self
            .rows
            .Compositor()?
            .CreateExpressionAnimationWithExpression(h!("-scroll.Position.Y"))?;
        offset.SetReferenceParameter(h!("scroll"), &self.tracker)?;
        self.rows.StartAnimation(h!("Offset.Y"), &offset)?;
        self.limit = (host.layer(content)?.Size()?.Y - host.layer(viewport)?.Size()?.Y).max(0.);
        self.pending = None;
        self.fine_goal = None;
        self.pull = None;
        self.margin = 24. * host.scale();
        self.tracker
            .SetMinPosition(Vector3::new(0., -self.margin, 0.))?;
        self.tracker
            .SetMaxPosition(Vector3::new(0., self.limit + self.margin, 0.))
    }
    /// True once after the tracker's position changed (the pump is woken for it):
    /// window rows from `position` when it is, instead of polling while moving.
    pub fn changed(&self) -> bool {
        self.moved.swap(false, Ordering::AcqRel)
    }
    pub fn position(&self) -> Result<f32> {
        Ok(f32::from_bits(self.sample.load(Ordering::Relaxed)))
    }
    pub fn limit(&self) -> f32 {
        self.limit
    }
    /// An absolute section reveal must not accumulate the previous wheel target.
    pub fn reveal_to(&mut self, y: f32, motion: Motion) -> Result<()> {
        if !y.is_finite() || !(0.5..=2.).contains(&motion.speed) {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let end = y.clamp(0., self.limit);
        // (A page that just got shorter is already at its new end; the sample is not yet.)
        let current = self.position()?.min(self.limit);
        if motion.instant || motion.fade || (end - current).abs() < 0.5 {
            return self.drag_to(end);
        }
        let velocity = self
            .pending
            .map_or(0., |c| c.sample(c.start.elapsed().as_secs_f32()).1);
        self.fine_goal = None;
        self.pull = None;
        self.animate(Curve::new(current, end, velocity, 0.22 / motion.speed, 0.))
    }
    pub fn drag_to(&mut self, y: f32) -> Result<()> {
        if !y.is_finite() {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        self.pending = None;
        self.fine_goal = None;
        self.pull = None;
        // TryUpdatePosition can leave the sampled tracker coordinate at its
        // preceding animation endpoint. A constant keyframe commits the same
        // value for hit testing and presentation without adding easing.
        let point = Vector3::new(0., y.clamp(0., self.limit), 0.);
        let set = self
            .tracker
            .Compositor()?
            .CreateVector3KeyFrameAnimation()?;
        set.SetDuration(TimeSpan { Duration: 10_000 })?;
        set.InsertKeyFrame(0., point)?;
        set.InsertKeyFrame(1., point)?;
        self.tracker.TryUpdatePositionWithAnimation(&set)?;
        Ok(())
    }
    /// Wheel units are signed Win32 deltas. Precision drivers may already
    /// deliver inertia as a stream of fractional ticks, so follow them directly.
    pub fn wheel(&mut self, delta: i32, fine: bool, scale: f32, motion: Motion) -> Result<f32> {
        if !(0.5..=4.).contains(&scale) {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        if !fine {
            return self.scroll_by(-(delta as f32) * scale * 0.67, motion);
        }
        let now = Instant::now();
        let origin = match self.fine_goal {
            Some((y, until)) if now < until => y,
            _ => self.position()?.clamp(0., self.limit),
        };
        let (y, rest) = consume(origin, -(delta as f32) * 0.35 * scale, self.limit);
        if motion.instant || motion.fade {
            self.drag_to(y)?
        } else {
            let sum = accumulate(self.pull, now, rest);
            self.edge(y, sum)?;
            self.pull = (sum != 0.).then_some((sum, now));
        }
        self.fine_goal = Some((y, now + Duration::from_millis(100)));
        Ok(rest)
    }
    pub fn drag_by(&mut self, origin: f32, delta: f32, motion: Motion) -> Result<f32> {
        if !origin.is_finite() || !delta.is_finite() {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let (end, rest) = consume(origin, delta, self.limit);
        if motion.instant || motion.fade {
            self.drag_to(end)?
        } else {
            self.edge(end, rest)?
        }
        Ok(rest)
    }
    fn edge(&mut self, end: f32, rest: f32) -> Result<()> {
        if rest == 0. {
            return self.drag_to(end);
        }
        let pulled = end + self.margin * (rest / self.margin).tanh();
        self.animate(Curve::new(pulled, end, 0., 0.22, 0.08))
    }
    pub fn scroll_by(&mut self, delta: f32, motion: Motion) -> Result<f32> {
        if !(0.5..=2.).contains(&motion.speed) || !delta.is_finite() {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        self.fine_goal = None;
        self.pull = None;
        let current = self.position()?;
        let (start, velocity) = match self.pending {
            Some(curve) if curve.start.elapsed().as_secs_f32() < curve.length + curve.hold => (
                curve.end,
                curve.sample(curve.start.elapsed().as_secs_f32()).1,
            ),
            _ => (current.clamp(0., self.limit), 0.),
        };
        let (end, rest) = consume(start, delta, self.limit);
        if motion.instant || motion.fade {
            self.drag_to(end)?
        } else if end == start {
            if (current - end).abs() < 1. && rest != 0. {
                self.edge(end, rest)?
            }
        } else {
            self.animate(Curve::new(current, end, velocity, 0.22 / motion.speed, 0.))?
        }
        Ok(rest)
    }
    fn animate(&mut self, curve: Curve) -> Result<()> {
        let animation = self
            .tracker
            .Compositor()?
            .CreateVector3KeyFrameAnimation()?;
        let duration = curve.length + curve.hold;
        animation.SetDuration(TimeSpan {
            Duration: (duration * 1e7) as i64,
        })?;
        if curve.hold > 0. {
            animation.InsertKeyFrame(0., Vector3::new(0., curve.from, 0.))?;
        }
        for i in 0..=20 {
            let t = curve.hold + curve.length * i as f32 / 20.;
            let y = if i == 20 {
                curve.end
            } else {
                curve.sample(t).0
            };
            animation.InsertKeyFrame((t / duration).min(1.), Vector3::new(0., y, 0.))?;
        }
        self.tracker.TryUpdatePositionWithAnimation(&animation)?;
        self.pending = Some(curve);
        Ok(())
    }
}
#[derive(Clone, Copy)]
struct Curve {
    start: Instant,
    from: f32,
    end: f32,
    velocity: f32,
    length: f32,
    hold: f32,
}
impl Curve {
    fn new(from: f32, end: f32, velocity: f32, length: f32, hold: f32) -> Self {
        Self {
            start: Instant::now(),
            from,
            end,
            velocity,
            length,
            hold,
        }
    }
    fn sample(self, t: f32) -> (f32, f32) {
        let t = (t - self.hold).max(0.);
        let w = 8. / self.length;
        let dx = self.from - self.end;
        let slope = self.velocity + w * dx;
        let decay = (-w * t).exp();
        (
            self.end + (dx + slope * t) * decay,
            (self.velocity - w * slope * t) * decay,
        )
    }
}
#[test]
fn carry_and_release() {
    let a = Curve::new(0., 80., 0., 0.22, 0.);
    let (x, v) = a.sample(0.05);
    assert!(v > 0.);
    let b = Curve::new(x, 160., v, 0.22, 0.);
    assert!((b.sample(0.).0 - x).abs() < 0.001);
    assert_eq!(b.sample(0.).1, v);
    let c = Curve::new(-20., 0., 0., 0.22, 0.08);
    assert_eq!(c.sample(0.079).0, -20.);
    assert!(c.sample(0.29).0.abs() < 0.1);
}
impl Drop for Scroll {
    fn drop(&mut self) {
        let _ = self.rows.StopAnimation(h!("Offset.Y"));
    }
}
#[test]
fn parent_gets_only_remainder() {
    for (y, d, goal, rest) in [
        (20., -21., 0., -1.),
        (20., -20., 0., 0.),
        (20., -19., 1., 0.),
        (80., 19., 99., 0.),
        (80., 20., 100., 0.),
        (80., 21., 100., 1.),
        (0., -0.5, 0., -0.5),
    ] {
        assert_eq!(consume(y, d, 100.), (goal, rest));
        assert_eq!(consume(50., rest, 100.), (50. + rest, 0.));
    }
}

fn accumulate(previous: Option<(f32, Instant)>, now: Instant, rest: f32) -> f32 {
    match previous {
        Some((sum, at))
            if now.duration_since(at) < Duration::from_millis(80) && rest * sum > 0. =>
        {
            sum + rest
        }
        _ => rest,
    }
}
#[test]
fn edge_burst() {
    let t = Instant::now();
    let p = Some((-12., t));
    assert_eq!(accumulate(p, t + Duration::from_millis(79), -2.), -14.);
    assert_eq!(accumulate(p, t + Duration::from_millis(80), -2.), -2.);
    assert_eq!(accumulate(p, t, 1.), 1.);
    assert_eq!(accumulate(p, t, 0.), 0.);
}
