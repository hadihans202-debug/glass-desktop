//! Soft scroll edges: the rows of a list melt over the last `len` DIP under its top edge
//! and at its bottom edge, through a real alpha mask. No top fade at the top of the list, no
//! bottom fade at its end. All on the compositor: the colours follow the scroll offset and the
//! strips follow the frame through expressions, so nothing runs per frame.
use crate::Host;
use windows::{
    UI::{Color, Composition::*},
    core::{Interface, Result, h},
};
use windows_numerics::{Vector2, Vector3};

pub struct Fade {
    frame: ContainerVisual,
    rows: ContainerVisual,
    size: Vector2,
    at: Vector3,
    /// Height of each strip (px); 0 where the list does not scroll, with no strips.
    len: f32,
    scrolls: bool,
    clipped: bool,
    strips: Vec<SpriteVisual>,
    /// The bottom strip's copy of the rows, to move with it (`keep_inside_foot`).
    bottom: Option<CompositionVisualSurface>,
}
fn overflows(frame: &ContainerVisual, rows: &ContainerVisual) -> Result<bool> {
    Ok(rows.Size()?.Y > frame.Size()?.Y + 0.5)
}
impl Fade {
    /// `view`: the viewport layer, `rows`: its scrolling content (as `Input::viewport`),
    /// `len`: the fade's height (DIP). Only the two strips go through an offscreen copy; the
    /// frame is clipped between them. A list that does not scroll gets nothing.
    pub fn attach(host: &Host, view: usize, rows: usize, len: f32) -> Result<Self> {
        let mut fade = Self::strips(host, view, rows, len)?;
        if !fade.strips.is_empty() {
            clip(&fade.frame, fade.len)?;
            fade.clipped = true;
        }
        Ok(fade)
    }
    /// The strips alone, for a surface that owns the frame's clip: it insets top and bottom
    /// by [`Fade::inset`], every time it sets that clip.
    pub fn strips(host: &Host, view: usize, rows: usize, len: f32) -> Result<Self> {
        let frame = host.layer(view)?.clone();
        let content = host.layer(rows)?.clone();
        let size = frame.Size()?;
        let at = frame.Offset()?;
        let scrolls = overflows(&frame, &content)?;
        let l = (len * host.scale()).min(size.Y * 0.5).round();
        let (mut strips, mut copy) = (vec![], None);
        if scrolls && l >= 1. {
            let parent = frame.Parent()?.Children()?;
            for bottom in [false, true] {
                let (sprite, surface) = strip(&frame, &content, l, bottom)?;
                parent.InsertAbove(&sprite, &frame)?;
                strips.push(sprite);
                copy = bottom.then_some(surface);
            }
        }
        Ok(Self {
            len: if strips.is_empty() { 0. } else { l },
            frame,
            rows: content,
            size,
            at,
            scrolls,
            clipped: false,
            strips,
            bottom: copy,
        })
    }
    /// The inset (px, as `InsetClip` takes it) the owner of the frame's clip adds to its top
    /// and its bottom: the strips draw those rows. 0 with no strips.
    pub fn inset(&self) -> f32 {
        self.len
    }
    /// The bottom strip only as far down as `glass` (a sibling of the frame) has come: its
    /// live bottom edge cuts it while a panel is still growing to the list's foot.
    pub fn keep_inside(&self, glass: &ContainerVisual) -> Result<()> {
        let Some(foot) = self.strips.get(1) else {
            return Ok(());
        };
        let c = foot.Compositor()?;
        let clip = c.CreateInsetClip()?;
        let cut = c.CreateExpressionAnimationWithExpression(
            &"Max(0, f.Offset.Y + f.Size.Y - p.Offset.Y - p.Size.Y)".into(),
        )?;
        cut.SetReferenceParameter(h!("f"), &self.frame)?;
        cut.SetReferenceParameter(h!("p"), glass)?;
        clip.StartAnimation(h!("BottomInset"), &cut)?;
        foot.SetClip(&clip)
    }
    /// [`Fade::keep_inside`] for a list whose frame is still on its way: the bottom strip stands
    /// at `foot`, the list's final lower edge on the panel (px), not at the moving frame's, and
    /// `glass` still cuts it. Call again whenever the foot changes.
    pub fn keep_inside_foot(&self, glass: &ContainerVisual, foot: f32) -> Result<()> {
        let (Some(strip), Some(surface)) = (self.strips.get(1), &self.bottom) else {
            return Ok(());
        };
        let c = strip.Compositor()?;
        let bind = |target: &CompositionObject, key: &windows::core::HSTRING, text: &str| {
            let e = c.CreateExpressionAnimationWithExpression(&text.into())?;
            e.SetReferenceParameter(h!("f"), &self.frame)?;
            e.SetReferenceParameter(h!("rows"), &self.rows)?;
            e.SetReferenceParameter(h!("p"), glass)?;
            e.SetScalarParameter(h!("foot"), foot)?;
            e.SetScalarParameter(h!("l"), self.len)?;
            target.StartAnimation(key, &e)
        };
        let on: CompositionObject = strip.cast()?;
        bind(
            &on,
            h!("Offset"),
            "Vector3(f.Offset.X, foot - l, f.Offset.Z)",
        )?;
        bind(
            &on,
            h!("CenterPoint"),
            "Vector3(f.CenterPoint.X, f.CenterPoint.Y - (foot - l - f.Offset.Y), f.CenterPoint.Z)",
        )?;
        bind(
            &surface.cast()?,
            h!("SourceOffset"),
            "Vector2(-rows.Offset.X, foot - l - f.Offset.Y - rows.Offset.Y)",
        )?;
        let clip = c.CreateInsetClip()?;
        bind(
            &clip.cast()?,
            h!("BottomInset"),
            "Max(0, foot - p.Offset.Y - p.Size.Y)",
        )?;
        strip.SetClip(&clip)
    }
    /// Still right for these layers: the same ones, at the same size and place, scrolling or
    /// not as before, and the strips still there (a plate that mounted anew drops them).
    /// Otherwise drop it and attach again.
    pub fn fits(&self, host: &Host, view: usize, rows: usize) -> bool {
        let now = || -> Result<bool> {
            let (frame, content) = (host.layer(view)?, host.layer(rows)?);
            Ok(*frame == self.frame
                && *content == self.rows
                && frame.Size()? == self.size
                && frame.Offset()? == self.at
                && overflows(frame, content)? == self.scrolls
                && self.strips.iter().all(|s| s.Parent().is_ok()))
        };
        now().unwrap_or(false)
    }
}
fn clip(frame: &ContainerVisual, inset: f32) -> Result<()> {
    let clip = frame.Compositor()?.CreateInsetClip()?;
    clip.SetTopInset(inset)?;
    clip.SetBottomInset(inset)?;
    frame.SetClip(&clip)
}
fn strip(
    frame: &ContainerVisual,
    rows: &ContainerVisual,
    l: f32,
    bottom: bool,
) -> Result<(SpriteVisual, CompositionVisualSurface)> {
    let c = frame.Compositor()?;
    let shown = Color {
        A: 255,
        R: 0,
        G: 0,
        B: 0,
    };
    let gone = Color { A: 0, ..shown };
    let k = f32::from(u8::from(bottom));
    // Every expression reads the live frame and rows: a panel that resizes or a list that
    // grows keeps the strips on its edges.
    let bind = |target: &CompositionObject, key: &windows::core::HSTRING, text: &str| {
        let e = c.CreateExpressionAnimationWithExpression(&text.into())?;
        e.SetReferenceParameter(h!("f"), frame)?;
        e.SetReferenceParameter(h!("rows"), rows)?;
        e.SetScalarParameter(h!("k"), k)?;
        e.SetScalarParameter(h!("l"), l)?;
        e.SetColorParameter(h!("shown"), shown)?;
        e.SetColorParameter(h!("gone"), gone)?;
        target.StartAnimation(key, &e)
    };
    // The content itself (the frame's clip would blank the copy), at its scrolled place.
    let surface = c.CreateVisualSurface()?;
    surface.SetSourceVisual(rows)?;
    surface.SetSourceSize(Vector2 {
        X: frame.Size()?.X,
        Y: l,
    })?;
    bind(
        &surface.cast()?,
        h!("SourceOffset"),
        "Vector2(-rows.Offset.X, (f.Size.Y - l) * k - rows.Offset.Y)",
    )?;
    let source = c.CreateSurfaceBrushWithSurface(&surface)?;
    source.SetStretch(CompositionStretch::None)?;
    source.SetHorizontalAlignmentRatio(0.)?;
    source.SetVerticalAlignmentRatio(0.)?;
    let ramp = c.CreateLinearGradientBrush()?;
    ramp.SetStartPoint(Vector2 { X: 0., Y: 0. })?;
    ramp.SetEndPoint(Vector2 { X: 0., Y: 1. })?;
    let stops = ramp.ColorStops()?;
    // The outer stop is the faded one: clear only while rows lie beyond that edge.
    let outer = c.CreateColorGradientStopWithOffsetAndColor(k, shown)?;
    let inner = c.CreateColorGradientStopWithOffsetAndColor(1. - k, shown)?;
    let (first, second) = if bottom {
        (&inner, &outer)
    } else {
        (&outer, &inner)
    };
    stops.Append(first)?;
    stops.Append(second)?;
    bind(
        &outer.cast()?,
        h!("Color"),
        if bottom {
            "ColorLerp(shown, gone, Clamp((rows.Size.Y - f.Size.Y + rows.Offset.Y) / l, 0, 1))"
        } else {
            "ColorLerp(shown, gone, Clamp(-rows.Offset.Y / l, 0, 1))"
        },
    )?;
    let mask = c.CreateMaskBrush()?;
    mask.SetSource(&source)?;
    mask.SetMask(&ramp)?;
    let sprite = c.CreateSpriteVisual()?;
    sprite.SetBrush(&mask)?;
    sprite.SetSize(Vector2 {
        X: frame.Size()?.X,
        Y: l,
    })?;
    let on: CompositionObject = sprite.cast()?;
    bind(
        &on,
        h!("Offset"),
        "Vector3(f.Offset.X, f.Offset.Y + (f.Size.Y - l) * k, f.Offset.Z)",
    )?;
    bind(&on, h!("Opacity"), "f.Opacity")?;
    bind(&on, h!("Scale"), "f.Scale")?;
    bind(
        &on,
        h!("CenterPoint"),
        "Vector3(f.CenterPoint.X, f.CenterPoint.Y - (f.Size.Y - l) * k, f.CenterPoint.Z)",
    )?;
    Ok((sprite, surface))
}
impl Drop for Fade {
    fn drop(&mut self) {
        // Back to the plain clip `Scroll` gives the frame (a clip that is not ours stays).
        if self.clipped {
            let _ = clip(&self.frame, 0.);
        }
        for sprite in &self.strips {
            if let Ok(parent) = sprite.Parent()
                && let Ok(children) = parent.Children()
            {
                let _ = children.Remove(sprite);
            }
            let _ = sprite.Close();
        }
    }
}

