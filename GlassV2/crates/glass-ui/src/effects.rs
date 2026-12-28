//! Event-triggered transitions. Sampled loops run entirely in the compositor.
use crate::{Curve, Host, Motion, Node, Paint, Transform, motion::constant, native::locate};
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
    /// `Blink`'s times as a solid layer that grows up from its bottom edge and sinks again,
    /// never see-through (a second colour over a music bar). Stopped, the layer is whole.
    Grow,
    /// A gentle up-and-down bob of ±2 DIP (download arrow). It moves the layer's
    /// "Shift" translation, so layout and FLIP keep its offset.
    Bob,
    /// One soft dim to 0.55 over 1.4 s, then 3 s at rest (the privacy dots, V1).
    Breathe,
    /// To and fro along its track (a bar with no known end): 0.75 of its own width to each
    /// side of where layout put it, so a segment of 40% of the track, centred, never leaves
    /// it. It moves "Shift", like `Bob`.
    Slide,
}
/// The axis `Host::turn` turns about: `Y` like a card, `X` like a flip clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Axis {
    X,
    Y,
}
/// The matrix of `Host::tilt` and `Host::turn`, about the layer's centre: turn about
/// X, then Y, then an eye 3 widths away. "Shift" is inside, so `appear` and `arrive`
/// still move the layer. Positive X angles bring the bottom edge nearer, positive
/// Y angles the left edge. At rest it is exactly the shift alone.
const LEAN: &windows::core::HSTRING = h!(
    "Matrix4x4.CreateFromTranslation(Vector3(-this.Target.Size.X/2, -this.Target.Size.Y/2, 0)) \
     * Matrix4x4.CreateFromAxisAngle(Vector3(1,0,0), p.RX + p.TX) \
     * Matrix4x4.CreateFromAxisAngle(Vector3(0,1,0), p.RY + p.TY) \
     * Matrix4x4(1,0,0,0, 0,1,0,0, 0,0,1,-1/(3*this.Target.Size.X), 0,0,0,1) \
     * Matrix4x4.CreateFromTranslation(Vector3(this.Target.Size.X/2 + p.Shift.X, this.Target.Size.Y/2 + p.Shift.Y, p.Shift.Z))"
);
const TURN_MS: f32 = 350.;
/// Put `LEAN` on a layer once and hand back its angles.
fn lean_props(v: &ContainerVisual) -> Result<windows::UI::Composition::CompositionPropertySet> {
    let props = v.Properties()?;
    let mut angle = 0.;
    if props.TryGetScalar(h!("RX"), &mut angle)?
        != windows::UI::Composition::CompositionGetValueStatus::Succeeded
    {
        shift(v)?;
        for key in [h!("RX"), h!("RY"), h!("TX"), h!("TY")] {
            props.InsertScalar(key, 0.)?;
        }
        let matrix = v
            .Compositor()?
            .CreateExpressionAnimationWithExpression(LEAN)?;
        matrix.SetReferenceParameter(h!("p"), &props)?;
        v.StartAnimation(h!("TransformMatrix"), &matrix)?;
    }
    Ok(props)
}
const RIPPLE: f32 = 0.7;
const BREATH: f32 = 1.4;
const REST: f32 = 3.;
impl Loop {
    /// Spec period in seconds; `Host::cycle` takes the surface's own.
    pub fn period(self) -> f32 {
        match self {
            Self::Height | Self::Blink | Self::Grow => 1.,
            Self::Pulse => 1.6,
            Self::Ripple | Self::Bob | Self::Slide => 1.2,
            Self::Sweep | Self::Wobble => 2.,
            Self::Breathe => BREATH + REST,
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
    pivot: Option<[f32; 2]>,
) -> Result<TimeSpan> {
    let c = v.Compositor()?;
    let still = motion.fade;
    // (Reduce motion: the caller passes only the wait for what is leaving, never a stagger.)
    let delay = a.delay.max(0.);
    let ms = if still { 150. } else { a.ms };
    let total = time(delay + ms, motion);
    let hold = delay / (delay + ms);
    let ease = a.curve.easing(&c)?;
    let current = from_current || out;
    let fade = c.CreateScalarKeyFrameAnimation()?;
    if current {
        // A drop going back stays whole until it has arrived (`Node::leaving_about`).
        let whole = if out && pivot.is_some() && !still {
            hold + (1. - hold) * 0.6
        } else {
            hold
        };
        if whole > 0. {
            fade.InsertExpressionKeyFrame(whole, h!("this.StartingValue"))?;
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
        let [x, y] = pivot.unwrap_or([0.5, 0.5]);
        v.SetCenterPoint(Vector3::new(size.X * x, size.Y * y, 0.))?;
        let small = Vector3::new(a.scale, a.scale, 1.);
        let (from, to) = if out { (one, small) } else { (small, one) };
        vectors(&v.cast()?, h!("Scale"), from, to)?;
    }
    Ok(total)
}
/// Shares of a `Host::leave`: the words are gone by the first, the glass starts at the second.
const WORDS_GONE: f32 = 0.5;
const GLASS_WAITS: f32 = 1. / 3.;
/// The layers inside `node` that carry words. A child with a material (or the plate's shadow)
/// is glass, and its own children are the words; a clear frame round one glass child is that
/// glass; every other child is words. A layer that is the plate itself carries only words
/// (all but its shadow). None: no glass
/// here (switched off), so there is nothing to see through.
fn words(node: &Node) -> Option<Vec<usize>> {
    let glass = |n: &Node| n.material.is_some();
    // The layer is the plate itself: whatever it carries is words.
    if glass(node) {
        return Some(
            (node.children.iter())
                .filter(|c| !matches!(c.paint, Paint::Shadow { .. }))
                .map(|c| c.id(0))
                .collect(),
        );
    }
    if !(node.children.iter()).any(|c| glass(c) || c.children.iter().any(glass)) {
        return None;
    }
    let mut out = Vec::new();
    for c in &node.children {
        let c = match &c.children[..] {
            [plate] if !glass(c) && glass(plate) => plate,
            _ => c,
        };
        if glass(c) || matches!(c.paint, Paint::Shadow { .. }) {
            out.extend(c.children.iter().map(|w| w.id(0)));
        } else {
            out.push(c.id(0));
        }
    }
    Some(out)
}
/// The words and the page behind them are never both half there.
#[test]
fn closing_words_are_gone_before_the_page_shows_through() {
    for ms in 1..=1000 {
        let t = ms as f32 / 1000.;
        let words = 1. - Curve::Leave.at((t / WORDS_GONE).clamp(0., 1.));
        let page = Curve::Leave.at(((t - GLASS_WAITS) / (1. - GLASS_WAITS)).clamp(0., 1.));
        assert!(words.min(page) < 0.1, "{t}: {words} {page}");
    }
}
/// A clear frame round a plate (room for its rim) is glass: the rows are the words.
#[test]
fn a_frame_round_a_plate_is_not_a_word() -> Result<()> {
    let leaf = |key| Ok::<_, windows::core::Error>(Node::leaf(10, 10, Paint::Empty)?.keyed(key));
    let plate = leaf(3)?
        .material(crate::Material::default())
        .with_children(vec![(0, 0, leaf(4)?)])?;
    let frame = leaf(2)?.with_children(vec![(0, 0, plate)])?;
    let body = leaf(1)?.with_children(vec![(0, 0, frame), (0, 0, leaf(5)?)])?;
    assert_eq!(words(&body), Some(vec![4, 5]));
    Ok(())
}
/// `roll_from` starts where it is told, the same way each time, and `clip_to_layer` shows a
/// layer only where its sibling is.
#[test]
fn a_roll_from_repeats_and_a_clip_follows_its_cover() -> Result<()> {
    use crate::{Kind, Node, Paint};
    let ui = crate::Ui::new_proof()?;
    let white = |w| {
        let paint = Paint::Rect {
            argb: u32::MAX,
            radius: 0.,
            border: None,
        };
        Node::leaf(w, 40, paint)
    };
    let tree = Node::leaf(260, 200, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![
            (50, 50, white(40)?.keyed(2)),
            (80, 120, Node::leaf(40, 40, Paint::Empty)?.keyed(3)),
            (30, 120, white(200)?.keyed(4)),
        ])?;
    let host = ui.host(Kind::Bar, &tree, 100, false)?;
    let mut shot = Shot::new(&host)?;
    shot.run(&host, 150)?;
    assert_eq!(shot.width(140.), 200);
    host.clip_to_layer(99, 3)?;
    host.clip_to_layer(4, 3)?;
    shot.run(&host, 150)?;
    assert_eq!(shot.width(140.), 40);
    assert!(shot.at(100., 140.)[3] > 128);
    let left = |shot: &Shot| (0..shot.w).find(|&x| shot.at(x as f32, 70.)[3] > 128);
    for again in 0..2 {
        host.roll_from(2, Axis::X, [40., 0.], 0.4, Curve::Linear, 60)?;
        let mut far = 0;
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(600) {
            crate::Input::pump(&mut [])?;
            crate::Input::wait(&host, std::time::Duration::from_millis(3))?;
            if shot.take()? {
                far = far.max(left(&shot).unwrap_or(0));
            }
        }
        assert!(far > 75, "roll {again} started at {far}");
        assert_eq!(left(&shot), Some(50));
    }
    Ok(())
}
/// `leave` picks the words, and every way back stands them up again at the opacity they had.
#[test]
fn a_leaving_layer_gives_up_its_words_and_gets_them_back() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let white = |w, h, key| -> Result<Node> {
        let paint = Paint::Rect {
            argb: u32::MAX,
            radius: 8.,
            border: None,
        };
        Ok(Node::leaf(w, h, paint)?.keyed(key))
    };
    let tree = |glass: bool| -> Result<Node> {
        let mut plate = white(100, 100, 3)?;
        if glass {
            plate = plate.material(crate::Material::default());
        }
        let plate = plate.with_children(vec![(10, 10, white(20, 10, 4)?)])?;
        let body = Node::leaf(100, 100, Paint::Empty)?
            .keyed(2)
            .with_children(vec![
                (0, 0, plate),
                (10, 40, white(20, 10, 5)?),
                (10, 60, white(20, 10, 6)?),
            ])?;
        Node::leaf(100, 100, Paint::Empty)?
            .keyed(1)
            .with_children(vec![(0, 0, body)])
    };
    let m = Motion {
        preset: crate::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let body = tree(true)?.children.remove(0);
    assert_eq!(words(&body), Some(vec![4, 5, 6]));
    assert_eq!(words(&tree(false)?.children.remove(0)), None);
    // A layer that is the plate itself: its children are the words.
    let plate = white(100, 100, 2)?
        .material(crate::Material::default())
        .with_children(vec![
            (10, 10, white(20, 10, 4)?),
            (10, 40, white(20, 10, 5)?),
        ])?;
    assert_eq!(words(&plate), Some(vec![4, 5]));
    let host = ui.host(crate::Kind::Bar, &tree(true)?, 100, false)?;
    // Layer 6 is a spare, hidden: it must not come back with the words.
    host.seed(6, 1., 0.)?;
    for m in [m, Motion { fade: true, ..m }] {
        host.leave(2, Appear::EXIT, m)?;
        assert_eq!(*host.words.borrow(), (2, vec![4, 5]));
        host.transition(2, Appear::ENTER, false, m)?;
        assert!(host.words.borrow().1.is_empty());
    }
    host.leave(2, Appear::EXIT, m)?;
    host.park();
    assert!(host.words.borrow().1.is_empty());
    assert_eq!(host.layer(4)?.Opacity()?, 1.);
    host.leave(2, Appear::EXIT, m)?;
    host.seed(2, 1., 1.)?;
    assert!(host.words.borrow().1.is_empty());
    assert_eq!(host.layer(6)?.Opacity()?, 0.);
    Ok(())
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
        // Widths of the layer itself.
        Loop::Slide => 0.75 * a.sin(),
        Loop::Breathe => {
            let t = t.rem_euclid(1.) * (BREATH + REST) / BREATH;
            1. - 0.45 * (std::f32::consts::PI * t.min(1.)).sin().max(0.)
        }
        Loop::Blink | Loop::Grow => {
            let t = t.rem_euclid(1.);
            ((0.55 - t) / 0.1)
                .clamp(0., 1.)
                .max(((t - 0.9) / 0.1).clamp(0., 1.))
        }
    }
}
impl Host<'_> {
    /// Lean a layer in real perspective about its centre, on the Press spring (at
    /// most 0.5 rad per axis; 0, 0 lies flat). Signs as in `LEAN`. Hit testing keeps
    /// the flat rectangle. Flat with Reduce motion, on simple-battery and in games.
    /// Never tilt a meter bar (`meter_height` owns that matrix) or a glass plate.
    pub fn tilt(&mut self, id: usize, rx: f32, ry: f32, motion: Motion) -> Result<()> {
        let valid = |a: f32| a.abs() <= 0.5;
        if !valid(rx) || !valid(ry) || self.lighting.contains_key(&id) {
            return Err(E_INVALIDARG.into());
        }
        let layer = self.layer(id)?.clone();
        let to = (motion.live && !motion.instant && !motion.fade).then_some([rx, ry]);
        let known = self.leans.get(&id).is_some_and(|t| t.drives(&layer));
        if !known {
            if to.is_none_or(|a| a == [0.; 2]) {
                return Ok(());
            }
            self.leans.insert(id, Transform::owned(&layer)?);
        }
        crate::motion::touch(false);
        let props = lean_props(&layer)?;
        let motion = Motion {
            preset: crate::Preset::Press,
            ..motion
        };
        match self.leans.get_mut(&id) {
            Some(t) => t.lean(&props, to, motion),
            None => Ok(()),
        }
    }
    /// Sweep a cover's gleam (`face_gleam`'s `id`) once across it, ending at rest. One
    /// compositor animation; with motion off (Reduce motion, a game) it just rests.
    pub fn gleam_sweep(&mut self, id: usize, motion: Motion) -> Result<()> {
        let layer = self.layer(id)?.clone();
        let live = motion.live && !motion.instant && !motion.fade;
        if !live {
            self.leans.remove(&id);
        }
        let from = gleam_offset([-1., -1.], layer.Size()?.X);
        // It comes to rest where the pointer holds it.
        let lean = self.leans.get(&id).filter(|t| t.drives(&layer));
        let rest = lean.map_or([0.; 2], Transform::aim);
        let c = layer.Compositor()?;
        let out = crate::Curve::Out.easing(&c)?;
        for (key, from, rest) in [
            (h!("Offset.X"), from[0], rest[0]),
            (h!("Offset.Y"), from[1], rest[1]),
        ] {
            if !live {
                constant(&layer.cast()?, key, 0.)?;
                continue;
            }
            let a = c.CreateScalarKeyFrameAnimation()?;
            // From wherever it is drawn now: it slides to the start instead of jumping there.
            a.InsertExpressionKeyFrame(0., h!("this.StartingValue"))?;
            a.InsertKeyFrameWithEasingFunction(0.2, from, &out)?;
            a.InsertKeyFrameWithEasingFunction(1., rest, &out)?;
            a.SetDuration(time(600., motion))?;
            layer.StartAnimation(key, &a)?;
        }
        crate::motion::touch(false);
        Ok(())
    }
    /// Lean the gleam toward the pointer (`at`: -1..1 across the cover, `[0, 0]` at rest).
    /// Rests with motion off.
    pub fn gleam_lean(&mut self, id: usize, at: [f32; 2], motion: Motion) -> Result<()> {
        if !at.iter().all(|v| v.is_finite()) {
            return Err(E_INVALIDARG.into());
        }
        let layer = self.layer(id)?.clone();
        let live = motion.live && !motion.instant && !motion.fade;
        let to = if live {
            gleam_offset(at, layer.Size()?.X)
        } else {
            [0.; 2]
        };
        if !self.leans.get(&id).is_some_and(|t| t.drives(&layer)) {
            if to == [0.; 2] {
                return Ok(());
            }
            self.leans.insert(id, Transform::owned(&layer)?);
        }
        crate::motion::touch(false);
        // Windows' own spring (`Press` is baked from the value this side knows): it takes over
        // from what is drawn, also in the middle of a sweep.
        let motion = Motion {
            preset: crate::Preset::Snappy,
            instant: !live,
            ..motion
        };
        match self.leans.get_mut(&id) {
            Some(t) => t.target(to, [1.; 2], motion),
            None => Ok(()),
        }
    }
    /// Turn a leaf Image or Text node over to new content. `swap` repaints it now
    /// (`replace` or `set_tree`); the compositor keeps showing the old face until the
    /// layer is edge on, then shows the new one. `forward` sends the right edge (Y)
    /// or the bottom edge (X) toward the eye first. A swap that changes nothing does not turn.
    /// Without motion (Reduce motion, simple-battery, games) `swap` just runs.
    pub fn turn(
        &mut self,
        id: usize,
        axis: Axis,
        forward: bool,
        motion: Motion,
        swap: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        let layer = self.layer(id)?.clone();
        let now = std::time::Instant::now();
        let state = self.leans.get_mut(&id).filter(|t| t.drives(&layer));
        if !motion.live || motion.instant || motion.fade || self.lighting.contains_key(&id) {
            if let Some(t) = state
                && t.turning.take().is_some()
            {
                let props: windows::UI::Composition::CompositionObject =
                    layer.Properties()?.cast()?;
                constant(&props, h!("TX"), 0.)?;
                constant(&props, h!("TY"), 0.)?;
            }
            return swap(self);
        }
        let left = state
            .and_then(|t| t.turning)
            .and_then(|end| end.checked_duration_since(now));
        // The bottom face is the newest; early in a running turn the one on top still shows.
        let painted = layer.Children()?.First()?.Current()?;
        let half = time(TURN_MS, motion).Duration as u128 * 100 / 2;
        let old = if left.is_some_and(|d| d.as_nanos() > half) {
            (layer.Children()?.into_iter().last()).unwrap_or_else(|| painted.clone())
        } else {
            painted.clone()
        };
        swap(self)?;
        if self.layer(id).ok() != Some(&layer) || layer.Children()?.First()?.Current()? == painted {
            return Ok(());
        }
        let new = layer.Children()?.First()?.Current()?;
        // shortcut: the hidden old face keeps its surface until the next repaint.
        layer.Children()?.InsertAtTop(&old)?;
        let props = lean_props(&layer)?;
        let c = layer.Compositor()?;
        let length = time(TURN_MS, motion);
        // Right edge toward the eye is a negative Y angle, bottom edge a positive X one.
        let (key, sign) = match axis {
            Axis::X => (h!("TX"), 1.),
            Axis::Y => (h!("TY"), -1.),
        };
        let edge = std::f32::consts::FRAC_PI_2 * if forward { sign } else { -sign };
        // Half way the layer is edge on: jump to the other side and change faces.
        const HALF: f32 = 0.5;
        const PAST: f32 = 0.500_001;
        let angle = c.CreateScalarKeyFrameAnimation()?;
        // A turn taken over goes on from the angle it has.
        if left.is_none() {
            angle.InsertKeyFrame(0., 0.)?;
        }
        angle.InsertKeyFrameWithEasingFunction(HALF, edge, &Curve::Leave.easing(&c)?)?;
        angle.InsertKeyFrame(PAST, -edge)?;
        angle.InsertKeyFrameWithEasingFunction(1., 0., &Curve::Out.easing(&c)?)?;
        angle.SetDuration(length)?;
        props.StartAnimation(key, &angle)?;
        for (face, before) in [(&old, 1.), (&new, 0.)] {
            let fade = c.CreateScalarKeyFrameAnimation()?;
            fade.InsertKeyFrame(0., before)?;
            fade.InsertKeyFrame(HALF, before)?;
            fade.InsertKeyFrame(PAST, 1. - before)?;
            fade.InsertKeyFrame(1., 1. - before)?;
            fade.SetDuration(length)?;
            face.StartAnimation(h!("Opacity"), &fade)?;
        }
        if !self.leans.get(&id).is_some_and(|t| t.drives(&layer)) {
            self.leans.insert(id, Transform::owned(&layer)?);
        }
        if let Some(t) = self.leans.get_mut(&id) {
            t.turning = Some(now + std::time::Duration::from_nanos(length.Duration as u64 * 100));
        }
        crate::motion::touch(false);
        Ok(())
    }
    /// Lift only the artwork, never the label or its hit region. The Press
    /// spring shares ownership with layout, so fast reversals keep velocity.
    /// Some callers retire the previous icon while changing pages.
    pub fn icon_depth(&mut self, id: usize, active: bool, motion: Motion) -> Result<()> {
        if self.layer(id).is_err() {
            return Ok(());
        }
        let lift = active && motion.live && !motion.instant && !motion.fade;
        self.press(id, lift, 1.08, motion)?;
        // A glass plate is never tilted: its backdrop would show through wrong.
        if self.lighting.contains_key(&id) {
            return Ok(());
        }
        let [rx, ry] = if lift { [0.19, -0.14] } else { [0.; 2] };
        self.tilt(id, rx, ry, motion)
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
    /// Something was dropped in: squashes onto its bottom edge and springs back (V1 Trash).
    pub fn squash(&self, id: usize, motion: Motion) -> Result<()> {
        let keys = [([1.15, 0.82], 150.), ([0.95, 1.06], 300.), ([1., 1.], 450.)];
        self.squash_keys(id, [0.5, 1.], &keys, motion)
    }
    /// Timed scales (ms from now, ascending) about `pivot` (fractions of the layer).
    /// Nothing moves with Reduce motion, on simple-battery or in games.
    pub fn squash_keys(
        &self,
        id: usize,
        pivot: [f32; 2],
        keys: &[([f32; 2], f32)],
        motion: Motion,
    ) -> Result<()> {
        let Some(&(_, total)) = keys.last() else {
            return Err(E_INVALIDARG.into());
        };
        if !motion.live || motion.instant || motion.fade {
            return Ok(());
        }
        let v = self.layer(id)?;
        let size = v.Size()?;
        // Set on every call: the bell pivots the same layer about its top.
        v.SetCenterPoint(Vector3::new(size.X * pivot[0], size.Y * pivot[1], 0.))?;
        let a = v.Compositor()?.CreateVector3KeyFrameAnimation()?;
        for &([x, y], ms) in keys {
            a.InsertKeyFrame(ms / total, Vector3::new(x, y, 1.))?
        }
        a.SetDuration(time(total, motion))?;
        v.StartAnimation(h!("Scale"), &a)
    }
    pub fn conceal(&self) {
        self.drop_lens();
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
        if opacity {
            self.leaving(v, to == 0.);
            self.rests.borrow_mut().insert(id, to);
        }
        let c = v.Compositor()?;
        let at_once = motion.instant || ms == 0. || (motion.fade && !opacity);
        let duration = if at_once {
            TimeSpan { Duration: 10_000 }
        } else if motion.fade {
            motion.fade_duration()
        } else {
            time(ms, motion)
        };
        // On its way out: an update that drops the node before it lands leaves it this fade.
        if opacity && to == 0. {
            let takes = std::time::Duration::from_nanos(duration.Duration as u64 * 100);
            (self.settling.borrow_mut()).insert((id, false), std::time::Instant::now() + takes);
        }
        let a = c.CreateScalarKeyFrameAnimation()?;
        if at_once {
            // A sub-frame keyframe replaces a running one without a stale base value.
            a.InsertKeyFrame(0., to)?;
            a.InsertKeyFrame(1., to)?;
        } else {
            a.InsertKeyFrameWithEasingFunction(1., to, &curve.easing(&c)?)?;
        }
        a.SetDuration(duration)?;
        v.StartAnimation(&key, &a)
    }
    /// Turns the layer about its middle to `turns` half circles (a swap button's arrows).
    pub fn half_turns(&self, id: usize, turns: u32, motion: Motion) -> Result<()> {
        let v = self.layer(id)?;
        let size = v.Size()?;
        v.SetCenterPoint(Vector3::new(size.X / 2., size.Y / 2., 0.))?;
        let to = turns as f32 * std::f32::consts::PI;
        self.ease(id, "RotationAngle", to, 260., Curve::Standard, motion)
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
    /// ms the entrance of a layer from the latest `animate_tree` waits (`handoff`), for an
    /// animation of the caller's that runs beside it.
    pub fn held(&self, id: usize) -> f32 {
        self.holds.get(&id).copied().unwrap_or(0.)
    }
    /// Move a layer in from `a` (fade, offset, scale) or out to it. A layer that is
    /// still moving continues from its presented value; nothing restarts from zero.
    ///
    /// An entrance of a layer that arrived with the latest `animate_tree` also waits for
    /// whatever it lands on to leave (see `handoff`), so callers add no delay for that.
    pub fn transition(&self, id: usize, mut a: Appear, out: bool, motion: Motion) -> Result<()> {
        let v = self.layer(id)?;
        self.leaving(v, out);
        // Reduce motion drops stagger and wave delays; old words still leave before new ones.
        if motion.fade {
            a.delay = if out { 0. } else { self.held(id) };
        } else if !out {
            a.delay += self.held(id);
        }
        if !(0.01..=2.).contains(&a.scale) || !a.offset.iter().all(|x| x.is_finite()) {
            return Err(E_INVALIDARG.into());
        }
        self.rests
            .borrow_mut()
            .insert(id, if out { 0. } else { 1. });
        if !out && self.words.borrow().0 == id {
            self.words_in(a, motion)?;
        }
        if motion.instant || a.ms <= 0. || !a.ms.is_finite() {
            self.waits.borrow_mut().remove(&id);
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
        // One that is on screen already is seen through its delay.
        let hidden = !moving || self.waits.borrow().get(&id).is_some_and(|end| *end > now);
        if !out && a.delay > 0. && hidden {
            let wait = time(a.delay, motion).Duration as u64 * 100;
            let end = now + std::time::Duration::from_nanos(wait);
            self.waits.borrow_mut().insert(id, end);
        } else {
            self.waits.borrow_mut().remove(&id);
        }
        let total = appear(v, a, out, moving, motion, self.scale(), None)?;
        self.settling.borrow_mut().insert(
            (id, false),
            now + std::time::Duration::from_nanos(total.Duration as u64 * 100),
        );
        Ok(())
    }
    /// Out of the way and back in 300 ms: `dy` DIP off its place from about 15 % to 40 % of
    /// the time, so two layers that trade places do not cross each other's line.
    pub fn hop(&self, id: usize, dy: f32, motion: Motion) -> Result<()> {
        if !dy.is_finite() {
            return Err(E_INVALIDARG.into());
        }
        let layer = self.layer(id)?;
        if motion.instant || motion.fade {
            return Ok(());
        }
        let hop = layer.Compositor()?.CreateScalarKeyFrameAnimation()?;
        // No key at 0: it starts from where the layer is.
        hop.InsertKeyFrame(0.15, dy * self.scale())?;
        hop.InsertKeyFrame(0.4, dy * self.scale())?;
        hop.InsertKeyFrame(1., 0.)?;
        hop.SetDuration(time(300., motion))?;
        shift(layer)?.StartAnimation(h!("Shift.Y"), &hop)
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
        self.waits.borrow_mut().remove(&id);
        self.settling.borrow_mut().remove(&(id, false));
        layer.StopAnimation(h!("Scale"))?;
        layer.StopAnimation(h!("Opacity"))?;
        layer.SetScale(Vector3::new(scale, scale, 1.))?;
        layer.SetOpacity(opacity)?;
        self.rests.borrow_mut().insert(id, opacity);
        if self.words.borrow().0 == id {
            self.words_back();
        }
        Ok(())
    }
    /// Close layer `id` in two steps over `out.ms`: its words fade first, then its glass leaves
    /// by `out`, so a sharp page never shows through words still readable. Without glass it is a
    /// plain `transition`. Coming back (`transition` in, `seed`, `park`) brings the words back.
    pub fn leave(&self, id: usize, mut out: Appear, mut motion: Motion) -> Result<()> {
        let words = locate(&self.tree, id, &mut 0).and_then(|(node, _)| words(node));
        let Some(mut words) = words.filter(|_| !motion.instant && out.ms > 0.) else {
            return self.transition(id, out, true, motion);
        };
        if motion.fade {
            out = Appear {
                ms: 150.,
                offset: [0., 0.],
                scale: 1.,
                ..out
            };
            // As a plain fade, or `appear` drops the glass's wait.
            motion.fade = false;
        }
        // What is hidden already is no word, and must not be "brought back".
        words.retain(|w| self.layer(*w).is_ok() && self.rest(*w) > 0.);
        for &w in &words {
            let v = self.layer(w)?;
            let c = v.Compositor()?;
            let fade = c.CreateScalarKeyFrameAnimation()?;
            fade.InsertKeyFrameWithEasingFunction(1., 0., &Curve::Leave.easing(&c)?)?;
            fade.SetDuration(time(out.ms * WORDS_GONE, motion))?;
            v.StartAnimation(h!("Opacity"), &fade)?;
        }
        out.delay = out.ms * GLASS_WAITS;
        out.ms -= out.delay;
        self.transition(id, out, true, motion)?;
        self.words.replace((id, words));
        Ok(())
    }
    fn rest(&self, id: usize) -> f32 {
        self.rests.borrow().get(&id).copied().unwrap_or(1.)
    }
    /// The words `leave` took out fade in again from where they are, beside their layer.
    fn words_in(&self, a: Appear, motion: Motion) -> Result<()> {
        if motion.instant || a.ms <= 0. || !a.ms.is_finite() {
            self.words_back();
            return Ok(());
        }
        let (_, words) = self.words.take();
        for w in words {
            let Ok(v) = self.layer(w) else {
                continue;
            };
            let c = v.Compositor()?;
            let fade = c.CreateScalarKeyFrameAnimation()?;
            fade.InsertKeyFrameWithEasingFunction(1., self.rest(w), &a.curve.easing(&c)?)?;
            fade.SetDuration(time(if motion.fade { 150. } else { a.ms }, motion))?;
            v.StartAnimation(h!("Opacity"), &fade)?;
        }
        Ok(())
    }
    /// The words `leave` took out stand again, at once (nobody sees the window).
    pub(crate) fn words_back(&self) {
        let (_, words) = self.words.take();
        for w in words {
            if let Ok(v) = self.layer(w) {
                let _ = v.StopAnimation(h!("Opacity"));
                let _ = v.SetOpacity(self.rest(w));
            }
        }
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
        let height = matches!(kind, Loop::Height | Loop::Grow);
        let wobble = kind == Loop::Wobble;
        let ripple = kind == Loop::Ripple;
        let bob = kind == Loop::Bob;
        let slide = kind == Loop::Slide;
        let target: windows::UI::Composition::CompositionObject = if bob || slide {
            shift(layer)?.cast()?
        } else {
            layer.cast()?
        };
        let unit = if bob {
            self.scale()
        } else if slide {
            layer.Size()?.X
        } else {
            1.
        };
        let key = if wobble {
            h!("RotationAngle")
        } else if bob {
            h!("Shift.Y")
        } else if slide {
            h!("Shift.X")
        } else if height {
            h!("Scale.Y")
        } else {
            h!("Opacity")
        };
        let period = TimeSpan {
            Duration: (seconds * 10_000_000.) as i64,
        };
        if !on && kind == Loop::Grow {
            layer.StopAnimation(h!("Scale.Y"))?;
            return layer.SetScale(Vector3::new(1., 1., 1.));
        }
        if !on {
            let rest = c.CreateScalarKeyFrameAnimation()?;
            let ease = Curve::Out.easing(&c)?;
            let at_rest = if wobble || bob || slide { 0. } else { 1. };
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
        let children = layer.Children()?;
        // An earlier reveal left its faded old sprite underneath: `First` would revive it.
        if self.labels.contains_key(&id) {
            while children.Count()? > 1 {
                children.Remove(&children.First()?.Current()?)?;
            }
        }
        let sprite = children.First()?.Current()?;
        let transition =
            |visual: &windows::UI::Composition::Visual, entering: bool| -> Result<()> {
                let fade = c.CreateScalarKeyFrameAnimation()?;
                let (from, to) = if entering { (0., 1.) } else { (1., 0.) };
                // Leaving words start from the brightness they have now (no first keyframe).
                if entering {
                    fade.InsertKeyFrame(0., from)?;
                }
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
    /// Move a layer's "Shift" along `axis` from where it is to `to_dip`, over `seconds` (a
    /// script takes minutes: `ease` ends at 10 s). Layout and FLIP keep `Offset`. 0 s: there
    /// at once. A linear roll on battery steps at `fps` (30 or 60) instead of the display's
    /// rate. Nothing runs on this thread while it rolls; it moves under Reduce motion too.
    pub fn roll(
        &self,
        id: usize,
        axis: Axis,
        to_dip: f32,
        seconds: f32,
        curve: Curve,
        fps: u32,
    ) -> Result<()> {
        self.roll_on(id, axis, (None, to_dip), seconds, curve, fps)
    }
    /// `roll` over `span`: it starts at `span[0]`, not where the layer is, so the same call
    /// rolls the same stretch again.
    pub fn roll_from(
        &self,
        id: usize,
        axis: Axis,
        span: [f32; 2],
        seconds: f32,
        curve: Curve,
        fps: u32,
    ) -> Result<()> {
        self.roll_on(id, axis, (Some(span[0]), span[1]), seconds, curve, fps)
    }
    fn roll_on(
        &self,
        id: usize,
        axis: Axis,
        (from, to_dip): (Option<f32>, f32),
        seconds: f32,
        curve: Curve,
        fps: u32,
    ) -> Result<()> {
        if from.is_some_and(|x| !x.is_finite())
            || !to_dip.is_finite()
            || !(0. ..=3600.).contains(&seconds)
            || !matches!(fps, 30 | 60)
        {
            return Err(E_INVALIDARG.into());
        }
        crate::motion::touch(false);
        let v = self.layer(id)?;
        let props = shift(v)?;
        let key = match axis {
            Axis::X => h!("Shift.X"),
            Axis::Y => h!("Shift.Y"),
        };
        let to = to_dip * self.scale();
        if seconds == 0. {
            return constant(&props.cast()?, key, to);
        }
        let c = v.Compositor()?;
        // (Stepped only when linear: a short eased stop is over before it costs anything.)
        let ease: CompositionEasingFunction =
            if curve == Curve::Linear && !crate::liquid::on_mains() {
                let steps = ((seconds * fps as f32).round() as i32).max(1);
                c.CreateStepEasingFunctionWithStepCount(steps)?.cast()?
            } else {
                curve.easing(&c)?
            };
        let a = c.CreateScalarKeyFrameAnimation()?;
        if let Some(from) = from {
            a.InsertKeyFrame(0., from * self.scale())?;
        }
        a.InsertKeyFrameWithEasingFunction(1., to, &ease)?;
        a.SetDuration(TimeSpan {
            Duration: (f64::from(seconds) * 1e7) as i64,
        })?;
        props.StartAnimation(key, &a)
    }
    /// Shows layer `id` only where its sibling `cover` is, wherever a spring has that one:
    /// words in a second ink over a gliding pill. A remount drops the clip: call after every
    /// apply. Without `id` there is nothing to clip.
    pub fn clip_to_layer(&self, id: usize, cover: usize) -> Result<()> {
        let Ok(names) = self.layer(id) else {
            return Ok(());
        };
        let pill = self.layer(cover)?;
        let c = names.Compositor()?;
        let clip = c.CreateInsetClip()?;
        for (inset, follow) in [
            (h!("LeftInset"), h!("cover.Offset.X - names.Offset.X")),
            (
                h!("RightInset"),
                h!("names.Offset.X + names.Size.X - cover.Offset.X - cover.Size.X"),
            ),
            (h!("TopInset"), h!("cover.Offset.Y - names.Offset.Y")),
            (
                h!("BottomInset"),
                h!("names.Offset.Y + names.Size.Y - cover.Offset.Y - cover.Size.Y"),
            ),
        ] {
            let e = c.CreateExpressionAnimationWithExpression(follow)?;
            e.SetReferenceParameter(h!("cover"), pill)?;
            e.SetReferenceParameter(h!("names"), names)?;
            clip.StartAnimation(inset, &e)?;
        }
        names.SetClip(&clip)
    }
    /// Put a layer `px` device pixels from its layout place, at once (a tile under the
    /// finger). `arrive` brings it home.
    pub fn carry(&self, id: usize, px: [f32; 2]) -> Result<()> {
        if !px.iter().all(|x| x.is_finite()) {
            return Err(E_INVALIDARG.into());
        }
        let props = shift(self.layer(id)?)?;
        self.settling.borrow_mut().remove(&(id, true));
        for key in [h!("Shift"), h!("Shift.X"), h!("Shift.Y")] {
            props.StopAnimation(key)?;
        }
        props.InsertVector3(h!("Shift"), Vector3::new(px[0], px[1], 0.))
    }
    /// Drops that melt together. `id` is a clip one picture wide whose only child holds
    /// `frames` pictures side by side, one for each gap from `gap[0]` to `gap[1]` DIP. The
    /// compositor picks the picture from the real gap between the shown right edge of `of`
    /// (the island) and the shown left edge of `follows` (the drop); all three are siblings.
    /// A gap over `reach` DIP shows the last picture (the empty one). The strip takes the
    /// drop's opacity and hangs on the island's edge while that springs.
    /// Seed `id` at opacity 0 and call this after every new tree or remount: a remount drops
    /// the clip.
    pub fn film(
        &self,
        id: usize,
        of: usize,
        follows: usize,
        frames: usize,
        [first, last]: [f32; 2],
        reach: f32,
    ) -> Result<()> {
        if frames < 2 || !(first.is_finite() && last > first && reach.is_finite()) {
            return Err(E_INVALIDARG.into());
        }
        fn find(n: &crate::Node, key: usize) -> Option<&crate::Node> {
            if n.key() == Some(key) {
                return Some(n);
            }
            n.children().iter().find_map(|c| find(c, key))
        }
        let frame = self.layer(id)?;
        let strip: windows::UI::Composition::Visual = frame.Children()?.First()?.Current()?;
        let (a, b) = (self.layer(of)?, self.layer(follows)?);
        let c = frame.Compositor()?;
        let s = self.scale();
        let node = find(&self.tree, of).ok_or(E_INVALIDARG)?;
        let rest = (node.x as f32 * s).round() + (node.width as f32 * s).round();
        // Windows applies the matrix (the shift) before the scale: the scale shrinks it too.
        let edge = "(a.Offset.X + a.TransformMatrix._41 * a.Scale.X \
                    + a.CenterPoint.X * (1 - a.Scale.X) + a.Size.X * a.Scale.X)";
        let at = format!(
            "(b.Offset.X + b.TransformMatrix._41 * b.Scale.X \
             + b.CenterPoint.X * (1 - b.Scale.X) - {edge})"
        );
        let run = |expression: &str| -> Result<_> {
            let e = c.CreateExpressionAnimationWithExpression(&windows::core::HSTRING::from(
                expression,
            ))?;
            e.SetReferenceParameter(h!("a"), a)?;
            e.SetReferenceParameter(h!("b"), b)?;
            Ok(e)
        };
        frame.SetClip(&c.CreateInsetClip()?)?;
        let pick = run(&format!(
            "0 - w * ({at} > reach ? n : Floor(Clamp(({at} - first) / step, 0, n) + 0.5))"
        ))?;
        for (key, value) in [
            (h!("w"), frame.Size()?.X),
            (h!("n"), (frames - 1) as f32),
            (h!("first"), first * s),
            (h!("step"), (last - first) * s / (frames - 1) as f32),
            (h!("reach"), reach * s),
        ] {
            pick.SetScalarParameter(key, value)?;
        }
        strip.StartAnimation(h!("Offset.X"), &pick)?;
        let hang = run(&format!("{edge} - rest"))?;
        hang.SetScalarParameter(h!("rest"), rest)?;
        shift(frame)?.StartAnimation(h!("Shift.X"), &hang)?;
        frame.StartAnimation(h!("Opacity"), &run("b.Opacity")?)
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
    /// The leaving layer, while it is still in its parent.
    pub(crate) fn held(&self) -> Option<ContainerVisual> {
        self.layer.lock().ok()?.clone()
    }
    /// Take the layer back before its exit lands. None once it has been removed.
    pub(crate) fn revive(&self) -> Option<ContainerVisual> {
        let _ = self.batch.RemoveCompleted(self.token);
        (self.layer.lock().ok().and_then(|mut v| v.take()))
            // Closed with the page that left around it: the key mounts a fresh layer.
            .filter(|v| v.Parent().is_ok())
    }
    pub(crate) fn new(
        v: &ContainerVisual,
        a: Option<Appear>,
        pivot: Option<[f32; 2]>,
        motion: Motion,
        s: f32,
    ) -> Result<Self> {
        let c = v.Compositor()?;
        Self::landing(v, || {
            if let Some(mut a) = a {
                if motion.fade {
                    a.delay = 0.;
                }
                appear(v, a, true, true, motion, s, pivot).map(|_| ())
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
            }
        })
    }
    /// The layer's own way out goes on untouched; it is taken off once `left` is over.
    pub(crate) fn after(v: &ContainerVisual, left: std::time::Duration) -> Result<Self> {
        Self::landing(v, || {
            let props = v.Properties()?;
            props.InsertScalar(h!("Leaving"), 0.)?;
            let wait = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
            wait.InsertKeyFrame(1., 1.)?;
            // `left` is counted from the call, not from the compositor's commit.
            let span = left + std::time::Duration::from_millis(20);
            wait.SetDuration(TimeSpan {
                Duration: (span.as_nanos() / 100) as i64,
            })?;
            props.StartAnimation(h!("Leaving"), &wait)
        })
    }
    /// Takes `v` off when what `start` begins has landed.
    fn landing(v: &ContainerVisual, start: impl FnOnce() -> Result<()>) -> Result<Self> {
        let c = v.Compositor()?;
        let layer = Arc::new(Mutex::new(Some(v.clone())));
        let item = layer.clone();
        let batch = c.CreateScopedBatch(CompositionBatchTypes::Animation)?;
        let start = start();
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
/// The farthest a gleam moves from rest, as a share of its cover: its bright part stays on it.
const GLEAM_TRAVEL: f32 = 0.25;
/// Where the gleam layer goes (px) for a pointer `at` -1..1 across a cover `side` px wide.
fn gleam_offset(at: [f32; 2], side: f32) -> [f32; 2] {
    at.map(|v| v.clamp(-1., 1.) * GLEAM_TRAVEL * side)
}
#[test]
fn a_gleam_never_travels_off_its_cover() {
    assert_eq!(gleam_offset([0., 0.], 128.), [0., 0.]);
    assert_eq!(gleam_offset([1., -1.], 128.), [32., -32.]);
    assert_eq!(gleam_offset([9., -9.], 128.), [32., -32.]);
}
#[test]
fn a_gleam_leans_only_while_motion_is_on() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let tree = crate::Node::leaf(64, 64, crate::Paint::Empty)?
        .keyed(1)
        .with_children(vec![(0, 0, crate::face_gleam(64, 14., 900)?.keyed(2))])?;
    let mut host = ui.host(crate::Kind::Bar, &tree, 200, false)?;
    let on = Motion {
        preset: crate::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let off = Motion { live: false, ..on };
    // Reduce motion or a game: nothing is set up, and a sweep just rests.
    host.gleam_lean(900, [1., 1.], off)?;
    host.gleam_sweep(900, off)?;
    assert!(!host.leans.contains_key(&900));
    host.gleam_lean(900, [1., 1.], on)?;
    assert!(host.leans.contains_key(&900));
    assert!(host.gleam_lean(900, [f32::NAN, 0.], on).is_err());
    host.gleam_sweep(900, off)?;
    assert!(!host.leans.contains_key(&900));
    Ok(())
}
/// The drawn pixels: neither a lean during a sweep nor a sweep during a lean jumps, and a
/// sweep ends where the pointer holds the gleam.
#[test]
fn a_gleam_never_jumps_between_its_sweep_and_the_pointer() -> Result<()> {
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    let leaf = |w, h, argb| {
        let (radius, border) = (0., None);
        crate::Node::leaf(
            w,
            h,
            crate::Paint::Rect {
                argb,
                radius,
                border,
            },
        )
    };
    // As the real gleam: at 0, 0 in a layer of its own.
    let clip = crate::Node::leaf(64, 64, crate::Paint::Empty)?
        .keyed(2)
        .with_children(vec![(0, 0, leaf(64, 64, 0xffffffff)?.keyed(900))])?;
    let tree = leaf(240, 100, 0xff000000)?
        .keyed(1)
        .with_children(vec![(88, 18, clip)])?;
    let mut host = ui.host(crate::Kind::Bar, &tree, 200, false)?;
    let on = Motion {
        preset: crate::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut shot = crate::diagnostics::Observer::proof(&host)?;
    // Where the white square (128 px wide) was drawn, frame by frame, from its rest at 0.
    let mut watch = |host: &crate::Host, ms| -> Result<Vec<i32>> {
        let (start, mut seen) = (Instant::now(), vec![]);
        while start.elapsed() < Duration::from_millis(ms) {
            crate::Input::pump(&mut [])?;
            crate::Input::wait(host, Duration::from_millis(4))?;
            shot.inspect_fixture(None, |w, h, px| {
                let row = &px[(h / 2 * w * 4) as usize..][..(w * 4) as usize];
                let left = row.as_chunks::<4>().0.iter().position(|p| p[0] > 128);
                seen.extend(left.map(|x| x as i32 - 176));
            })?;
        }
        Ok(seen)
    };
    watch(&host, 200)?;
    let between = |seen: &[i32]| seen.iter().filter(|x| (-14..=-2).contains(*x)).count();
    host.gleam_sweep(900, on)?;
    let swept = watch(&host, 110)?;
    assert!(swept.iter().any(|x| *x < -24), "the sweep began: {swept:?}");
    host.gleam_lean(900, [1., 0.], on)?;
    let leaned = watch(&host, 700)?;
    assert!(between(&leaned) > 0, "jumped to the pointer: {leaned:?}");
    assert_eq!(leaned.last(), Some(&32), "{leaned:?} from {swept:?}");
    host.gleam_sweep(900, on)?;
    let swept = watch(&host, 900)?;
    let turn = swept.iter().position(|x| *x < -24).unwrap_or(0);
    let gone = |x: &&i32| (-20..=26).contains(*x);
    assert!(
        swept[..turn].iter().any(|x| gone(&x)),
        "jumped to the start: {swept:?}"
    );
    assert_eq!(swept.last(), Some(&32), "back where the pointer holds it");
    Ok(())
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
        // (A redrawn label keeps its fading old words underneath: grow the new ones.)
        let visual = match self.labels.get(&id) {
            Some(label) => label.clone(),
            None => layer.Children()?.First()?.Current()?,
        };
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
    /// Once through `keys` (second, DIP from the layout place, the curve into it), then at rest
    /// on the last one: nothing is left running.
    pub fn widget_path(&self, id: usize, keys: &[(f32, [f32; 2], Curve)]) -> Result<()> {
        let v = self.layer(id)?;
        let c = v.Compositor()?;
        let origin = self.widget_origin(id)?;
        let Some(end) = keys.last().map(|k| k.0).filter(|&s| s > 0.) else {
            return Ok(());
        };
        let a = c.CreateVector3KeyFrameAnimation()?;
        for &(at, [x, y], curve) in keys {
            let to = Vector3::new(
                origin.X + x * self.scale(),
                origin.Y + y * self.scale(),
                origin.Z,
            );
            a.InsertKeyFrameWithEasingFunction(at / end, to, &curve.easing(&c)?)?;
        }
        a.SetDuration(TimeSpan {
            Duration: (end * 10_000_000.) as i64,
        })?;
        v.StartAnimation(h!("Offset"), &a)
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
    // Privacy breath: dips to 0.55 once, then rests fully lit for 3 of its 4.4 s.
    let breath = |s: f32| value(Loop::Breathe, s / Loop::Breathe.period());
    assert!((breath(0.7) - 0.55).abs() < 1e-3);
    assert!(
        [0., 1.4, 2., 3., 4.39]
            .iter()
            .all(|&s| (breath(s) - 1.).abs() < 1e-3)
    );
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
    // A layer sent out whose node is then dropped goes once: never back, never solid again.
    // `true` slides it out (`transition`), `false` fades it (`ease`).
    let send = |host: &crate::Host, slide: bool| {
        if slide {
            let out = Appear {
                ms: 180.,
                offset: [30., 0.],
                scale: 1.,
                ..Appear::EXIT
            };
            host.transition(3, out, true, m)
        } else {
            host.ease(3, "Opacity", 0., 180., Curve::Leave, m)
        }
    };
    let once = |seen: &[(u8, i32, u8)], what: &str| {
        let (mut low, mut far) = (255_u8, 0);
        for &(_, x, a) in seen {
            if x < 0 {
                low = 0;
                continue;
            }
            assert!(
                x >= far && a <= low.saturating_add(12),
                "{what}: it came back: {seen:?}"
            );
            (low, far) = (low.min(a), x);
        }
        assert_eq!(seen.last().map(|s| s.1), Some(-1), "{what}: {seen:?}");
    };
    // 110 ms: still on its way. 300 ms: landed before its node is dropped.
    for (slide, before) in [(true, 110), (false, 110), (true, 300), (false, 300)] {
        host.animate_tree(tree(Some(white(3)?))?, m)?;
        watch(&host, 400)?;
        send(&host, slide)?;
        let mut seen = watch(&host, before)?;
        host.animate_tree(tree(None)?, m)?;
        seen.extend(watch(&host, 400)?);
        once(&seen, &format!("slide {slide}, dropped after {before} ms"));
        assert!(host.departing.values().all(|e| e.finished()));
    }
    // The key comes back while it is on its way out: it rests whole in its place.
    host.animate_tree(tree(Some(white(3)?))?, m)?;
    watch(&host, 400)?;
    send(&host, true)?;
    watch(&host, 60)?;
    host.animate_tree(tree(None)?, m)?;
    watch(&host, 30)?;
    host.animate_tree(tree(Some(white(3)?))?, m)?;
    let seen = watch(&host, 500)?;
    assert_eq!(
        seen.last().map(|s| (s.1, s.2 > 250)),
        Some((100, true)),
        "{seen:?}"
    );
    Ok(())
}

/// Hidden compositor proof: a drop that leaves about its neighbour's side goes back into it,
/// whole until it is nearly there, and never steps away from it first.
#[test]
fn a_drop_melts_back_into_its_neighbour() -> Result<()> {
    use crate::{Input, Kind, Node, Paint, Preset, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    let dot = |w, argb, key| -> Result<Node> {
        let paint = Paint::Rect {
            argb,
            radius: 14.,
            border: None,
        };
        Ok(Node::leaf(w, 28, paint)?.keyed(key))
    };
    let small = Appear {
        ms: 220.,
        scale: 0.35,
        curve: Curve::Leave,
        ..Appear::EXIT
    };
    // A black pill to x 110 and a white drop from x 115.
    let tree = |drop: bool| -> Result<Node> {
        let mut kids = vec![(10, 10, dot(100, 0xff00_0000, 2)?)];
        if drop {
            let white = dot(28, u32::MAX, 3)?.leaving_about(small, [-0.35, 0.5]);
            kids.push((115, 10, white));
        }
        Node::leaf(200, 48, Paint::Empty)?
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
    let mut host = ui.host(Kind::Bar, &tree(true)?, 100, false)?;
    let mut observer = Observer::proof(&host)?;
    let path = std::env::temp_dir().join("glass-ui-melt-proof.png");
    // (ms since the start, the drop's left edge, its brightest pixel)
    let mut watch = |host: &crate::Host, ms: u64| -> Result<Vec<(u128, usize, u8)>> {
        let mut out = vec![];
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(3))?;
            observer.inspect_bar(&path, |w, _, px| {
                let row = &px[(24 * w * 4) as usize..(25 * w * 4) as usize];
                let red = |x: usize| row[x * 4 + 2];
                if let Some(left) = (0..w as usize).find(|&x| red(x) > 40) {
                    let most = (left..w as usize).map(red).max().unwrap_or(0);
                    out.push((start.elapsed().as_millis(), left, most));
                }
            })?;
        }
        Ok(out)
    };
    let rest = watch(&host, 200)?;
    assert_eq!(rest.last().map(|s| s.1), Some(115), "{rest:?}");
    host.animate_tree(tree(false)?, m)?;
    let seen = watch(&host, 500)?;
    assert!(seen.iter().all(|s| s.1 <= 115), "stepped away: {seen:?}");
    assert!(
        seen.last().is_some_and(|s| s.1 <= 111),
        "faded out beside the pill: {seen:?}"
    );
    assert!(
        seen.iter().filter(|s| s.0 < 100).all(|s| s.2 >= 240),
        "faded on the way: {seen:?}"
    );
    assert!(host.departing.values().all(|e| e.finished()));
    Ok(())
}

/// Hidden compositor proof: a layer hops off its line and comes back; Reduce motion stays put.
#[test]
fn a_hop_leaves_the_line_and_returns() -> Result<()> {
    use crate::{Input, Kind, Node, Paint, Preset, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    let paint = Paint::Rect {
        argb: u32::MAX,
        radius: 0.,
        border: None,
    };
    let tree = Node::leaf(40, 80, Paint::Empty)?
        .transparent()
        .with_children(vec![(10, 40, Node::leaf(20, 20, paint)?.keyed(2))])?;
    let host = ui.host(Kind::Bar, &tree, 100, false)?;
    let mut observer = Observer::proof(&host)?;
    // The first lit row, frame by frame.
    let mut watch = || -> Result<Vec<u32>> {
        let mut out = vec![];
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(600) {
            Input::pump(&mut [])?;
            Input::wait(&host, Duration::from_millis(3))?;
            observer.inspect_bar(
                &std::env::temp_dir().join("glass-ui-hop-proof.png"),
                |w, h, px| {
                    out.extend((0..h).find(|y| px[((y * w + 20) * 4 + 3) as usize] > 128));
                },
            )?;
        }
        Ok(out)
    };
    watch()?;
    let m = Motion {
        preset: Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    host.hop(2, -30., Motion { fade: true, ..m })?;
    // (Nothing moves, so there may be no new frame at all; the hop below proves frames come.)
    assert!(watch()?.iter().all(|&y| y == 40), "Reduce motion moved it");
    host.hop(2, -30., m)?;
    let seen = watch()?;
    assert!(seen.iter().any(|&y| y <= 13), "no hop: {seen:?}");
    assert_eq!(seen.last(), Some(&40), "{seen:?}");
    assert!(host.hop(99, 1., m).is_err() && host.hop(2, f32::NAN, m).is_err());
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
/// [`Host::batched`] without a host.
pub(crate) fn batch(
    c: &windows::UI::Composition::Compositor,
    f: impl FnOnce() -> Result<()>,
) -> Result<Done> {
    let batch = c.CreateScopedBatch(CompositionBatchTypes::Animation)?;
    let run = f();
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
        batch(&self.ui.c, || f(self))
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
        // (Composition's ellipse path already runs clockwise from 12: no transform)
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
            // A clear end takes the other end's colour, or the fade flashes black.
            let (start, end) = crate::native::tint_ends(*argb, false, r.argb);
            let from = start.unwrap_or(*argb);
            *argb = r.argb;
            if motion.instant {
                brush.StopAnimation(h!("Color"))?;
                brush.SetColor(crate::native::rgba(r.argb))?;
            } else {
                if let Some(start) = start {
                    brush.SetColor(crate::native::rgba(start))?;
                }
                let a = crate::native::colour_animation(&c)?;
                crate::native::colour_frames(&c, &a, from, end, Curve::Standard)?;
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
    /// Whether the text now on layer `id` is under a `sweep`: a new text or size is not yet.
    pub fn swept(&self, id: usize) -> bool {
        use windows::UI::Composition::{CompositionMaskBrush, SpriteVisual};
        self.labels.get(&id).is_some_and(|v| {
            v.cast::<SpriteVisual>()
                .and_then(|v| v.Brush()?.cast::<CompositionMaskBrush>())
                .is_ok()
        })
    }
    /// Reveal the text leaf `id` along its line behind a soft edge 8 DIP wide, in one
    /// compositor animation (karaoke, letter by letter). `keys` are (ms from now, where the
    /// middle of the edge is: DIP from the side reading starts at, the right with `rtl`), in
    /// time order, joined at an even speed that follows the clock, not the speed setting. A
    /// first key at 0 ms starts there; without one the edge moves on from where it is shown.
    /// Reduce motion and animations off get a hard edge: give them the words' ends.
    pub fn sweep(&self, id: usize, keys: &[(f32, f32)], rtl: bool, motion: Motion) -> Result<()> {
        use windows::UI::Composition::{
            CompositionMaskBrush, CompositionStretch, CompositionSurfaceBrush, SpriteVisual,
        };
        let Some(&(end, last)) = keys.last() else {
            return Err(E_INVALIDARG.into());
        };
        if keys.iter().any(|k| !(k.0 >= 0. && k.1.is_finite())) || !keys.is_sorted_by_key(|k| k.0) {
            return Err(E_INVALIDARG.into());
        }
        let s = self.scale();
        let line = self.layer(id)?.Size()?.X;
        let sprite: SpriteVisual = self.labels.get(&id).ok_or(E_INVALIDARG)?.cast()?;
        let size = sprite.Size()?;
        let soft = if motion.fade || motion.instant {
            0.
        } else {
            (8. * s).round()
        };
        let brush = sprite.Brush()?;
        let mask: CompositionSurfaceBrush = match brush.cast::<CompositionMaskBrush>() {
            Ok(masked) => masked.Mask()?.cast()?,
            Err(_) => {
                let c = sprite.Compositor()?;
                let mask = c.CreateSurfaceBrush()?;
                mask.SetStretch(CompositionStretch::None)?;
                mask.SetHorizontalAlignmentRatio(0.)?;
                mask.SetVerticalAlignmentRatio(0.)?;
                let masked = c.CreateMaskBrush()?;
                masked.SetSource(&brush)?;
                masked.SetMask(&mask)?;
                sprite.SetBrush(&masked)?;
                mask
            }
        };
        let ramp = self.ramp([size.X as u32, size.Y as u32, soft as u32])?;
        if mask.Surface().ok().as_ref() != Some(&ramp) {
            mask.SetSurface(&ramp)?;
        }
        // The text's shadow room lies round the layer, evenly.
        let room = (size.X - line) / 2.;
        let place = |x: f32| {
            if rtl {
                room + line - x * s - 0.5 * soft
            } else {
                room + x * s - size.X.ceil() - 1.5 * soft
            }
        };
        let (mask, key) = (mask.cast()?, h!("Offset.X"));
        if end < 1. || motion.instant {
            return constant(&mask, key, place(last));
        }
        let c = sprite.Compositor()?;
        let even = c.CreateLinearEasingFunction()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        for &(ms, x) in keys {
            a.InsertKeyFrameWithEasingFunction((ms / end).min(1.), place(x), &even)?;
        }
        a.SetDuration(glide_time(end, Curve::Linear, motion))?;
        mask.StartAnimation(key, &a)
    }
    /// `sweep`'s mask for a `w` x `h` px sprite: solid for `w`, with a `soft` px fade at both
    /// ends. One per host: the copies of a line share it.
    fn ramp(
        &self,
        size @ [w, h, soft]: [u32; 3],
    ) -> Result<windows::UI::Composition::ICompositionSurface> {
        let mut kept = self.ramp.borrow_mut();
        if let Some((_, _, surface)) = kept
            .as_ref()
            .filter(|k| k.0 == size && k.1 == self.generation)
        {
            return surface.cast();
        }
        let wide = w + 2 * soft;
        let row = (0..wide).flat_map(|x| {
            let from_end = x.min(wide - 1 - x) as f32 + 0.5;
            [(from_end / soft.max(1) as f32 * 255.).min(255.) as u8; 4]
        });
        let row: Vec<u8> = if soft == 0 {
            vec![255; wide as usize * 4]
        } else {
            row.collect()
        };
        let picture = crate::Node::leaf(
            wide,
            h,
            crate::Paint::Image {
                width: wide,
                height: h,
                bgra: row.repeat(h as usize).into(),
            },
        )?;
        let surface = self.ui.raster(&picture, 1.)?;
        let out = surface.cast();
        *kept = Some((size, self.generation, surface));
        out
    }
}

/// Hidden compositor proof of `sweep`: the edge is soft and moves letter by letter at an even
/// speed, what it passed is whole and what is ahead is empty, a pause holds it, and a new text
/// has to be swept again. Left to right and right to left.
#[test]
fn a_sweep_reveals_softly_and_evenly() -> Result<()> {
    use crate::{Kind, Node, Paint};
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    // Full blocks: a solid bar (faint seams apart) whose alpha is the mask's.
    let tree = |argb: u32| -> Result<Node> {
        let text = ui.label(
            "\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}",
            40.,
            600,
            400,
            false,
            argb,
        )?;
        let (w, h) = text.size();
        Node::leaf(w + 20, h + 20, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(10, 10, text.keyed(9))])
    };
    let first = tree(u32::MAX)?;
    let wide = (first.size().0 - 20) as f32;
    let m = moving();
    for rtl in [false, true] {
        let mut host = ui.host(Kind::Bar, &first, 100, false)?;
        let mut shot = Shot::new(&host)?;
        assert!(!host.swept(9));
        // Alpha of the row through the bar, in reading order.
        let row = |shot: &Shot| -> Vec<u8> {
            let y = (first.size().1 / 2) as f32;
            let mut a: Vec<u8> = (10..10 + wide as u32)
                .map(|x| shot.at(x as f32, y)[3])
                .collect();
            if rtl {
                a.reverse();
            }
            a
        };
        // The middle of the edge: everything lit, summed.
        let front = |a: &[u8]| a.iter().map(|&v| f32::from(v)).sum::<f32>() / 255.;
        host.sweep(9, &[(0., wide / 2.)], rtl, m)?;
        shot.run(&host, 150)?;
        assert!(host.swept(9));
        let a = row(&shot);
        let mid = wide as usize / 2;
        assert!(a[2..mid - 5].iter().all(|&v| v > 200), "passed: {a:?}");
        assert!(a[mid + 5..].iter().all(|&v| v < 5), "ahead: {a:?}");
        let edge = &a[mid - 4..mid + 4];
        assert!(edge.windows(2).all(|p| p[0] > p[1]), "soft edge: {edge:?}");
        assert!((front(&a) - wide / 2.).abs() < 1.5, "{}", front(&a));
        // A slow word, then a quick one.
        host.sweep(
            9,
            &[(0., -4.), (700., wide * 0.4), (1000., wide + 4.)],
            rtl,
            m,
        )?;
        let mut seen = vec![];
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(600) {
            shot.run(&host, 4)?;
            seen.push(front(&row(&shot)));
        }
        // The capture still brings a frame or more from before the restart.
        let seen: Vec<f32> = seen.into_iter().skip_while(|v| *v > wide * 0.3).collect();
        // Paused: it stands where it was, also after the same text is drawn again.
        host.sweep(9, &[(120., wide * 0.4)], rtl, m)?;
        shot.run(&host, 250)?;
        let held = front(&row(&shot));
        shot.run(&host, 150)?;
        assert!((front(&row(&shot)) - held).abs() < 0.5);
        assert!((held - wide * 0.4).abs() < 1.5, "{held}");
        assert!(
            seen.windows(2).all(|p| p[1] > p[0] - 0.6),
            "went back: {seen:?}"
        );
        let places: std::collections::BTreeSet<_> = seen.iter().map(|v| (v * 2.) as i32).collect();
        assert!(places.len() >= 12, "jumped: {seen:?}");
        host.animate_tree(tree(u32::MAX)?, m)?;
        assert!(host.swept(9), "the same text keeps its sweep");
        host.animate_tree(tree(0xfff0_f0ff)?, m)?;
        assert!(!host.swept(9), "a new text starts without one");
        // Reduce motion: the word ends at a hard edge.
        let still = Motion { fade: true, ..m };
        host.sweep(9, &[(0., wide / 2.)], rtl, still)?;
        shot.run(&host, 400)?;
        let a = row(&shot);
        assert!(a[2..mid - 1].iter().all(|&v| v > 200), "hard edge: {a:?}");
        assert!(a[mid + 2..].iter().all(|&v| v < 5), "hard edge: {a:?}");
    }
    Ok(())
}
#[test]
fn caret_x_finds_words_in_both_directions() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let label = |t: &str| ui.label(t, 17., 700, 400, false, u32::MAX);
    let text = "Stay until \u{1f9d1}\u{200d}\u{1f680} sky";
    let node = label(text)?;
    let xs: Vec<f32> = ["", "Stay ", "Stay until ", text]
        .iter()
        .map(|p| node.caret_x(p).expect("text"))
        .collect();
    assert!(xs[0] == 0. && xs.windows(2).all(|p| p[1] > p[0]), "{xs:?}");
    assert!((xs[3] - node.size().0 as f32).abs() <= 1.);
    let wide = node.fixed_width(300, crate::Align::Center)?;
    assert!(wide.caret_x("").is_some_and(|x| x > 20.));
    let arabic = "\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{643}";
    let node = label(arabic)?;
    let word = &arabic[..arabic.find(' ').unwrap_or(0) + 1];
    let (a, b) = (node.caret_x("").expect("x"), node.caret_x(word).expect("x"));
    assert!((a - node.size().0 as f32).abs() <= 1. && b < a, "{a} {b}");
    let end = node.caret_x(arabic).expect("x");
    assert!(end.abs() <= 1., "read to the left side: {end}");
    Ok(())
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
    host.ring(4, ring(0.75, 0.), m)?;
    host.clip_to(3, 0., 0., Curve::Linear, m)?;
    let f = *watch(&host, 120, &never)?.last().expect("frames");
    assert!(f.0 == 0 && f.1 == 0, "empty fill, clipped rect: {f:?}");
    // Three quarters: a quarter looks the same from 3 o'clock backwards.
    assert!(
        f.3 > 128 && f.4 > 128 && f.2 < 64,
        "clockwise from 12 o'clock: {f:?}"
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
    // The same times as a colour that grows: the layer is there or gone, never a mix of both.
    host.cycle(3, Loop::Grow, 0., 1., 15, true)?;
    let seen = watch(&host, 1100, &never)?;
    let mixed = seen.iter().filter(|f| (20..230).contains(&f.5)).count();
    assert!(seen.iter().any(|f| f.5 > 240) && seen.iter().any(|f| f.5 < 15));
    assert!(mixed <= 4, "see-through on the way: {mixed} {seen:?}");
    host.cycle(3, Loop::Grow, 0., 1., 15, false)?;
    watch(&host, 100, &never)?;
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

/// Where the matrix under `Host::tilt` should put a point given from the layer's
/// centre (Numerics row vectors: X turn, then Y turn, then the eye at `d`).
#[cfg(test)]
fn project([x, y]: [f32; 2], rx: f32, ry: f32, d: f32) -> [f32; 2] {
    let (y, z) = (y * rx.cos(), y * rx.sin());
    let (x, z) = (x * ry.cos() + z * ry.sin(), -x * ry.sin() + z * ry.cos());
    let w = 1. - z / d;
    [x / w, y / w]
}

/// The last captured frame of a hidden host: the visual tree, never the screen. A frame
/// with no opaque blue-ish pixel is skipped, so fixtures use colours with blue.
#[cfg(test)]
struct Shot {
    observer: crate::diagnostics::Observer,
    w: u32,
    px: Vec<u8>,
}
#[cfg(test)]
impl Shot {
    fn new(host: &crate::Host) -> Result<Self> {
        Ok(Self {
            observer: crate::diagnostics::Observer::proof(host)?,
            w: 0,
            px: Vec::new(),
        })
    }
    fn take(&mut self) -> Result<bool> {
        let (w, px) = (&mut self.w, &mut self.px);
        self.observer.inspect_fixture(None, |width, _, frame| {
            *w = width;
            px.clear();
            px.extend_from_slice(frame);
        })
    }
    fn run(&mut self, host: &crate::Host, ms: u64) -> Result<()> {
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(ms) {
            crate::Input::pump(&mut [])?;
            crate::Input::wait(host, std::time::Duration::from_millis(3))?;
            self.take()?;
        }
        Ok(())
    }
    /// BGRA of one pixel.
    fn at(&self, x: f32, y: f32) -> [u8; 4] {
        let i = (y as u32 * self.w + x as u32) as usize * 4;
        self.px[i..i + 4].try_into().unwrap_or_default()
    }
    /// Opaque pixels of one row or column.
    fn width(&self, y: f32) -> usize {
        (0..self.w)
            .filter(|&x| self.at(x as f32, y)[3] > 128)
            .count()
    }
    fn height(&self, x: f32) -> usize {
        let h = self.px.len() as u32 / 4 / self.w.max(1);
        (0..h).filter(|&y| self.at(x, y as f32)[3] > 128).count()
    }
    /// Each corner of the drawn shape is within 1.5 px of the computed one.
    fn corners(&self, centre: [f32; 2], half: [f32; 2], rx: f32, ry: f32, d: f32) -> Vec<String> {
        let mut wrong = Vec::new();
        for s in [[-1f32, -1.], [1., -1.], [-1., 1.], [1., 1.]] {
            let p = project([s[0] * half[0], s[1] * half[1]], rx, ry, d);
            let c = [centre[0] + p[0], centre[1] + p[1]];
            let inside = self.at(c[0] - s[0] * 1.5, c[1] - s[1] * 1.5)[3];
            let outside = self.at(c[0] + s[0] * 1.5, c[1] + s[1] * 1.5)[3];
            if inside <= 128 || outside >= 128 {
                wrong.push(format!("corner {s:?} at {c:?}: in {inside}, out {outside}"));
            }
        }
        wrong
    }
}

/// Step 1 of the 3D base: what a perspective matrix on one layer really draws.
#[test]
fn perspective_proof() -> Result<()> {
    use crate::{Kind, Node, Paint};
    use windows::UI::Composition::CompositionBackfaceVisibility;
    let ui = crate::Ui::new_proof()?;
    let square = |key, argb| -> Result<Node> {
        Ok(Node::leaf(
            100,
            100,
            Paint::Rect {
                argb,
                radius: 0.,
                border: None,
            },
        )?
        .keyed(key))
    };
    let tree = |kids| -> Result<Node> {
        Node::leaf(260, 200, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(kids)
    };
    // The engine's matrix, put on by hand: the proof does not use `tilt`.
    let install = |host: &crate::Host, id| lean_props(host.layer(id)?);
    for percent in [100u32, 200] {
        let s = percent as f32 / 100.;
        let host = ui.host(
            Kind::Bar,
            &tree(vec![
                (50, 50, square(2, 0xffff00ff)?),
                (
                    0,
                    0,
                    Node::leaf(
                        8,
                        8,
                        Paint::Rect {
                            argb: u32::MAX,
                            radius: 0.,
                            border: None,
                        },
                    )?
                    .keyed(9),
                ),
            ])?,
            percent,
            false,
        )?;
        let mut shot = Shot::new(&host)?;
        let (centre, half, d) = ([100. * s; 2], [50. * s; 2], 300. * s);
        shot.run(&host, 150)?;
        assert!(shot.corners(centre, half, 0., 0., d).is_empty());
        let p = install(&host, 2)?;
        for (rx, ry) in [(0.35f32, 0.), (0., 0.35), (0.19, -0.14)] {
            p.InsertScalar(h!("RX"), rx)?;
            p.InsertScalar(h!("RY"), ry)?;
            shot.run(&host, 150)?;
            let wrong = shot.corners(centre, half, rx, ry, d);
            assert!(wrong.is_empty(), "{percent}% {rx} {ry}: {wrong:?}");
        }
        // Real perspective: flattened or orthographic keeps the edges equal.
        p.InsertScalar(h!("RX"), 0.)?;
        p.InsertScalar(h!("RY"), 0.35)?;
        shot.run(&host, 150)?;
        let (left, right) = (
            shot.height(centre[0] - 40. * s),
            shot.height(centre[0] + 40. * s),
        );
        eprintln!("{percent}%: left edge {left} px, right edge {right} px");
        assert!(left as f32 > right as f32 + 6. * s, "{left} {right}");
        // Composes with a shift and a scale about the centre.
        p.InsertVector3(h!("Shift"), Vector3::new(10. * s, 0., 0.))?;
        let layer = host.layer(2)?;
        layer.SetCenterPoint(Vector3::new(half[0], half[1], 0.))?;
        layer.SetScale(Vector3::new(0.9, 0.9, 1.))?;
        shot.run(&host, 150)?;
        // The shift is inside the matrix, so the scale shrinks it too.
        let wrong = shot.corners(
            [centre[0] + 9. * s, centre[1]],
            [45. * s; 2],
            0.,
            0.35,
            0.9 * d,
        );
        assert!(wrong.is_empty(), "{percent}% shift and scale: {wrong:?}");
        layer.SetScale(Vector3::new(1., 1., 1.))?;
        p.InsertVector3(h!("Shift"), Vector3::default())?;
        // A face turned away: drawn mirrored by default, gone when hidden.
        p.InsertScalar(h!("RY"), std::f32::consts::PI)?;
        shot.run(&host, 150)?;
        let shown = shot.at(centre[0], centre[1])[3];
        layer.SetBackfaceVisibility(CompositionBackfaceVisibility::Hidden)?;
        shot.run(&host, 150)?;
        let hidden = shot.at(centre[0], centre[1])[3];
        eprintln!("{percent}%: back face alpha {shown} by default, {hidden} hidden");
        assert!(shown > 250);
    }
    // Text at rest is pixel identical with the matrix on it.
    {
        let label = ui.label("Perspective", 15., 600, 120, false, u32::MAX)?;
        let host = ui.host(
            Kind::Bar,
            &tree(vec![(20, 20, label.keyed(2))])?,
            100,
            false,
        )?;
        let mut shot = Shot::new(&host)?;
        shot.run(&host, 150)?;
        let before = shot.px.clone();
        install(&host, 2)?;
        shot.run(&host, 150)?;
        assert!(before.iter().any(|&b| b > 128));
        assert_eq!(before, shot.px, "the matrix at rest softened the text");
    }
    // Two layers: is it child order or depth that wins? Cyan is on top; the magenta
    // square's right half leans toward the eye through cyan's plane.
    {
        let kids = vec![
            (20, 50, square(2, 0xffff00ff)?),
            (90, 50, square(3, 0xff00ffff)?),
        ];
        let host = ui.host(Kind::Bar, &tree(kids)?, 100, false)?;
        let mut shot = Shot::new(&host)?;
        let p = install(&host, 2)?;
        p.InsertScalar(h!("RY"), -0.5)?;
        shot.run(&host, 150)?;
        let both = shot.at(105., 100.);
        eprintln!("overlap BGRA {both:?}");
        assert_eq!(both, [255, 255, 0, 255], "not child order");
    }
    // The compositor moves it without this thread, and its frame times.
    {
        let host = ui.host(
            Kind::Bar,
            &tree(vec![(50, 50, square(2, 0xffff00ff)?)])?,
            100,
            false,
        )?;
        let mut shot = Shot::new(&host)?;
        let p = install(&host, 2)?;
        shot.run(&host, 150)?;
        let c = host.layer(2)?.Compositor()?;
        let spin = c.CreateScalarKeyFrameAnimation()?;
        spin.InsertKeyFrame(0., 0.)?;
        spin.InsertKeyFrameWithEasingFunction(1., 1.2, &Curve::Linear.easing(&c)?)?;
        spin.SetDuration(time(
            800.,
            Motion::resolve(crate::Preset::Smooth, "p", |_| None, true, false, false),
        ))?;
        p.StartAnimation(h!("RY"), &spin)?;
        crate::Input::pump(&mut [])?;
        std::thread::sleep(std::time::Duration::from_millis(250));
        while shot.take()? {}
        let start = std::time::Instant::now();
        while !shot.take()? {
            assert!(start.elapsed().as_millis() < 300, "no frame while asleep");
        }
        let moving = shot.width(100.);
        shot.run(&host, 900)?;
        let end = shot.width(100.);
        eprintln!("untouched for 250 ms: {moving} px wide, at rest {end} px");
        assert!(moving < 97 && moving > end + 3, "{moving} {end}");

        let mut times = Vec::new();
        let counts = crate::diagnostics::composition_counts()?;
        p.StartAnimation(h!("RY"), &spin)?;
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(800) {
            crate::Input::pump(&mut [])?;
            crate::Input::wait(&host, std::time::Duration::from_millis(1))?;
            while let Some(t) = shot.observer.time()? {
                times.push(t);
            }
        }
        let now = crate::diagnostics::composition_counts()?;
        let mut gaps: Vec<f64> = times
            .windows(2)
            .map(|w| (w[1] - w[0]) as f64 / 1e4)
            .collect();
        gaps.sort_by(f64::total_cmp);
        assert!(gaps.len() > 4, "{times:?}");
        let average = gaps.iter().sum::<f64>() / gaps.len() as f64;
        eprintln!(
            "frames {}: average {average:.2} ms, p99 {:.2}, worst {:.2}; grid {:?}; counts {counts:?} to {now:?}",
            times.len(),
            gaps[(gaps.len() - 1) * 99 / 100],
            gaps[gaps.len() - 1],
            crate::diagnostics::refresh_grid(),
        );
    }
    Ok(())
}

/// A number that rolls again with no new text, and a line that changes while the last
/// reveal still runs: a text layer keeps one sprite, plus the outgoing one of a new text.
#[test]
fn repeated_reveals_leave_one_sprite() -> Result<()> {
    use crate::{Kind, Node, Paint};
    let ui = crate::Ui::new_proof()?;
    let tree = |text: &str| -> Result<Node> {
        let label = ui.label(text, 13., 400, 80, false, u32::MAX)?.keyed(9);
        Node::leaf(120, 40, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(0, 0, label)])
    };
    let mut host = ui.host(Kind::Bar, &tree("48")?, 100, false)?;
    let m = moving();
    let count = |host: &Host| host.layer(9)?.Children()?.Count();
    host.animate_tree(tree("50")?, m)?;
    host.reveal(9, true, m)?;
    assert_eq!(count(&host)?, 2, "new and outgoing");
    for _ in 0..3 {
        host.animate_tree(tree("50")?, m)?;
        host.reveal(9, true, m)?;
        assert_eq!(count(&host)?, 1);
    }
    // A new line while the last reveal still runs: it sits on top of the one leaving.
    for text in ["52", "54"] {
        host.animate_tree(tree(text)?, m)?;
        let current = host.layer(9)?.Children()?.First()?.Current()?;
        host.reveal_after_layout(9, m)?;
        assert_eq!(count(&host)?, 2);
        let children = host.layer(9)?.Children()?.First()?;
        children.MoveNext()?;
        assert!(children.Current()? == current, "the new text is on top");
    }
    Ok(())
}

#[cfg(test)]
fn moving() -> Motion {
    Motion {
        preset: crate::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    }
}
/// A solid square (key 2) on a transparent 260 x 200 root.
#[cfg(test)]
fn one_tile(side: u32, argb: u32) -> Result<crate::Node> {
    use crate::{Node, Paint};
    let tile = Node::leaf(
        side,
        side,
        Paint::Rect {
            argb,
            radius: 0.,
            border: None,
        },
    )?
    .keyed(2);
    Node::leaf(260, 200, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![(50, 50, tile)])
}

#[test]
fn tilt_reaches_the_pixels_and_respects_reduce_motion() -> Result<()> {
    use crate::{Kind, Node, Paint};
    let ui = crate::Ui::new_proof()?;
    let mut host = ui.host(Kind::Bar, &one_tile(100, 0xffff00ff)?, 100, false)?;
    let mut shot = Shot::new(&host)?;
    let m = moving();
    let still = [
        Motion { fade: true, ..m },
        Motion { live: false, ..m },
        Motion { instant: true, ..m },
    ];
    let (centre, half) = ([100.; 2], [50.; 2]);
    let square = |shot: &Shot| shot.corners(centre, half, 0., 0., 300.);
    let leaning = |shot: &Shot| shot.corners(centre, half, 0.19, -0.14, 300.);
    shot.run(&host, 150)?;
    // A layer that never leaned is left alone.
    for off in still {
        host.tilt(2, 0.19, -0.14, off)?;
    }
    host.tilt(2, 0., 0., m)?;
    let mut x = 0.;
    assert_ne!(
        host.layer(2)?
            .Properties()?
            .TryGetScalar(h!("RX"), &mut x)?,
        windows::UI::Composition::CompositionGetValueStatus::Succeeded
    );
    for off in still {
        host.tilt(2, 0.19, -0.14, m)?;
        shot.run(&host, 500)?;
        assert_eq!(leaning(&shot), Vec::<String>::new());
        host.tilt(2, 0.19, -0.14, off)?;
        shot.run(&host, 200)?;
        assert_eq!(square(&shot), Vec::<String>::new(), "{off:?}");
    }
    // The same lean again after it was cleared, then an arrival on top of it.
    host.tilt(2, 0.19, -0.14, m)?;
    host.arrive(2, [20., 0.], m)?;
    shot.run(&host, 900)?;
    assert_eq!(leaning(&shot), Vec::<String>::new());
    assert!(host.tilt(2, 0.6, 0., m).is_err());
    assert!(host.tilt(2, 0., f32::NAN, m).is_err());
    assert!(host.tilt(77, 0.1, 0., m).is_err());
    let plate = Node::leaf(
        100,
        100,
        Paint::Rect {
            argb: 0x40ffffff,
            radius: 10.,
            border: None,
        },
    )?
    .keyed(2)
    .material(Default::default());
    let mut host = ui.host(Kind::Popup, &plate, 100, false)?;
    assert!(host.tilt(2, 0.1, 0., m).is_err(), "a glass plate leaned");
    host.icon_depth(2, true, m)?;
    Ok(())
}

/// A repaint or a leave and return must not strand a leaning layer.
#[test]
fn tilt_survives_a_repaint() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let mut host = ui.host(Kind::Bar, &one_tile(100, 0xffff00ff)?, 100, false)?;
    let mut shot = Shot::new(&host)?;
    let m = moving();
    use crate::Kind;
    let square = |shot: &Shot| shot.corners([100.; 2], [50.; 2], 0., 0., 300.);
    let leaning = |shot: &Shot| shot.corners([100.; 2], [50.; 2], 0., 0.3, 300.);
    host.tilt(2, 0., 0.3, m)?;
    shot.run(&host, 500)?;
    assert_eq!(leaning(&shot), Vec::<String>::new());
    host.set_tree(one_tile(100, 0xff0000ff)?)?;
    shot.run(&host, 200)?;
    assert_eq!(leaning(&shot), Vec::<String>::new());
    host.tilt(2, 0., 0., m)?;
    shot.run(&host, 500)?;
    assert_eq!(square(&shot), Vec::<String>::new(), "stuck after a repaint");
    // Leaves, comes back during its exit, then is told to lie flat.
    host.tilt(2, 0., 0.3, m)?;
    shot.run(&host, 500)?;
    let empty = crate::Node::leaf(260, 200, crate::Paint::Empty)?
        .keyed(1)
        .transparent();
    host.animate_tree(empty, m)?;
    host.animate_tree(one_tile(100, 0xff0000ff)?, m)?;
    host.tilt(2, 0., 0., m)?;
    shot.run(&host, 700)?;
    assert_eq!(square(&shot), Vec::<String>::new(), "stuck after a return");
    Ok(())
}

#[test]
fn icon_depth_leans_with_perspective() -> Result<()> {
    use crate::Kind;
    let ui = crate::Ui::new_proof()?;
    // The real icon size at 200 %: the two sides must differ by 3 px or more.
    let mut host = ui.host(Kind::Bar, &one_tile(64, 0xffff00ff)?, 200, false)?;
    let mut shot = Shot::new(&host)?;
    let m = moving();
    shot.run(&host, 150)?;
    let centre = (50. + 32.) * 2.;
    let sides = |shot: &Shot| (shot.height(centre - 56.), shot.height(centre + 56.));
    assert_eq!(sides(&shot), (128, 128));
    host.icon_depth(2, true, m)?;
    shot.run(&host, 500)?;
    let (left, right) = sides(&shot);
    assert!(right >= left + 3, "no nearer side: {left} {right}");
    host.icon_depth(2, false, m)?;
    shot.run(&host, 600)?;
    assert_eq!(sides(&shot), (128, 128));
    Ok(())
}

#[test]
fn turn_swaps_faces_on_the_compositor() -> Result<()> {
    use crate::{Kind, Node, Paint};
    const RED: [u8; 4] = [0, 0, 255, 255];
    const BLUE: [u8; 4] = [255, 0, 0, 255];
    const WHITE: [u8; 4] = [255; 4];
    let ui = crate::Ui::new_proof()?;
    let face = |bgra: [u8; 4]| -> Result<Node> {
        let pixels: Vec<u8> = bgra.repeat(100 * 100);
        Ok(Node::leaf(
            100,
            100,
            Paint::Image {
                width: 100,
                height: 100,
                bgra: pixels.into(),
            },
        )?
        .keyed(2))
    };
    // A white marker keeps frames captured while the card is edge on (or red).
    let tree = |bgra| -> Result<Node> {
        let marker = Node::leaf(
            8,
            8,
            Paint::Rect {
                argb: u32::MAX,
                radius: 0.,
                border: None,
            },
        )?
        .keyed(9);
        Node::leaf(260, 200, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(50, 50, face(bgra)?), (0, 0, marker)])
    };
    let mut host = ui.host(Kind::Bar, &tree(RED)?, 100, false)?;
    let mut shot = Shot::new(&host)?;
    let m = moving();
    shot.run(&host, 150)?;
    // Width of the middle row and the colour at its centre, frame by frame.
    let watch = |shot: &mut Shot, host: &crate::Host, ms| -> Result<Vec<(usize, [u8; 4])>> {
        let mut seen = vec![];
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(ms) {
            crate::Input::pump(&mut [])?;
            crate::Input::wait(host, std::time::Duration::from_millis(3))?;
            if shot.take()? {
                seen.push((shot.width(100.), shot.at(100., 100.)));
            }
        }
        Ok(seen)
    };
    let narrow = |seen: &[(usize, [u8; 4])], old, new| {
        let first_new = seen.iter().position(|s| s.1 == new && s.0 > 0);
        assert!(seen.iter().any(|s| s.0 < 80 && s.1 == old), "old: {seen:?}");
        assert!(seen.iter().any(|s| s.0 < 80 && s.1 == new), "new: {seen:?}");
        let at = first_new.unwrap_or(seen.len());
        assert!(seen[at..].iter().all(|s| s.1 != old), "went back: {seen:?}");
        assert_eq!(seen.last(), Some(&(100, new)));
    };
    // Twice: the second turn must move too. Once about each axis.
    host.turn(2, Axis::Y, true, m, |h| h.replace(2, face(BLUE)?))?;
    let seen = watch(&mut shot, &host, 700)?;
    narrow(&seen, RED, BLUE);
    host.turn(2, Axis::Y, false, m, |h| h.replace(2, face(RED)?))?;
    let seen = watch(&mut shot, &host, 700)?;
    narrow(&seen, BLUE, RED);
    host.turn(2, Axis::X, true, m, |h| h.set_tree(tree(BLUE)?).map(drop))?;
    let mut tall = vec![];
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_millis(700) {
        crate::Input::pump(&mut [])?;
        crate::Input::wait(&host, std::time::Duration::from_millis(3))?;
        if shot.take()? {
            tall.push(shot.height(100.));
        }
    }
    assert!(tall.iter().any(|&h| h < 80), "no X turn: {tall:?}");
    assert_eq!(tall.last(), Some(&100));
    // The same face again is not turned.
    host.turn(2, Axis::Y, true, m, |h| h.set_tree(tree(BLUE)?).map(drop))?;
    let seen = watch(&mut shot, &host, 500)?;
    assert!(
        seen.iter().all(|s| s.0 == 100),
        "turned for nothing: {seen:?}"
    );
    // A second swap while turning: it keeps turning, changes to the newest face edge on and
    // never shows a blank one.
    host.turn(2, Axis::Y, true, m, |h| h.replace(2, face(RED)?))?;
    let mut seen = watch(&mut shot, &host, 80)?;
    host.turn(2, Axis::Y, true, m, |h| h.replace(2, face(WHITE)?))?;
    let after = watch(&mut shot, &host, 700)?;
    let first = after.iter().find(|s| s.1 == WHITE && s.0 > 0);
    assert!(first.is_some_and(|s| s.0 < 80), "popped: {after:?}");
    seen.extend(after);
    assert!(
        seen.iter().all(|s| s.0 < 20 || s.1[3] == 255),
        "blank: {seen:?}"
    );
    assert_eq!(seen.last(), Some(&(100, WHITE)));
    // Reduce motion, battery and instant: the content changes, nothing moves.
    let still = [
        (Motion { fade: true, ..m }, RED),
        (Motion { live: false, ..m }, BLUE),
        (Motion { instant: true, ..m }, RED),
    ];
    for (off, colour) in still {
        host.turn(2, Axis::Y, true, off, |h| h.replace(2, face(colour)?))?;
        let seen = watch(&mut shot, &host, 300)?;
        assert!(
            seen.iter().all(|s| *s == (100, colour)),
            "{off:?}: {seen:?}"
        );
        assert!(!seen.is_empty());
    }
    Ok(())
}
