use super::*;
use layout::{Box4, Frame, Slot};

/// Live DWM thumbnails are HWND registrations, not Composition surfaces.
/// Retarget their bounds with the shared critical spring, preserving velocity.
struct Pose {
    live: sys::Live,
    value: [f32; 5],
    velocity: [f32; 5],
    goal: [f32; 5],
    home: Box4,
    last: Instant,
    leaving: bool,
    /// Open and close run the spec curves for their exact lengths; hover, drag and
    /// relayout use the spring, which inherits the curve's last velocity.
    ease: Option<Ease>,
}
#[derive(Clone, Copy)]
struct Ease {
    from: [f32; 5],
    start: Instant,
    ms: f32,
    curve: glass_ui::Curve,
}
impl Ease {
    /// Open: 350 ms `enter`; close: 280 ms `exit` (spec "Full screen"). None when
    /// motion is reduced or off: those keep the snap/crossfade path.
    fn new(from: [f32; 5], opening: bool, m: Motion) -> Option<Self> {
        let (ms, curve) = if opening {
            (350., glass_ui::Curve::Enter)
        } else {
            (280., glass_ui::Curve::Exit)
        };
        (!m.instant && !m.fade).then(|| Self {
            from,
            start: Instant::now(),
            ms: ms / m.speed.clamp(0.5, 2.),
            curve,
        })
    }
    /// Value at `now` toward `goal`, and whether the curve has landed.
    fn at(&self, goal: &[f32; 5], now: Instant) -> ([f32; 5], bool) {
        let t = now.saturating_duration_since(self.start).as_secs_f32() * 1000. / self.ms;
        let k = self.curve.at(t);
        (
            std::array::from_fn(|i| self.from[i] + (goal[i] - self.from[i]) * k),
            t >= 1.,
        )
    }
}
impl Pose {
    fn step(&mut self, now: Instant, m: Motion) -> bool {
        let dt = now.saturating_duration_since(self.last).as_secs_f32();
        self.last = now;
        if let Some(e) = self.ease {
            let (value, done) = e.at(&self.goal, now);
            for i in 0..5 {
                self.velocity[i] = if done || dt <= 0. {
                    0.
                } else {
                    (value[i] - self.value[i]) / dt
                };
            }
            self.value = value;
            if done {
                self.ease = None;
            }
            let rect = std::array::from_fn(|i| self.value[i].round() as i32);
            let _ = self.live.place(rect, self.value[4].round() as u8);
            return !done;
        }
        let w = std::f32::consts::TAU * m.speed / m.preset.params().0;
        let mut running = false;
        for i in 0..5 {
            running |= advance(
                &mut self.value[i],
                &mut self.velocity[i],
                self.goal[i],
                dt,
                if i == 4 {
                    if m.fade { 78. } else { 42. * m.speed }
                } else {
                    w
                },
                m.instant || m.fade && i != 4,
            );
        }
        let rect = std::array::from_fn(|i| self.value[i].round() as i32);
        let _ = self.live.place(rect, self.value[4].round() as u8);
        running
    }
}
fn target(rect: Box4, alpha: f32) -> [f32; 5] {
    let [x, y, w, h] = rect.map(|n| n as f32);
    [x, y, w, h, alpha]
}
pub(super) fn physical(rect: [u32; 4], scale: f32) -> Box4 {
    rect.map(|v| (v as f32 * scale).round() as i32)
}
fn lift([x, y, w, h]: Box4) -> Box4 {
    [x - w / 40, y - h / 40, w + w / 20, h + h / 20]
}

