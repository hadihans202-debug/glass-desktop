//! A plate with two sides: it turns over in real perspective to show its back. One spring on
//! one number moves the plate and swaps the faces, so turning round half way needs nothing else.
use crate::{Appear, Curve, Host, Motion, Node, Paint, Preset, Transform, effects, motion};
use windows::{
    UI::Composition::CompositionGetValueStatus,
    core::{HSTRING, Interface, Result, h},
};

/// "Over": 0 the front, 1 the back. "Turning" 0: no turn, the faces cross-fade. Past half way
/// the plate comes round from the other side, so the back is never mirrored. The eye is 3
/// widths away as in `effects::LEAN`; the plate shrinks just enough to stay in its rectangle.
const TURN: &HSTRING = h!(
    "Matrix4x4.CreateFromTranslation(Vector3(-this.Target.Size.X/2, -this.Target.Size.Y/2, 0)) \
     * Matrix4x4.CreateFromScale(1/(1 + p.Turning * Abs(Sin(p.Over * 3.14159265))/6)) \
     * Matrix4x4.CreateFromAxisAngle(Vector3(0,1,0), p.Turning * (p.Over < 0.5 ? p.Over : p.Over - 1) * 3.14159265) \
     * Matrix4x4(1,0,0,0, 0,1,0,0, 0,0,1,-1/(3*this.Target.Size.X), 0,0,0,1) \
     * Matrix4x4.CreateFromTranslation(Vector3(this.Target.Size.X/2 + p.Shift.X, this.Target.Size.Y/2 + p.Shift.Y, p.Shift.Z))"
);
const FRONT: &HSTRING = h!("p.Turning > 0.5 ? (p.Over < 0.5 ? 1 : 0) : 1 - p.Over");
const BACK: &HSTRING = h!("p.Turning > 0.5 ? (p.Over < 0.5 ? 0 : 1) : p.Over");

impl Node {
    /// This plate with its content as its front (`front`: the key of that layer, None: leave
    /// the front out) and `back` as its other side. `Host::turn_over` turns it.
    pub fn faces(mut self, front: Option<usize>, back: (usize, Self)) -> Result<Self> {
        let (w, h) = self.size();
        let plain = |n: Self, key| n.keyed(key).entering(Appear::NONE).leaving(Appear::NONE);
        let content = std::mem::take(&mut self.children);
        let mut sides = vec![];
        if let Some(key) = front {
            let mut side = plain(Self::leaf(w, h, Paint::Empty)?, key);
            side.children = content;
            sides.push((0, 0, side));
        }
        sides.push((0, 0, plain(back.1, back.0)));
        self.with_children(sides)
    }
}
impl Host<'_> {
    /// Turn plate `id` over to its back, or to its front again, from wherever it is and as fast
    /// as it already moves. The tree must hold both `faces` (their keys, front first). Reduce
    /// motion and simple battery cross-fade; `instant` just shows the other side. Only for a
    /// plate nothing else leans (`tilt` and `turn` own the same matrix).
    pub fn turn_over(
        &mut self,
        id: usize,
        faces: [usize; 2],
        back: bool,
        motion: Motion,
    ) -> Result<()> {
        let layer = self.layer(id)?.clone();
        let props = effects::shift(&layer)?;
        let mut over = 0.;
        if props.TryGetScalar(h!("Over"), &mut over)? != CompositionGetValueStatus::Succeeded {
            props.InsertScalar(h!("Over"), if back { 0. } else { 1. })?;
            props.InsertScalar(h!("Turning"), 1.)?;
            let matrix = layer
                .Compositor()?
                .CreateExpressionAnimationWithExpression(TURN)?;
            matrix.SetReferenceParameter(h!("p"), &props)?;
            layer.StartAnimation(h!("TransformMatrix"), &matrix)?;
        }
        for (key, shown) in faces.into_iter().zip([FRONT, BACK]) {
            // An instant return may find only one side left: that one is whole.
            if let Ok(face) = self.layer(key) {
                let a = layer
                    .Compositor()?
                    .CreateExpressionAnimationWithExpression(shown)?;
                a.SetReferenceParameter(h!("p"), &props)?;
                face.StartAnimation(h!("Opacity"), &a)?;
            }
        }
        let real = motion.live && !motion.instant && !motion.fade;
        props.InsertScalar(h!("Turning"), if real { 1. } else { 0. })?;
        motion::touch(false);
        if !self.leans.get(&id).is_some_and(|t| t.drives(&layer)) {
            self.leans.insert(id, Transform::owned(&layer)?);
        }
        let Some(t) = self.leans.get_mut(&id) else {
            return Ok(());
        };
        let to = if back { 1. } else { 0. };
        if real {
            let motion = Motion {
                preset: Preset::Gentle,
                ..motion
            };
            return t.over(&props, to, Some(motion));
        }
        t.over(&props, to, None)?;
        effects::glide(&props.cast()?, h!("Over"), to, 150., Curve::Out, motion)
    }
}

