//! The mesh stays attached to a keyed visual. Only 12 constants change per tick.
use super::{
    fold::Fold,
    look::{Canvas, Frame, Result},
};
use crate::core::Plan;
use glass_ui::{Host, Node, Paint, Preset};
use std::{cell::RefCell, time::Instant};

pub(super) const KEY: usize = 700;
pub(super) const SIDE: u32 = 148;
const PLANS: [Plan; 7] = [
    Plan::Work,
    Plan::Gaming,
    Plan::GamingOnBattery,
    Plan::Silent,
    Plan::MaxBattery,
    Plan::Turbo,
    Plan::LowPowerCharging,
];

pub(super) fn draw(c: &mut Canvas, plan: Option<Plan>, tint: u32, x: u32, y: u32) -> Result<()> {
    let Some(p) = plan else { return Ok(()) };
    c.marks.art = Some((p, tint, c.t.light));
    c.put(KEY, x + 204, y + 6, Node::leaf(SIDE, SIDE, Paint::Empty)?);
    Ok(())
}

fn target((plan, rgb, light): (Plan, u32, bool)) -> [f32; 12] {
    let mut v = [0.; 12];
    for (i, p) in PLANS.iter().enumerate() {
        v[i] = f32::from(*p == plan);
    }
    for (i, shift) in [16, 8, 0].into_iter().enumerate() {
        v[8 + i] = ((rgb >> shift) & 255) as f32 / 255.;
    }
    v[11] = f32::from(light);
    v
}
struct Pose {
    values: [f32; 12],
    velocity: [f32; 12],
    goal: [f32; 12],
}
impl Pose {
    fn new(goal: [f32; 12]) -> Self {
        Self {
            values: goal,
            velocity: [0.; 12],
            goal,
        }
    }
    // Exact critically damped Smooth spring. Retargeting keeps the previous velocity.
    fn advance(&mut self, dt: f32) {
        let w = std::f32::consts::TAU / Preset::Smooth.params().0;
        let e = (-w * dt).exp();
        for i in 0..12 {
            if i == 7 {
                self.values[i] += dt;
                continue;
            }
            let x = self.values[i] - self.goal[i];
            let v = self.velocity[i];
            let k = (v + w * x) * dt;
            self.values[i] = self.goal[i] + (x + k) * e;
            self.velocity[i] = (v - w * k) * e;
            if x.abs() < 1e-5 && v.abs() < 1e-4 {
                self.values[i] = self.goal[i];
                self.velocity[i] = 0.;
            }
        }
    }
}
struct Scene {
    gpu: Fold,
    pose: Pose,
    last: Instant,
    live: bool,
}
thread_local! {static SCENE:RefCell<Option<Scene>>=const{RefCell::new(None)};}
pub(super) fn release() {
    SCENE.set(None)
}
pub(super) fn running() -> bool {
    SCENE.with_borrow(|s| s.as_ref().is_some_and(|s| s.live))
}
pub(super) fn wait_frame() -> windows::core::Result<()> {
    if SCENE.with_borrow(|slot| slot.as_ref().is_some_and(|s| s.live && s.gpu.wait())) {
        return Ok(());
    }
    glass_ui::pacing::wait()
}
#[cfg(test)]
pub(super) fn accepted() -> windows::core::Result<u32> {
    SCENE.with_borrow(|slot| slot.as_ref().expect("live scene").gpu.accepted())
}
pub(super) fn tick() {
    SCENE.with_borrow_mut(|slot| {
        let Some(s) = slot.as_mut().filter(|s| s.live) else {
            return;
        };
        let now = Instant::now();
        s.pose.advance((now - s.last).as_secs_f32().min(0.05));
        s.last = now;
        if s.gpu.draw(&s.pose.values).is_err() {
            *slot = None;
        }
    });
}
pub(super) fn loops(host: &Host, frame: &Frame, live: bool) {
    let Some(mark) = frame.marks.art else {
        return release();
    };
    let goal = target(mark);
    SCENE.with_borrow_mut(|slot| {
        if let Some(s) = slot.as_mut().filter(|s| s.gpu.attached(host, KEY)) {
            s.pose.goal = goal;
            s.live = live;
            if !live {
                s.pose = Pose::new(goal);
                if s.gpu.draw(&goal).is_err() {
                    *slot = None;
                }
            }
            return;
        }
        *slot = None;
        if let Ok(mut gpu) = Fold::new(host, KEY)
            && gpu.draw(&goal).is_ok()
        {
            *slot = Some(Scene {
                gpu,
                pose: Pose::new(goal),
                last: Instant::now(),
                live,
            });
        }
    });
}

// Darken the text side and leave the animated tint visible behind the sculpture.
// A theme change swaps the mask. Plan changes animate the underlying solid fill.
pub(super) fn falloff(w: u32, h: u32, light: bool) -> windows::core::Result<Node> {
    use std::sync::{Arc, OnceLock};
    static MASKS: [OnceLock<Arc<[u8]>>; 2] = [OnceLock::new(), OnceLock::new()];
    let bgra = MASKS[light as usize].get_or_init(|| {
        let mut data = Vec::with_capacity(98 * 40 * 4);
        for y in 0..40 {
            for x in 0..98 {
                let u = x as f32 / 97.;
                let v = y as f32 / 39.;
                let dx = (5. - x.min(97 - x) as f32).max(0.);
                let dy = (5. - y.min(39 - y) as f32).max(0.);
                let edge = (5. - dx.hypot(dy)).clamp(0., 1.);
                let shade = (1. - u + 0.22 * (v - 0.5)).clamp(0., 1.);
                let a = (edge * shade * if light { 106. } else { 173. }) as u8;
                data.extend(if light {
                    [a, a, a, a]
                } else {
                    [a / 6, a / 12, a / 14, a]
                });
            }
        }
        data.into()
    });
    Node::leaf(
        w,
        h,
        Paint::Image {
            width: 98,
            height: 40,
            bgra: bgra.clone(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seven_stable_shapes_retarget_without_resetting_velocity() {
        let mut pose = Pose::new(target((Plan::Turbo, 0xff7300, false)));
        for p in PLANS {
            let before = pose.values;
            let speed = pose.velocity;
            pose.goal = target((p, 0x7766ee, true));
            pose.advance(0.);
            for (i, x) in before.iter().enumerate() {
                assert!((pose.values[i] - x).abs() < 1e-6);
            }
            assert_eq!(pose.velocity, speed);
            for _ in 0..14 {
                pose.advance(1. / 120.);
                assert!((pose.values[..7].iter().sum::<f32>() - 1.).abs() < 0.001);
            }
        }
        for _ in 0..120 {
            pose.advance(1. / 120.);
        }
        assert_eq!(pose.values[..7], pose.goal[..7]);
        assert!(pose.values[7] > 1.);
    }
}