/// `stack`: every window, front to back. One not in it goes to the back.
fn back_to_front<'a>(
    slots: &'a [Slot],
    stack: &[isize],
    window: impl Fn(&Slot) -> isize,
) -> Vec<&'a Slot> {
    let mut order: Vec<_> = slots.iter().collect();
    order.sort_by_key(|s| {
        let depth = stack.iter().position(|h| *h == window(s));
        std::cmp::Reverse(depth.unwrap_or(usize::MAX))
    });
    order
}
#[test]
fn thumbnails_are_registered_rearmost_first() {
    let slots: Vec<_> = (0..4)
        .map(|index| Slot {
            index,
            bounds: [0; 4],
            shelf: false,
        })
        .collect();
    // Tiles are laid out by app; the windows 13, 10, 12 lie front to back; 11 just went.
    let order = back_to_front(&slots, &[99, 13, 10, 12], |s| 10 + s.index as isize);
    assert_eq!(
        order.iter().map(|s| s.index).collect::<Vec<_>>(),
        [1, 2, 0, 3]
    );
}

#[derive(Default)]
pub(super) struct Glides(HashMap<(isize, u32), Pose>);
impl Glides {
    #[cfg(test)]
    pub fn has_source(&self) -> bool {
        !self.0.is_empty()
    }
    pub fn target(
        &mut self,
        host: &Host,
        frame: &Frame,
        model: &Model,
        opening: bool,
    ) -> Result<()> {
        let now = Instant::now();
        for p in self.0.values_mut() {
            if !p.leaving {
                p.step(now, model.motion);
            }
            p.leaving = true;
            p.goal[4] = 0.;
        }
        // DWM draws a thumbnail over those registered before it: the rearmost window first, so
        // they fly out and home stacked as the real windows are.
        let new = |s: &Slot| {
            let app = &model.sources[s.index].app;
            !s.shelf && !model.fixture && !self.0.contains_key(&(app.id, app.pid))
        };
        let stack: Vec<isize> = if frame.slots.iter().any(new) {
            let all = glass_sys::desktop::windows().unwrap_or_default();
            all.iter().map(|w| w.hwnd.0 as isize).collect()
        } else {
            vec![]
        };
        for slot in back_to_front(&frame.slots, &stack, |s| model.sources[s.index].app.id) {
            let s = &model.sources[slot.index];
            let on = model.selected == Some(slot.index);
            let bounds = physical(slot.bounds, host.scale());
            let mut transform = host.anchored(model.id(slot.index), [0.5, 0.5])?;
            let zoom = if on && !model.motion.fade && !model.motion.instant {
                1.05
            } else {
                1.
            };
            transform.press(zoom, model.motion)?;
            if slot.shelf || model.fixture {
                continue;
            }
            let goal = if zoom > 1. { lift(bounds) } else { bounds };
            let id = (s.app.id, s.app.pid);
            if let std::collections::hash_map::Entry::Vacant(entry) = self.0.entry(id) {
                let Ok(live) = sys::Live::register(host.hwnd(), &s.app) else {
                    continue;
                };
                let start = if opening && !model.motion.fade && !model.motion.instant {
                    s.home
                } else {
                    goal
                };
                entry.insert(Pose {
                    live,
                    home: s.home,
                    value: target(
                        start,
                        if opening && !model.motion.fade {
                            255.
                        } else {
                            0.
                        },
                    ),
                    goal: target(goal, 255.),
                    velocity: [0.; 5],
                    last: now,
                    leaving: false,
                    ease: None,
                });
                if let Some(p) = self.0.get_mut(&id).filter(|_| opening) {
                    p.ease = Ease::new(p.value, true, model.motion);
                }
            }
            if let Some(p) = self.0.get_mut(&id) {
                let goal = target(goal, 255.);
                // A new place drops the curve (the spring continues with its velocity),
                // except a reopen, which turns around on the open curve.
                if p.goal[..4] != goal[..4] {
                    p.ease = if opening {
                        Ease::new(p.value, true, model.motion)
                    } else {
                        None
                    };
                }
                p.home = s.home;
                p.goal = goal;
                p.leaving = false;
            }
        }
        Ok(())
    }
    /// Exercise the production spring on hidden, process-owned thumbnails only.
    pub fn sample(
        &mut self,
        owner: &Host,
        windows: &[Host],
        model: &Model,
        frame: &Frame,
    ) -> Result<()> {
        let last = Instant::now();
        for slot in &frame.slots {
            let i = slot.index;
            let home = model.sources[i].home;
            let live = sys::Live::synthetic(owner.hwnd(), windows[i].hwnd())?;
            live.place(home, 255)?;
            self.0.insert(
                (i as isize, 0),
                Pose {
                    live,
                    home,
                    value: target(home, 255.),
                    velocity: [0.; 5],
                    goal: target(physical(slot.bounds, owner.scale()), 255.),
                    last,
                    leaving: false,
                    ease: Ease::new(target(home, 255.), true, model.motion),
                },
            );
        }
        Ok(())
    }
    pub fn drag(&mut self, app: &AppWindow, position: [f32; 2], scale: f32) {
        if let Some(p) = self.0.get_mut(&(app.id, app.pid)) {
            let [x, y] = position.map(|d| d * scale);
            p.goal = [
                x - 60. * scale,
                y - 36. * scale,
                120. * scale,
                72. * scale,
                211.,
            ];
            p.ease = None;
        }
    }
    pub fn home(&mut self, m: Motion) {
        for p in self.0.values_mut() {
            if !p.leaving {
                p.last = Instant::now();
                if m.fade || m.instant {
                    p.goal[4] = 0.;
                } else {
                    p.goal = target(p.home, 255.);
                    p.ease = Ease::new(p.value, false, m);
                }
            }
        }
    }
    pub fn tick(&mut self, m: Motion) -> bool {
        let mut moving = false;
        let now = Instant::now();
        self.0.retain(|_, p| {
            let active = p.step(now, m);
            moving |= active;
            active || !p.leaving
        });
        moving
    }
}