/// Hidden compositor proof: a glass plate half way over is a trapezoid inside its own
/// rectangle, shows one side at a time, turns back from there, and lies flat at the end.
#[test]
fn a_plate_turns_over_in_perspective_and_back() -> Result<()> {
    use crate::{Input, Kind, Material, diagnostics::Observer};
    use std::time::{Duration, Instant};
    const RED: u32 = 0xffe02078;
    const BLUE: u32 = 0xff2030e0;
    let ui = crate::Ui::new_proof()?;
    let face = |argb| {
        Node::leaf(
            200,
            120,
            Paint::Rect {
                argb,
                radius: 0.,
                border: None,
            },
        )
    };
    let plate = || -> Result<Node> {
        Node::leaf(
            200,
            120,
            Paint::Rect {
                argb: 0xff202020,
                radius: 0.,
                border: None,
            },
        )?
        .keyed(1)
        .material(Material::default())
        .transparent()
        .with_children(vec![(0, 0, face(RED)?.keyed(2))])
    };
    let both = || plate()?.faces(Some(10), (11, face(BLUE)?));
    let live = Motion {
        preset: Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    // Hold the plate at one point of its turn and read the picture.
    #[derive(Debug)]
    struct Seen {
        left: usize,
        right: usize,
        width: usize,
        /// The narrowest frame on the way here.
        thin: usize,
        red: usize,
        blue: usize,
    }
    let mut host = ui.host(Kind::Bar, &plate()?, 100, false)?;
    let mut at = Observer::proof(&host)?;
    // (A still picture sends no new frame: the last one stands.)
    let (mut w, mut px) = (0usize, vec![]);
    let mut look = |host: &Host, ms: u64| -> Result<Seen> {
        let (start, mut thin) = (Instant::now(), usize::MAX);
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(3))?;
            at.inspect_fixture(None, |width, _, frame| {
                w = width as usize;
                px = frame.to_vec();
                let y = px.len() / 4 / w / 2 * w;
                thin = thin.min((0..w).filter(|x| px[(y + x) * 4 + 3] > 200).count());
            })?;
        }
        let h = px.len() / 4 / w.max(1);
        let is = |x: usize, y: usize, c: usize| px[(y * w + x) * 4 + c] > 150;
        let solid = |x: usize| (0..h).filter(|&y| px[(y * w + x) * 4 + 3] > 200).count();
        let columns: Vec<_> = (0..w).filter(|&x| solid(x) > 4).collect();
        let (a, b) = (columns[0], columns[columns.len() - 1]);
        let count = |c| {
            (0..w * h)
                .filter(|i| is(i % w, i / w, c) && !is(i % w, i / w, 2 - c))
                .count()
        };
        Ok(Seen {
            left: solid(a + 2),
            right: solid(b - 2),
            width: b - a + 1,
            thin,
            red: count(2),
            blue: count(0),
        })
    };
    let flat = look(&host, 150)?;
    assert!(flat.width >= 199 && flat.red > 20_000, "{flat:?}");

    host.animate_tree(both()?, live)?;
    let done = host.batched(|h| h.turn_over(1, [10, 11], true, live))?;
    // As it really runs: narrower for a while, then whole again and blue.
    let back = look(&host, 1200)?;
    assert!(done.finished());
    assert!(back.thin < 150, "it turned: {back:?}");
    assert!(
        back.width >= 199 && back.blue > 20_000 && back.red == 0,
        "{back:?}"
    );

    // The same matrix held still, both halves.
    let props = host.layer(1)?.Properties()?;
    for (over, front) in [(0.25f32, true), (0.4, true), (0.6, false), (0.75, false)] {
        props.InsertScalar(h!("Over"), over)?;
        let seen = look(&host, 150)?;
        eprintln!("{over}: {seen:?}");
        // The near edge keeps its height, the far one is shorter: perspective, and no
        // pixel is cut off by the window.
        let (near, far) = if front {
            (seen.left, seen.right)
        } else {
            (seen.right, seen.left)
        };
        assert!((117..=120).contains(&near), "{over}: {seen:?}");
        assert!(far + 15 < near, "{over}: {seen:?}");
        assert!(seen.width < 170, "{over}: {seen:?}");
        assert_eq!(seen.red > 100, front, "{over}: {seen:?}");
        assert_eq!(seen.blue > 100, !front, "{over}: {seen:?}");
    }
    // Asked back in the middle of a turn, it lands on its front, flat.
    host.turn_over(1, [10, 11], false, live)?;
    look(&host, 60)?;
    host.turn_over(1, [10, 11], true, live)?;
    look(&host, 60)?;
    host.turn_over(1, [10, 11], false, live)?;
    let front = look(&host, 1200)?;
    assert!(
        front.red == flat.red && front.width == flat.width,
        "{front:?}"
    );

    // Reduce motion: the sides fade over each other and the plate never moves.
    let still = Motion {
        live: false,
        fade: true,
        ..live
    };
    host.turn_over(1, [10, 11], true, still)?;
    let faded = look(&host, 400)?;
    assert!(faded.thin >= 199 && faded.blue > 20_000, "{faded:?}");
    // Cut short (a game starts): flat and whole at once.
    host.turn_over(1, [10, 11], false, live)?;
    host.turn_over(
        1,
        [10, 11],
        false,
        Motion {
            instant: true,
            ..still
        },
    )?;
    let cut = look(&host, 150)?;
    assert!(cut.red == flat.red && cut.width == flat.width, "{cut:?}");
    Ok(())
}
