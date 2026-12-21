use super::*;
use glass_core::dock::Fixed;
use glass_ui::{Curve, Done, Transform};
use std::time::Instant;

/// V1 Dock.Frame: raised cosine over 3.5 resting slots. Accumulate the actual
/// extra widths, including at either end where the wave is asymmetric.
pub(super) const GROW: f32 = 0.32;
fn wave(factors: &mut Vec<f32>, centers: &[f32], pointer: Option<f32>, pitch: f32) -> (f32, f32) {
    factors.clear();
    let mut extra = 0.;
    let mut peak = 0f32;
    for &center in centers {
        let growth = pointer.map_or(0., |p| {
            let d = (center - p).abs() / pitch;
            if d >= 3.5 {
                0.
            } else {
                GROW * 0.5 * (1. + (d * std::f32::consts::PI / 3.5).cos())
            }
        });
        factors.push(1. + growth);
        extra += growth * pitch;
        peak = peak.max(growth);
    }
    (extra, peak)
}
/// Match the animated slot boundaries, including the raised top and both
/// overhanging ends. The wave itself always uses resting centres to avoid feedback.
fn wave_hits(
    areas: &mut [(usize, [u32; 4])],
    factors: &[f32],
    start: f32,
    pitch: f32,
    size: f32,
    peak: f32,
    edge: Edge,
) -> bool {
    let mut changed = false;
    let rise = (peak * size).ceil() as u32;
    let cross = if edge == Edge::Left {
        0
    } else {
        size as u32 + 12 - rise
    };
    let depth = size as u32 + 18 + rise;
    let mut pos = start;
    for ((_, area), factor) in areas.iter_mut().zip(factors) {
        let begin = pos.round() as u32;
        pos += pitch * factor;
        let width = pos.round() as u32 - begin;
        let next = if edge == Edge::Bottom {
            [begin, cross, width, depth]
        } else {
            [cross, begin, depth, width]
        };
        changed |= *area != next;
        *area = next;
    }
    changed
}
/// One launch cycle (900 ms): (ms from the cycle start, height in icon sizes). Up legs
/// decelerate, down legs accelerate into the dock, the small second hop is the landing bounce.
const HOPS: [(f32, f32); 5] = [
    (230., 0.5),
    (420., 0.),
    (560., 0.16),
    (680., 0.),
    (900., 0.),
];
/// macOS keeps bouncing while the app starts; stop anyway after 5 s.
const LIMIT: Duration = Duration::from_secs(5);
/// One cycle as `Transform::hop` keys on the art layer's own offset: `rest` plus `dir` (unit,
/// away from the screen edge) times the hop height in physical pixels.
fn hop_keys(rest: [f32; 2], dir: [f32; 2], px: f32) -> [([f32; 2], f32); 5] {
    HOPS.map(|(ms, h)| ([rest[0] + dir[0] * h * px, rest[1] + dir[1] * h * px], ms))
}
struct Launch {
    id: usize,
    start: Instant,
    stop: bool,
    cycles: u32,
    rest: [f32; 2],
    art: Option<Transform>,
    /// The running cycle; the next one starts only when the compositor says it landed.
    done: Option<Done>,
}
fn away(edge: Edge) -> [f32; 2] {
    match edge {
        Edge::Bottom => [0., -1.],
        Edge::Left => [1., 0.],
        Edge::Right => [-1., 0.],
    }
}
/// A pin change made by dragging a tile, saved by the worker that owns the model.
pub(super) enum Edit {
    /// Put `key` right after `after` in the pins (None: first).
    Move(Key, Option<Key>),
    /// An open app dragged into the pins: keep it, right after `after` (None: first).
    Pin(Key, Option<Key>),
    /// Dragged off the Dock: no longer kept there.
    Unpin(Key),
}
/// Index for `Model::move_pin`: right after `after` once `key` is out of `pins`.
pub(super) fn index_after(pins: &[Key], key: &Key, after: Option<&Key>) -> usize {
    after
        .and_then(|a| pins.iter().filter(|k| *k != key).position(|k| k == a))
        .map_or(0, |i| i + 1)
}
fn tail(key: &Key) -> bool {
    matches!(
        key,
        Key::Fixed(Fixed::Downloads | Fixed::Control | Fixed::Trash)
    )
}
/// Tiles that can be dragged: the pins (Mission and Games ride after Apps, the rest are fixed).
pub(super) fn movable(slot: &Slot) -> bool {
    slot.item.pinned
        && matches!(
            slot.item.key,
            Key::App(_) | Key::Folder(_) | Key::Fixed(Fixed::Apps)
        )
}
/// Tiles that can be picked up: the pins, and open apps (dropped among the pins they
/// are kept there, V1).
fn draggable(slot: &Slot) -> bool {
    movable(slot) || (!slot.item.pinned && matches!(slot.item.key, Key::App(_)))
}
/// The pinned part of the dock, where a dragged tile can land (V1: before the first line).
fn region(slots: &[Slot]) -> usize {
    slots
        .iter()
        .take_while(|s| s.item.pinned && !tail(&s.item.key))
        .count()
}
/// Where a dragged tile lands among the first `region` slots: after every other tile
/// whose resting centre the pointer has passed (V1 `Drag`).
fn landing(along: f32, centers: &[f32], from: usize, region: usize) -> usize {
    centers[..region]
        .iter()
        .enumerate()
        .filter(|(i, c)| *i != from && **c < along)
        .count()
}
/// Slots a tile steps aside while another one is dragged from `from` to `to`.
fn aside(i: usize, from: usize, to: usize) -> f32 {
    if from < to && i > from && i <= to {
        -1.
    } else if to < from && i >= to && i < from {
        1.
    } else {
        0.
    }
}
/// A tile being dragged along the dock (pinned part only, like V1).
pub(super) struct Drag {
    id: usize,
    from: usize,
    to: usize,
    /// Pulled well away from the dock: let go and it leaves the Dock (V1 `OffDock`).
    off: bool,
    faded: bool,
}
// V1 advances all slots from the same display time. A reversal blends
// from the last visible sample rather than starting a new set of springs.
pub(super) fn follow_gain(dt: f32, speed: f32) -> f32 {
    1. - (-25. * speed * dt.clamp(0., 0.05)).exp()
}
pub(super) fn follow(value: &mut f32, goal: f32, gain: f32, moving: &mut bool) {
    *value += (goal - *value) * gain;
    if (goal - *value).abs() < 0.0005 {
        *value = goal;
    } else {
        *moving = true;
    }
}
// Closed-form critically damped spring. A new pointer sample changes only
// the goal. Velocity survives a reversal, unlike a position-only lerp.
// Integrate the path between input samples, so a slow frame doesn't apply
// its final pointer position to the whole interval.
#[derive(Default)]
struct Follow {
    velocity: f32,
    target: Option<f32>,
}
impl Follow {
    fn advance(&mut self, value: &mut f32, goal: f32, dt: f32, speed: f32, moving: &mut bool) {
        let dt = dt.clamp(0.0001, 1. / 30.);
        let omega = 52. * speed;
        let prev = self.target.replace(goal).unwrap_or(*value);
        let slope = (goal - prev) / dt;
        let shift = 2. * slope / omega;
        let x = *value - prev + shift;
        let k = self.velocity - slope + omega * x;
        let decay = (-omega * dt).exp();
        *value = goal - shift + (x + k * dt) * decay;
        self.velocity = slope + (self.velocity - slope - omega * k * dt) * decay;
        if (*value - goal).abs() < 0.0005 && self.velocity.abs() < 0.025 {
            *value = goal;
            self.velocity = 0.;
        } else {
            *moving = true;
        }
    }
}
#[derive(Default)]
struct Pose {
    drag_lift: f32,
    growth: f32,
    press: f32,
    step: f32,
}
// Use one composition commit for the sampled plate, tiles and markers.
// Per-property animations would each lag by a different amount on reversal.
fn pose(host: &Host, id: usize, xy: [f32; 2], size: [f32; 2]) -> Result<()> {
    let layer = host.layer(id)?;
    let mut offset = layer.Offset()?;
    if (offset.X, offset.Y) != (xy[0], xy[1]) {
        offset.X = xy[0];
        offset.Y = xy[1];
        layer.SetOffset(offset)?;
    }
    let mut scale = layer.Scale()?;
    if (scale.X, scale.Y) != (size[0], size[1]) {
        scale.X = size[0];
        scale.Y = size[1];
        layer.SetScale(scale)?;
    }
    Ok(())
}
type SlotGeometry = ([i32; 2], u32);
#[derive(Default)]
pub(super) struct MotionState {
    pub(super) frame: Option<Instant>,
    geometry: Option<(Edge, SlotGeometry)>,
    factors: Vec<f32>,
    // A single travelling peak. Independently chasing each tile's size makes
    // the rim dip on fast sweeps, even when the pointer stays inside.
    crest: Option<f32>,
    travel: Follow,
    lift: Follow,
    strength: f32,
    tiles: HashMap<usize, Pose>,
    /// Dividers ride between their two neighbours as they spread (slot id -> transform).
    dividers: Vec<usize>,
    /// Running apps' dots move with their icon (slot id -> transform).
    dots: Vec<usize>,
    pub hover: Option<usize>,
    pub pressed: Option<usize>,
    /// Fixture pointer (DIP along the dock) in place of the real one.
    pub sweep: Option<f32>,
    /// Tiles bouncing now; two apps can launch at once.
    launch: Vec<Launch>,
    drag: Option<Drag>,
    last: Option<(Option<i32>, Option<usize>)>,
}
impl MotionState {
    pub fn bind(
        &mut self,
        host: &Host,
        slots: &[Slot],
        edge: Edge,
        extent: SlotGeometry,
    ) -> Result<()> {
        self.tiles.retain(|id, _| slots.iter().any(|s| s.id == *id));
        self.launch.retain(|l| slots.iter().any(|s| s.id == l.id));
        for l in &mut self.launch {
            // The window showed: finish this cycle's hops, then land.
            l.stop |= slots.iter().any(|s| s.id == l.id && s.item.running());
        }
        let pivot = match edge {
            Edge::Bottom => [0.5, 1.],
            Edge::Left => [0., 0.5],
            Edge::Right => [1., 0.5],
        };
        let resize = self.geometry != Some((edge, extent));
        if resize {
            self.crest = None;
            self.travel = Follow::default();
            self.lift = Follow::default();
            self.last = None;
        }
        self.hover = self.hover.filter(|id| self.tiles.contains_key(id));
        self.pressed = self.pressed.filter(|id| self.tiles.contains_key(id));
        // Reconciliation may replace a layer at identical dimensions.
        host.anchored(draw::PLATE, pivot)?;
        self.geometry = Some((edge, extent));
        self.dots.clear();
        self.dividers.clear();
        for slot in slots {
            {
                host.anchored(slot.id + 2, pivot)?;
            }
            self.tiles.entry(slot.id).or_default();
            if host.layer(draw::DOT + slot.id).is_ok() {
                self.dots.push(slot.id);
            }
            if host.layer(2 * draw::SEPARATOR + slot.id).is_ok() {
                self.dividers.push(slot.id);
            }
        }
        self.last = None;
        Ok(())
    }
    /// A running app asks for attention: one cycle of hops, then land.
    pub fn attention(&mut self, id: usize) {
        self.start(id);
        if let Some(l) = self.launch.iter_mut().find(|l| l.id == id) {
            l.stop = true
        }
    }
    /// Bounce a launching tile until its window shows (`bind` sees it running).
    pub fn start(&mut self, id: usize) {
        if !self.launch.iter().any(|l| l.id == id) {
            self.launch.push(Launch {
                id,
                start: Instant::now(),
                stop: false,
                cycles: 0,
                rest: [0.; 2],
                art: None,
                done: None,
            });
        }
    }
}
impl Scene<'_> {
    /// Each bouncing tile runs whole 900 ms cycles on the compositor (`Transform::hop`):
    /// the next cycle starts when the last one has landed, never mid-air.
    fn bounce(&mut self, motion: Motion, edge: Edge) -> Result<Duration> {
        let mut launches = std::mem::take(&mut self.fx.launch);
        let mut wait = Duration::from_secs(86400);
        // Art rides inside a scaled tile. Reserve 9 DIP of rim, including
        // the 1.32x parent magnification and rounding, even on a side Dock.
        let px = self.size.min(10.) * self.host.scale();
        launches.retain_mut(|l| {
            if let Some(done) = l.done.as_ref().filter(|d| !d.finished()) {
                wait = wait.min(done.left());
                return true;
            }
            // Battery-simple and reduce motion: one cycle, no loop.
            if l.cycles > 0 && (l.stop || l.start.elapsed() >= LIMIT || !motion.live) {
                return false;
            }
            let art = l.id + 4;
            if l.art.is_none() {
                let (Ok(layer), Ok(t)) = (self.host.layer(art), self.host.anchored(art, [0.5, 1.]))
                else {
                    return false;
                };
                let o = layer.Offset().unwrap_or_default();
                l.rest = [o.X, o.Y];
                l.art = Some(t);
            }
            let keys = hop_keys(l.rest, away(edge), px);
            let Some(t) = l.art.as_mut() else {
                return false;
            };
            match self.host.batched(|_| t.hop(&keys, motion)) {
                Ok(done) => {
                    wait = wait.min(done.left());
                    l.done = Some(done);
                    l.cycles += 1;
                    true
                }
                Err(_) => false,
            }
        });
        self.fx.launch = launches;
        Ok(wait)
    }
    /// The pointer moved with a tile held (`Event::Drag`, physical px from the press).
    pub fn drag(&mut self, id: usize, [dx, dy]: [i32; 2], edge: Edge) {
        let Some(from) = self.keys.iter().position(|k| *k == id) else {
            return;
        };
        let region = region(&self.slots);
        let pinned = self.slots[from].item.pinned;
        if !draggable(&self.slots[from]) || (pinned && (from >= region || region < 2)) {
            return;
        }
        let vertical = edge != Edge::Bottom;
        let scale = self.host.scale();
        // V1 picks the tile up after 8 DIP along the dock.
        if self.fx.drag.is_none() && (if vertical { dy } else { dx }).abs() as f32 / scale < 8. {
            return;
        }
        let out = match edge {
            Edge::Bottom => -dy,
            Edge::Left => dx,
            Edge::Right => -dx,
        } as f32
            / scale;
        let along = self
            .fx
            .sweep
            .unwrap_or(self.input.position()[usize::from(vertical)]);
        self.fx.drag = Some(Drag {
            id,
            from,
            to: landing(along, &self.centers, from, region),
            off: matches!(self.slots[from].item.key, Key::App(_))
                && out > (self.size + 18.) / 2. + 40.,
            faded: self.fx.drag.as_ref().is_some_and(|d| d.faded),
        });
    }
    pub fn cancel_drag(&mut self, motion: Motion) {
        if let Some(d) = self.fx.drag.take() {
            self.fx.last = None;
            if d.faded {
                let _ = self
                    .host
                    .ease(d.id + 2, "Opacity", 1., 120., Curve::Out, motion);
            }
        }
    }
    pub fn release_tile(&mut self, id: usize, motion: Motion) -> Option<(Vec<Slot>, Edit)> {
        if self
            .fx
            .drag
            .as_ref()
            .is_some_and(|d| d.id != id || self.keys.get(d.from) != Some(&id))
        {
            self.cancel_drag(motion);
            return None;
        }
        self.drop_tile(motion)
    }
    /// Let go of a dragged tile: the dock's new order and the pin change to save.
    pub fn drop_tile(&mut self, motion: Motion) -> Option<(Vec<Slot>, Edit)> {
        let d = self.fx.drag.take()?;
        self.fx.last = None;
        let mut slots = self.slots.clone();
        let mut slot = slots.remove(d.from);
        let key = slot.item.key.clone();
        if d.faded && (!d.off || !slot.item.windows.is_empty()) {
            let _ = self
                .host
                .ease(d.id + 2, "Opacity", 1., 120., Curve::Out, motion);
        }
        if !slot.item.pinned {
            // An open app pulled away stays where it was; anywhere else it lands among
            // the pins and is kept there (V1: whatever is before the line is pinned).
            if d.off {
                return None;
            }
            slot.item.pinned = true;
            slots.insert(d.to, slot);
            let after = slots[..d.to]
                .iter()
                .rev()
                .find(|s| movable(s))
                .map(|s| s.item.key.clone());
            return Some((slots, Edit::Pin(key, after)));
        }
        if d.off {
            // An open app moves to the open part; a closed one leaves (V1 `Drop`).
            if !slot.item.windows.is_empty() {
                slot.item.pinned = false;
                let end = slots
                    .iter()
                    .position(|s| tail(&s.item.key))
                    .unwrap_or(slots.len());
                slots.insert(end, slot);
            }
            return Some((slots, Edit::Unpin(key)));
        }
        if d.to == d.from {
            return None;
        }
        slots.insert(d.to, slot);
        let after = slots[..d.to]
            .iter()
            .rev()
            .find(|s| movable(s))
            .map(|s| s.item.key.clone());
        Some((slots, Edit::Move(key, after)))
    }
    pub fn tick(&mut self, spring: Motion, magnify: bool, edge: Edge) -> Result<Duration> {
        let idle = Duration::from_secs(86400);
        let still = spring.instant || spring.fade;
        let wait = if still {
            for mut l in std::mem::take(&mut self.fx.launch) {
                if let Some(t) = &mut l.art {
                    t.hop(&[(l.rest, 1.)], spring)?;
                }
            }
            idle
        } else {
            self.bounce(spring, edge)?
        };
        let vertical = edge != Edge::Bottom;
        // Follow the pointer itself, not the tile under it (macOS magnification).
        let pointer = self.fx.sweep.or_else(|| {
            self.fx
                .hover
                .filter(|_| magnify && !still)
                .map(|_| self.input.position()[usize::from(vertical)])
        });
        let target = (pointer.map(|p| (p * 4.).round() as i32), self.fx.pressed);
        let drag = self.fx.drag.as_ref().map(|d| (d.from, d.to));
        if drag.is_none() && self.fx.last == Some(target) {
            return Ok(wait);
        }
        let now = Instant::now();
        let dt = self
            .fx
            .frame
            .map_or(1. / 120., |t| now.duration_since(t).as_secs_f32());
        let speed = if spring.preset == Preset::Gentle {
            spring.speed * 0.75
        } else {
            spring.speed
        };
        let gain = if still { 1. } else { follow_gain(dt, speed) };
        let mut moving = false;
        let along = self
            .fx
            .sweep
            .unwrap_or(self.input.position()[usize::from(vertical)]);
        let strength = if pointer.is_some() { 1. } else { 0. };
        if still {
            self.fx.strength = strength;
            self.fx.crest = pointer;
            self.fx.travel = Follow::default();
            self.fx.lift = Follow::default();
        } else {
            self.fx
                .lift
                .advance(&mut self.fx.strength, strength, dt, speed, &mut moving);
            self.fx.strength = self.fx.strength.clamp(0., 1.);
            if let Some(x) = pointer {
                let crest = self.fx.crest.get_or_insert(x);
                let mut position = *crest / self.pitch;
                self.fx
                    .travel
                    .advance(&mut position, x / self.pitch, dt, speed, &mut moving);
                *crest = position * self.pitch;
            } else {
                self.fx.travel = Follow::default();
                if self.fx.strength == 0. {
                    self.fx.crest = None;
                }
            }
        }
        wave(
            &mut self.fx.factors,
            &self.centers,
            self.fx.crest,
            self.pitch,
        );
        let mut extra = 0.;
        // The continuous wave's peak is between slots during a crossing.
        // Measuring only the highest sampled tile made the rim pulse per icon.
        let mut peak = self.fx.strength * GROW;
        for (i, (id, factor)) in self.keys.iter().zip(&mut self.fx.factors).enumerate() {
            let slot = self.fx.tiles.get_mut(id).ok_or("dock pose")?;
            let held = drag.is_some_and(|(from, _)| from == i);
            let growth = (*factor - 1.) * self.fx.strength;
            follow(
                &mut slot.drag_lift,
                if held && !still { 0.08 } else { 0. },
                gain,
                &mut moving,
            );
            slot.growth = growth.max(slot.drag_lift);
            let pressed = if !still && self.fx.pressed == Some(*id) && drag.is_none() {
                1.
            } else {
                0.
            };
            follow(&mut slot.press, pressed, gain, &mut moving);
            let step = if held {
                (along - self.centers[i]) / self.pitch
            } else {
                drag.map_or(0., |(from, to)| aside(i, from, to))
            };
            follow(
                &mut slot.step,
                step,
                if held { 1. } else { gain },
                &mut moving,
            );
            *factor = 1. + slot.growth;
            extra += slot.growth * self.pitch;
            peak = peak.max(slot.growth);
        }
        let length = self.pitch * self.keys.len() as f32 + 2. * draw::PAD as f32;
        // Grow outwards just enough to keep the magnified art inside the rim.
        let mut scale = [
            1. + extra / length,
            1. + peak * self.size / (self.size + 18.),
        ];
        if vertical {
            scale.reverse();
        }
        pose(&self.host, draw::PLATE, [0.; 2], scale)?;
        let mut cursor = -extra / 2.;
        if let Some(first) = self.centers.first()
            && wave_hits(
                &mut self.areas,
                &self.fx.factors,
                first - self.pitch / 2. + cursor,
                self.pitch,
                self.size,
                peak,
                edge,
            )
        {
            self.host.regions(&self.areas)?;
        }
        let mut previous = 0.;
        // bind() stores these sparse layers in slot order. Walk each once,
        // even when every running app has a dot.
        let mut dots = self.fx.dots.iter().copied().peekable();
        let mut dividers = self.fx.dividers.iter().copied().peekable();
        for (i, id) in self.keys.iter().enumerate() {
            let slot = &self.fx.tiles[id];
            let factor = self.fx.factors[i];
            let growth = slot.growth * self.pitch;
            let mut side = cursor + growth / 2. + slot.step * self.pitch;
            cursor += growth;
            if dividers.next_if(|d| d == id).is_some() {
                let line = (previous + side) / 2. * self.host.scale();
                pose(
                    &self.host,
                    2 * draw::SEPARATOR + id,
                    if vertical { [0., line] } else { [line, 0.] },
                    [1.; 2],
                )?;
            }
            previous = side;
            if drag.is_some_and(|(from, _)| from == i) {
                side = along - self.centers[i];
            }
            // A reorder may move a magnified tile past the last slot. Only
            // an intentional pull-away (unpin) may cross the glass end cap.
            if !self.fx.drag.as_ref().is_some_and(|d| d.off && d.from == i) {
                let middle = self.centers[0] + (self.keys.len() - 1) as f32 * self.pitch * 0.5;
                let range =
                    ((length + extra - self.pitch * factor) * 0.5 - draw::PAD as f32).max(0.);
                let center = middle - self.centers[i];
                side = side.clamp(center - range, center + range);
            }
            let mut size = if self.slots[i].item.key == Key::Fixed(Fixed::Trash) {
                [
                    factor * (1. + 0.06 * slot.press),
                    factor * (1. - 0.14 * slot.press),
                ]
            } else {
                [factor * (1. - 0.08 * slot.press); 2]
            };
            if vertical {
                size.reverse();
            }
            let xy = if vertical { [0., side] } else { [side, 0.] };
            let xy = xy.map(|v| v * self.host.scale());
            pose(&self.host, id + 2, xy, size)?;
            if dots.next_if(|d| d == id).is_some() {
                pose(&self.host, draw::DOT + id, xy, [1.; 2])?;
            }
        }
        if let Some(d) = self.fx.drag.as_mut()
            && d.off != d.faded
        {
            d.faded = d.off;
            // Pulled off the dock: it fades to say "let go and it goes".
            let to = if d.off { 0.35 } else { 1. };
            self.host
                .ease(d.id + 2, "Opacity", to, 120., Curve::Out, spring)?;
        }
        self.fx.last = (!moving).then_some(target);
        self.fx.frame = moving.then_some(now);
        // The live loop paces active follow frames on DWM, like the sweep.
        Ok(wait)
    }
}
#[test]
fn follow_keeps_v1_timing_across_refresh_rates_and_reversals() {
    for hz in [60, 120] {
        let gain = follow_gain(1. / hz as f32, 1.);
        let mut v = 0.;
        let mut moving = false;
        for _ in 0..hz / 10 {
            follow(&mut v, GROW, gain, &mut moving);
        }
        assert!((v - GROW * (1. - (-2.5f32).exp())).abs() < 0.001);
        let before = v;
        follow(&mut v, 0., gain, &mut moving);
        assert!(v > 0. && v < before);
        follow(&mut v, GROW, gain, &mut moving);
        assert!(v > 0. && v < GROW);
    }
}
#[test]
fn magnified_areas_cover_end_icons_and_return_to_rest() {
    for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
        let mut areas = [(1, [0; 4]), (2, [0; 4]), (3, [0; 4])];
        let mut factors = Vec::new();
        for pointer in [Some(97.), Some(213.), Some(155.), None] {
            let (extra, peak) = wave(&mut factors, &[97., 155., 213.], pointer, 58.);
            let start = 68. - extra / 2.;
            assert!(wave_hits(&mut areas, &factors, start, 58., 48., peak, edge));
            assert!(!wave_hits(
                &mut areas, &factors, start, 58., 48., peak, edge
            ));
            let along = usize::from(edge != Edge::Bottom);
            let cross = 1 - along;
            for pair in areas.windows(2) {
                assert_eq!(pair[0].1[along] + pair[0].1[along + 2], pair[1].1[along]);
            }
            let first = areas[0].1;
            let last = areas[2].1;
            if pointer.is_some() {
                assert!(first[along] < 68 && last[along] + last[along + 2] > 242);
                assert_eq!(first[cross + 2], 82);
            } else {
                assert_eq!((first[along], last[along], first[cross + 2]), (68, 184, 66));
            }
            assert_eq!(
                first[cross],
                if edge == Edge::Left {
                    0
                } else {
                    126 - first[cross + 2]
                }
            );
        }
    }
}
#[test]
fn centered_wave_grows_and_returns_to_rest() {
    let mut factors = Vec::new();
    for pitch in [36., 58., 82.] {
        let centers: Vec<_> = (0..12).map(|i| i as f32 * pitch).collect();
        let (middle, peak) = wave(&mut factors, &centers, Some(centers[6]), pitch);
        assert_eq!(peak, GROW);
        assert!((factors[6] - 1.32).abs() < 1e-6);
        assert_eq!(factors[2], 1.);
        assert!(factors[3] > 1. && factors[3] == factors[9]);
        assert!((middle - 1.12 * pitch).abs() < 0.001);
        for i in -32..=208 {
            let (extra, _) = wave(&mut factors, &centers, Some(i as f32 * pitch / 16.), pitch);
            assert!(extra <= 1.2 * pitch);
            let sum = factors.iter().map(|f| (f - 1.) * pitch).sum::<f32>();
            assert!((sum - extra).abs() < 0.001);
        }
        let (end, _) = wave(&mut factors, &centers, Some(0.), pitch);
        assert!(end < middle && end > middle / 2.);
        assert_eq!(wave(&mut factors, &centers, None, pitch), (0., 0.));
        assert!(factors.iter().all(|f| *f == 1.));
    }
}
#[test]
fn launch_hops_land_and_decay() {
    let keys = hop_keys([10., 50.], away(Edge::Bottom), 48.);
    // Valid `Transform::hop` keys: rising times, one cycle, ends exactly at rest.
    assert!(keys.len() <= 16 && keys.windows(2).all(|w| w[1].1 > w[0].1));
    assert!(keys.iter().all(|(_, ms)| (1. ..=10_000.).contains(ms)));
    assert_eq!(keys[keys.len() - 1], ([10., 50.], 900.));
    // Up means away from the bottom edge; the landing hop is lower than the first.
    assert_eq!(keys[0].0, [10., 50. - 24.]);
    let peaks: Vec<f32> = keys
        .iter()
        .map(|k| 50. - k.0[1])
        .filter(|h| *h > 0.)
        .collect();
    assert!(peaks.len() == 2 && peaks[1] < peaks[0]);
    assert_eq!(hop_keys([0., 0.], away(Edge::Left), 10.)[0].0, [5., 0.]);
}
#[test]
fn reorder_landing_and_pins() {
    let centers = [10., 20., 30., 40., 50.];
    // Dragging the second tile: it lands after each tile whose centre it passed.
    assert_eq!(landing(5., &centers, 1, 4), 0);
    assert_eq!(landing(25., &centers, 1, 4), 1);
    assert_eq!(landing(36., &centers, 1, 4), 2);
    // Past the pinned part it stays at the end of it.
    assert_eq!(landing(99., &centers, 1, 4), 3);
    // Neighbours step aside towards the gap the held tile left.
    assert_eq!(
        (1..4).map(|i| aside(i, 0, 2)).collect::<Vec<_>>(),
        [-1., -1., 0.]
    );
    assert_eq!(
        (0..4).map(|i| aside(i, 3, 1)).collect::<Vec<_>>(),
        [0., 1., 1., 0.]
    );
    assert_eq!(aside(2, 2, 2), 0.);
    let app = |s: &str| Key::App(Identity::Exe(s.into()));
    let pins = [app("a"), Key::Fixed(Fixed::Apps), app("b"), app("c")];
    assert_eq!(index_after(&pins, &app("c"), None), 0);
    assert_eq!(index_after(&pins, &app("a"), Some(&app("b"))), 2);
    assert_eq!(
        index_after(&pins, &app("c"), Some(&Key::Fixed(Fixed::Apps))),
        2
    );
    // A neighbour that is no longer pinned: first.
    assert_eq!(index_after(&pins, &app("a"), Some(&app("z"))), 0);
}

#[test]
fn swept_peak_carries_velocity_across_a_reversal() {
    for hz in [60, 96, 120] {
        let dt = 1. / hz as f32;
        let mut spring = Follow::default();
        let mut x = 0.;
        let mut moving = false;
        spring.advance(&mut x, 0., dt, 1., &mut moving);
        for i in 1..=hz / 2 {
            spring.advance(&mut x, 12. * i as f32 * dt, dt, 1., &mut moving);
        }
        assert!((x - (6. - 24. / 52.)).abs() < 0.001);
        let turn = x;
        spring.advance(&mut x, 6. - 12. * dt, dt, 1., &mut moving);
        assert!(x > turn && x - turn <= 12. * dt);
        for i in 2..=hz / 2 {
            spring.advance(&mut x, 6. - 12. * i as f32 * dt, dt, 1., &mut moving);
            assert!((0.0..=6.).contains(&x));
        }
        for _ in 0..hz / 2 {
            moving = false;
            spring.advance(&mut x, 0., dt, 1., &mut moving);
        }
        assert!(!moving && x == 0.);
    }
}