/// Hidden compositor proof: two strips above a list that scrolls, none on one that does not;
/// the rows step down to clear at an edge with more beyond it and stay whole at an end.
#[test]
fn rows_melt_only_at_an_edge_with_more_beyond() -> Result<()> {
    use crate::{Input, Kind, Node, Paint, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = crate::Ui::new_proof()?;
    let tree = |tall: u32| -> Result<Node> {
        let rows = Node::leaf(
            80,
            tall,
            Paint::Rect {
                argb: u32::MAX,
                radius: 0.,
                border: None,
            },
        )?
        .keyed(3);
        // (A scrolling child is taller than its viewport: placed by hand.)
        let mut view = Node::leaf(80, 100, Paint::Empty)?.keyed(2);
        view.children.push(rows);
        let mut root = Node::leaf(80, 100, Paint::Empty)?.keyed(1).transparent();
        // Stands for the glass the list lies on: it ends 8 px above the list's foot.
        root.children
            .push(Node::leaf(80, 92, Paint::Empty)?.keyed(4));
        root.children.push(view);
        Ok(root)
    };
    let still = ui.host(Kind::Bar, &tree(100)?, 100, false)?;
    let none = Fade::attach(&still, 2, 3, 16.)?;
    assert!(none.strips.is_empty() && none.inset() == 0. && none.fits(&still, 2, 3));
    drop((none, still));

    let host = ui.host(Kind::Bar, &tree(300)?, 100, false)?;
    let frame = host.layer(2)?.clone();
    let beside = || frame.Parent()?.Children()?.Count();
    let was = beside()?;
    let fade = Fade::attach(&host, 2, 3, 16.)?;
    assert_eq!((fade.strips.len(), fade.inset()), (2, 16.));
    assert_eq!(beside()?, was + 2);
    assert!(fade.fits(&host, 2, 3));
    assert_eq!(frame.Clip()?.cast::<InsetClip>()?.TopInset()?, 16.);

    // Alpha down the middle column, at the top and then scrolled to the middle.
    let mut observer = Observer::proof(&host)?;
    let path = std::env::temp_dir().join("glass-ui-fade-proof.png");
    let mut column = |scrolled: f32| -> Result<Vec<u8>> {
        host.layer(3)?.SetOffset(Vector3::new(0., -scrolled, 0.))?;
        let mut seen = vec![];
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(400) {
            Input::pump(&mut [])?;
            Input::wait(&host, Duration::from_millis(3))?;
            observer.inspect_bar(&path, |w, h, px| {
                seen = (0..h.min(100))
                    .map(|y| px[((y * w + 40) * 4 + 3) as usize])
                    .collect();
            })?;
        }
        Ok(seen)
    };
    let top = column(0.)?;
    assert!(
        top[2] > 250 && top[50] > 250,
        "no top fade at the top: {top:?}"
    );
    assert!(top[99] < 40 && top[91] > 60 && top[91] < 200, "{top:?}");
    let middle = column(100.)?;
    assert!(middle[0] < 40 && middle[99] < 40, "both edges: {middle:?}");
    assert!(middle[50] > 250, "{middle:?}");
    assert!(middle[..16].is_sorted(), "a smooth step down: {middle:?}");
    let end = column(200.)?;
    assert!(
        end[99] > 250 && end[0] < 40,
        "no bottom fade at the end: {end:?}"
    );

    fade.keep_inside(host.layer(4)?)?;
    let grown = column(200.)?;
    assert!(
        grown[86] > 250 && grown[95] < 40,
        "nothing under the glass's edge: {grown:?}"
    );
    // B92: a foot above the frame's bottom (the list is still on its way down to it): the
    // bottom strip ends there and fades there. (The clip's owner ends the frame above it.)
    fade.keep_inside_foot(host.layer(4)?, 80.)?;
    frame.Clip()?.cast::<InsetClip>()?.SetBottomInset(36.)?;
    let up = column(100.)?;
    assert!(
        up[66..76].is_sorted_by(|a, b| a >= b) && up[64] > 200 && up[79] < 40,
        "fades into the foot: {up:?}"
    );
    frame.Clip()?.cast::<InsetClip>()?.SetBottomInset(16.)?;
    // A mount that emptied the parent takes the strips along: not the same fade any more.
    frame.Parent()?.Children()?.Remove(&fade.strips[0])?;
    assert!(!fade.fits(&host, 2, 3));

    drop(fade);
    assert_eq!(beside()?, was);
    assert_eq!(frame.Clip()?.cast::<InsetClip>()?.TopInset()?, 0.);
    Ok(())
}