fn advance(value: &mut f32, velocity: &mut f32, goal: f32, dt: f32, w: f32, snap: bool) -> bool {
    let d = *value - goal;
    let v = *velocity;
    if snap || (d.abs() < 0.5 && v.abs() < 5.) {
        *value = goal;
        *velocity = 0.;
        return false;
    }
    let k = (v + w * d) * dt;
    let decay = (-w * dt).exp();
    *value = goal + (d + k) * decay;
    *velocity = (v - w * k) * decay;
    true
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn open_and_close_curves_land_on_time() {
        let m = Motion::resolve(Preset::Default, "mission", |_| None, true, false, false);
        let (Some(open), Some(close)) = (Ease::new([0.; 5], true, m), Ease::new([0.; 5], false, m))
        else {
            panic!("curves are on with full motion")
        };
        assert_eq!((open.ms, close.ms), (350., 280.));
        let goal = [100.; 5];
        let at = |e: &Ease, ms: u64| e.at(&goal, e.start + Duration::from_millis(ms));
        // Enter decelerates (well past half by a third), exit accelerates.
        assert!(at(&open, 117).0[0] > 60. && !at(&open, 117).1);
        assert!(at(&close, 93).0[0] < 25.);
        assert_eq!(at(&open, 350), (goal, true));
        assert_eq!(at(&close, 280), (goal, true));
        let fade = Motion::resolve(
            Preset::Default,
            "m",
            |k| (k == "reduce_motion").then_some("1"),
            true,
            false,
            false,
        );
        assert!(Ease::new([0.; 5], true, fade).is_none());
    }
    #[test]
    fn interruption_preserves_velocity_then_reverses() {
        let (mut x, mut v) = (0., 0.);
        advance(&mut x, &mut v, 100., 0.05, 18., false);
        let before = (x, v);
        advance(&mut x, &mut v, 0., 0., 18., false);
        assert_eq!(before, (x, v));
        assert!(v > 0.);
        advance(&mut x, &mut v, 0., 0.2, 18., false);
        assert!(v < 0. && x < before.0);
        assert!(!advance(&mut x, &mut v, 100., 0., 18., true));
        assert_eq!((x, v), (100., 0.));
    }
}
