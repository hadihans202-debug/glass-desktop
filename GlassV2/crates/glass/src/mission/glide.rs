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
    /// A minimised window's restored width and height: it has no home on the screen to fly to.
    shelf: Option<[i32; 2]>,
    last: Instant,
    leaving: bool,
    /// Open and close run the spec curves for their exact lengths; hover, drag and
    /// relayout use the spring, which inherits the curve's last velocity.
    ease: Option<Ease>,
    /// Its window's place front to back when the picture was first registered.
    depth: usize,
    /// Dropped on a desktop's button: it stays there until the next list takes it out.
    held: bool,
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
    /// The close: home to its place on the screen. A shelf picture fades where it stands, except
    /// the picked one, which the restore flight takes over from there.
    fn away(&mut self, picked: bool, m: Motion) {
        // (Without motion no restore flight takes it over: it fades with the rest.)
        if self.shelf.is_some() && picked && !m.fade && !m.instant {
            return;
        }
        self.last = Instant::now();
        if self.shelf.is_some() || m.fade || m.instant {
            self.goal[4] = 0.;
        } else {
            self.goal = target(self.home, 255.);
        }
        self.ease = Ease::new(self.value, false, m);
    }
    /// Draws the picture over every other one, where it stands now.
    fn raise(&mut self) {
        let rect = std::array::from_fn(|i| self.value[i].round() as i32);
        // Refused (its window just went): the old picture stays.
        let _ = self.live.raise(rect, self.value[4].round() as u8);
    }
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
/// Where a shelf picture starts: 14 DIP lower, like the cell it lies on (`Pane::animate`).
fn rise([x, y, w, h]: Box4, scale: f32) -> Box4 {
    [x, y + (14. * scale).round() as i32, w, h]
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
pub(super) struct Glides(HashMap<(isize, u32), Pose>, Option<(isize, u32)>);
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
            let mut transform = host.anchored(model.id(slot.index), [0.5, 0.5])?;
            let zoom = if on && !model.motion.fade && !model.motion.instant {
                1.05
            } else {
                1.
            };
            transform.press(zoom, model.motion)?;
            if model.fixture {
                continue;
            }
            let id = (s.app.id, s.app.pid);
            // Without a shape or a picture its cell keeps the icon.
            let shelf = if slot.shelf {
                // Others see the screen: a minimised window keeps its icon.
                if glass_sys::presenter::active() {
                    continue;
                }
                let known = self.0.get(&id).and_then(|p| p.shelf);
                let Some(shape) = known.or_else(|| sys::restore_shape(s.app.id)) else {
                    continue;
                };
                Some(shape)
            } else {
                None
            };
            // In its true shape in every slot: a slot has a smallest width, a thumbnail stretches.
            let shape = shelf.unwrap_or([s.home[2], s.home[3]]);
            let bounds = physical(layout::picture(slot.bounds, shape), host.scale());
            let goal = if zoom > 1. { lift(bounds) } else { bounds };
            if let std::collections::hash_map::Entry::Vacant(entry) = self.0.entry(id) {
                let Ok(live) = sys::Live::register(host.hwnd(), &s.app) else {
                    continue;
                };
                let start = if !opening || model.motion.fade || model.motion.instant {
                    goal
                } else if shelf.is_some() {
                    rise(goal, host.scale())
                } else {
                    s.home
                };
                entry.insert(Pose {
                    live,
                    home: s.home,
                    shelf,
                    value: target(
                        start,
                        if opening && !model.motion.fade && shelf.is_none() {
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
                    depth: stack
                        .iter()
                        .position(|h| *h == s.app.id)
                        .unwrap_or(usize::MAX),
                    held: false,
                });
                if let Some(p) = self.0.get_mut(&id).filter(|_| opening) {
                    p.ease = Ease::new(p.value, true, model.motion);
                }
            }
            if let Some(p) = self.0.get_mut(&id) {
                let goal = target(goal, 255.);
                // A new place drops the curve (the spring continues with its velocity),
                // except a reopen, which turns around on the open curve (a shelf picture too,
                // which was fading at the same place).
                // A dropped one stays on its desktop's button.
                if !p.held {
                    if opening || p.goal[..4] != goal[..4] {
                        p.ease = if opening {
                            Ease::new(p.value, true, model.motion)
                        } else {
                            None
                        };
                    }
                    p.goal = goal;
                }
                p.goal[4] = 255.;
                p.home = s.home;
                p.shelf = shelf;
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
                    shelf: None,
                    value: target(home, 255.),
                    velocity: [0.; 5],
                    goal: target(physical(slot.bounds, owner.scale()), 255.),
                    last,
                    leaving: false,
                    ease: Ease::new(target(home, 255.), true, model.motion),
                    depth: 0,
                    held: false,
                },
            );
        }
        Ok(())
    }
    pub fn drag(&mut self, app: &AppWindow, position: [f32; 2], scale: f32) {
        let id = (app.id, app.pid);
        if let Some(p) = self.0.get_mut(&id) {
            // Over every other picture, once for this drag.
            if self.1 != Some(id) {
                p.raise();
                self.1 = Some(id);
            }
            let [x, y] = position.map(|d| d * scale);
            // Its true shape, inside 120 x 72.
            let shape = p.shelf.unwrap_or([p.home[2], p.home[3]]);
            let [_, _, w, h] = layout::picture([0, 0, 120, 72], shape).map(|v| v as f32 * scale);
            p.goal = [x - w / 2., y - h / 2., w, h, 211.];
            p.ease = None;
            p.held = false;
        }
    }
    /// The window was sent to the desktop of the button at `tile` (DIP): the picture goes there
    /// and waits for the list without it, or for `release`.
    pub fn drop_in(&mut self, app: &AppWindow, tile: [u32; 4], scale: f32) {
        if let Some(p) = self.0.get_mut(&(app.id, app.pid)) {
            let shape = p.shelf.unwrap_or([p.home[2], p.home[3]]);
            p.goal = target(physical(layout::picture(tile, shape), scale), 255.);
            p.ease = None;
            p.held = true;
        }
    }
    /// No picture is held on a button any more: the next layout takes it back.
    pub fn release(&mut self) {
        for p in self.0.values_mut() {
            p.held = false;
        }
    }
    /// A picture of `app` stands in its cell.
    pub fn covers(&self, app: &AppWindow) -> bool {
        self.0.get(&(app.id, app.pid)).is_some_and(|p| !p.leaving)
    }
    /// The restore flight shows this picture from here on.
    pub fn hand_over(&mut self, app: &AppWindow) {
        self.0.remove(&(app.id, app.pid));
    }
    /// Where the picture of `app` stands, or is on its way to.
    pub fn place(&self, app: &AppWindow) -> Option<Box4> {
        let p = self.0.get(&(app.id, app.pid)).filter(|p| !p.leaving)?;
        Some(std::array::from_fn(|i| p.goal[i].round() as i32))
    }
    pub fn home(&mut self, picked: Option<&AppWindow>, m: Motion) {
        let picked = picked.map(|a| (a.id, a.pid));
        self.release();
        // A dragged picture is the newest: put the real order back, rearmost first.
        if self.1.take().is_some() {
            let mut all: Vec<_> = self.0.values_mut().filter(|p| !p.leaving).collect();
            all.sort_by_key(|p| std::cmp::Reverse(p.depth));
            all.into_iter().for_each(Pose::raise);
        }
        // The picked window is in front now: so is its picture, all the way home.
        if let Some(p) = picked.and_then(|id| self.0.get_mut(&id))
            && !p.leaving
        {
            p.raise();
        }
        for (id, p) in &mut self.0 {
            if !p.leaving {
                p.away(picked == Some(*id), m);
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
    /// Two hidden windows of this process: one picture on the shelf, one of an open window.
    #[test]
    fn a_shelf_picture_fades_in_place_and_the_picked_one_stays() -> Result<()> {
        let ui = Ui::new_proof()?;
        let tiny = layout::rect(120, 80, 0xff374973, 8., None)?;
        let owner = ui.host(Kind::Popup, &tiny, 100, false)?;
        let window = ui.host(Kind::Popup, &tiny, 100, false)?;
        let m = Motion::resolve(Preset::Default, "mission", |_| None, true, false, false);
        let fade = Motion::resolve(
            Preset::Default,
            "m",
            |k| (k == "reduce_motion").then_some("1"),
            true,
            false,
            false,
        );
        let at = [300, 600, 148, 83];
        let pose = |shelf: Option<[i32; 2]>| -> Result<Pose> {
            Ok(Pose {
                live: sys::Live::synthetic(owner.hwnd(), window.hwnd())?,
                value: target(at, 255.),
                velocity: [0.; 5],
                goal: target(at, 255.),
                home: [10, 20, 900, 500],
                shelf,
                last: Instant::now(),
                leaving: false,
                ease: None,
                depth: 0,
                held: false,
            })
        };
        let mut p = pose(Some([1600, 900]))?;
        p.away(false, m);
        assert_eq!(p.goal, target(at, 0.), "fades where it stands");
        assert_eq!(p.ease.map(|e| e.ms), Some(280.));
        let mut p = pose(Some([1600, 900]))?;
        p.away(true, m);
        assert_eq!(p.goal, target(at, 255.), "the picked one stays solid");
        let mut p = pose(Some([1600, 900]))?;
        p.away(true, fade);
        assert_eq!(p.goal, target(at, 0.), "with reduce motion it fades too");
        let mut p = pose(None)?;
        p.away(true, m);
        assert_eq!(p.goal, target([10, 20, 900, 500], 255.), "home");
        let mut p = pose(None)?;
        p.away(false, fade);
        assert_eq!((p.goal, p.ease.is_none()), (target(at, 0.), true));
        assert_eq!(rise(at, 2.), [300, 628, 148, 83]);
        Ok(())
    }
    /// Hidden pictures of one hidden window under the fixtures' ids, all standing at `AT`.
    const AT: Box4 = [300, 600, 148, 83];
    fn glides(owner: &Host, window: &Host, count: isize) -> Result<Glides> {
        let mut g = Glides::default();
        for i in 0..count {
            g.0.insert(
                (100 + i, 100 + i as u32),
                Pose {
                    live: sys::Live::synthetic(owner.hwnd(), window.hwnd())?,
                    value: target(AT, 255.),
                    velocity: [0.; 5],
                    goal: target(AT, 255.),
                    home: [10, 20, 900, 500],
                    shelf: None,
                    last: Instant::now(),
                    leaving: false,
                    ease: None,
                    depth: i as usize,
                    held: false,
                },
            );
        }
        Ok(g)
    }
    fn id(g: &Glides, app: &AppWindow) -> isize {
        g.0[&(app.id, app.pid)].live.id()
    }
    #[test]
    fn the_picked_and_the_dragged_picture_come_to_the_top() -> Result<()> {
        let ui = Ui::new_proof()?;
        let tiny = layout::rect(120, 80, 0xff374973, 8., None)?;
        let owner = ui.host(Kind::Popup, &tiny, 100, false)?;
        let window = ui.host(Kind::Popup, &tiny, 100, false)?;
        let m = Motion::resolve(Preset::Default, "mission", |_| None, true, false, false);
        let apps: Vec<_> = fixtures(2).into_iter().map(|s| s.app).collect();
        // The pick is registered anew before it flies home, from where it stood.
        let mut g = glides(&owner, &window, 2)?;
        let was = [id(&g, &apps[0]), id(&g, &apps[1])];
        g.home(Some(&apps[0]), m);
        assert_ne!(id(&g, &apps[0]), was[0]);
        assert_eq!(id(&g, &apps[1]), was[1]);
        assert_eq!(g.0[&(100, 100)].value, target(AT, 255.), "no jump");
        // A drag raises once; the close then registers every picture again, in order.
        let mut g = glides(&owner, &window, 2)?;
        let was = [id(&g, &apps[0]), id(&g, &apps[1])];
        g.drag(&apps[1], [50., 50.], 1.);
        let lifted = id(&g, &apps[1]);
        assert_ne!(lifted, was[1]);
        g.drag(&apps[1], [60., 60.], 1.);
        assert_eq!(id(&g, &apps[1]), lifted, "once");
        assert_eq!(id(&g, &apps[0]), was[0]);
        g.home(None, m);
        assert_ne!(id(&g, &apps[0]), was[0]);
        assert_ne!(id(&g, &apps[1]), lifted);
        Ok(())
    }
    #[test]
    fn a_shelf_icon_is_clear_under_its_picture() -> Result<()> {
        let ui = Ui::new_proof()?;
        let tiny = layout::rect(120, 80, 0xff374973, 8., None)?;
        let window = ui.host(Kind::Popup, &tiny, 100, false)?;
        let mut p = Pane::new(&ui, Model::new([1280, 720], false, synthetic(1).motion))?;
        p.model.update(fixtures(4));
        p.settle(&ui)?;
        // Windows 2 and 3 are on the shelf; only window 2 has a picture.
        let icon = |p: &Pane<'_>, i| p.frame.tree.rect_of(p.model.id(i) + layout::STAND_IN);
        assert!(icon(&p, 0).is_none());
        assert_eq!(icon(&p, 2).map(|r| (r[2], r[3])), Some((36, 36)));
        p.glides = glides(&p.host, &window, 3)?;
        p.cover(&|_| true)?;
        let only = std::collections::HashSet::from([p.model.id(2)]);
        assert_eq!(p.covered, only);
        // The close leaves it clear for the whole fade.
        p.close()?;
        assert_eq!(p.covered, only);
        p.glides = Default::default();
        p.cover(&|_| false)?;
        assert!(p.covered.is_empty(), "no picture: the icon is back");
        Ok(())
    }
    #[test]
    fn a_handed_over_picture_leaves_the_others() -> Result<()> {
        let ui = Ui::new_proof()?;
        let tiny = layout::rect(120, 80, 0xff374973, 8., None)?;
        let owner = ui.host(Kind::Popup, &tiny, 100, false)?;
        let window = ui.host(Kind::Popup, &tiny, 100, false)?;
        let apps: Vec<_> = fixtures(2).into_iter().map(|s| s.app).collect();
        let mut g = glides(&owner, &window, 2)?;
        g.hand_over(&apps[0]);
        assert!(!g.covers(&apps[0]) && g.covers(&apps[1]));
        Ok(())
    }
    #[test]
    fn a_dropped_picture_waits_on_the_button() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut model = Model::new([1280, 720], false, synthetic(1).motion);
        model.update(fixtures(2));
        for s in &mut model.sources {
            s.app.minimized = false;
        }
        let frame = layout::frame(&ui, &model, None)?;
        let host = ui.host(Kind::Popup, &frame.tree, 100, false)?;
        let window = ui.host(Kind::Popup, &frame.tree, 100, false)?;
        let mut g = glides(&host, &window, 2)?;
        let app = model.sources[0].app.clone();
        let goal = |g: &Glides| g.0[&(app.id, app.pid)].goal;
        g.target(&host, &frame, &model, false)?;
        let cell = goal(&g);
        g.drop_in(&app, [600, 16, 94, 76], host.scale());
        let dropped = goal(&g);
        assert_ne!(dropped, cell);
        // The list still has the window: it stays on the button.
        g.target(&host, &frame, &model, false)?;
        assert_eq!(goal(&g), dropped);
        // Refused: back to its cell.
        g.release();
        g.target(&host, &frame, &model, false)?;
        assert_eq!(goal(&g), cell);
        // Moved: the list loses it, and it fades where it stands.
        g.drop_in(&app, [600, 16, 94, 76], host.scale());
        model.sources.remove(0);
        let frame = layout::frame(&ui, &model, None)?;
        g.target(&host, &frame, &model, false)?;
        let p = &g.0[&(app.id, app.pid)];
        assert!(p.leaving && p.goal[4] == 0. && p.goal[..4] == dropped[..4]);
        Ok(())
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
