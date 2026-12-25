//! A disc that speeds up, turns and comes to rest again, all on the compositor: one
//! animation with an end, so nothing keeps the screen busy after it.
use crate::Host;
use std::time::Instant;
use windows::{
    Foundation::TimeSpan,
    core::{HSTRING, Result, h},
};
use windows_numerics::{Vector2, Vector3};

/// Seconds: speeding up, slowing down, and the whole turn.
const UP: f32 = 0.8;
const DOWN: f32 = 1.6;
const TOTAL: f32 = 8.;

/// One run of a disc, in turns per second.
#[derive(Clone, Copy, Debug)]
pub struct Spin {
    from: f32,
    to: f32,
    at: Instant,
}
impl Spin {
    fn speed(&self, seconds: f32) -> f32 {
        if seconds < UP {
            self.from + (self.to - self.from) * seconds / UP
        } else {
            self.to * ((TOTAL - seconds) / DOWN).clamp(0., 1.)
        }
    }
}

impl Host<'_> {
    /// Tilts a flat layer away from the viewer: squashed to `y` about its middle.
    pub fn lay_flat(&self, id: usize, y: f32) -> Result<()> {
        let v = self.layer(id)?;
        let size = v.Size()?;
        v.SetCenterPoint(Vector3::new(size.X / 2., size.Y / 2., 0.))?;
        v.SetScale(Vector3::new(1., y, 1.))
    }
    /// Turns a layer about its middle at `to` turns per second for 8 s, then lets it run down.
    /// It goes on from the angle and speed of `last`, the run before it. `to` 0 only slows it.
    pub fn spin(&self, id: usize, to: f32, last: Option<Spin>) -> Result<Spin> {
        let from = last.map_or(0., |s| s.speed(s.at.elapsed().as_secs_f32()));
        let v = self.layer(id)?;
        let size = v.Size()?;
        v.SetCenterPoint(Vector3::new(size.X / 2., size.Y / 2., 0.))?;
        let c = v.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        let (mut angle, mut done) = (0., 0.);
        let parts = [(UP, from, to), (TOTAL - DOWN, to, to), (TOTAL, to, 0.)];
        // Only slowing down: over once it stands, nothing runs on for the other seconds.
        let parts = if to == 0. { &parts[..1] } else { &parts[..] };
        let total = parts[parts.len() - 1].0;
        for &(end, v0, v1) in parts {
            angle += std::f32::consts::TAU * (v0 + v1) / 2. * (end - done);
            done = end;
            // The exact curve of a steady change from speed v0 to v1.
            let k = 2. / (3. * (v0 + v1).max(0.001));
            let ease = c.CreateCubicBezierEasingFunction(
                Vector2::new(1. / 3., k * v0),
                Vector2::new(2. / 3., 1. - k * v1),
            )?;
            let to = HSTRING::from(format!("this.StartingValue + {angle:.4}"));
            a.InsertExpressionKeyFrameWithEasingFunction(end / total, &to, &ease)?;
        }
        a.SetDuration(TimeSpan {
            Duration: (total * 10_000_000.) as i64,
        })?;
        v.StartAnimation(h!("RotationAngle"), &a)?;
        Ok(Spin {
            from,
            to,
            at: Instant::now(),
        })
    }
    /// Holds a turning layer at the angle it shows.
    pub fn stop_spin(&self, id: usize) -> Result<()> {
        self.layer(id)?.StopAnimation(h!("RotationAngle"))
    }
}

#[test]
fn a_spin_speeds_up_holds_and_ends() {
    let s = Spin {
        from: 0.5,
        to: 1.,
        at: Instant::now(),
    };
    assert_eq!(
        [0., UP, 4., TOTAL, 99.].map(|t| s.speed(t)),
        [0.5, 1., 1., 0., 0.]
    );
    assert!((s.speed(UP / 2.) - 0.75).abs() < 1e-5);
    assert!((s.speed(TOTAL - DOWN / 2.) - 0.5).abs() < 1e-5);
}
