//! Soft scroll edges: the grid's viewport is drawn through an alpha mask that fades the last
//! `len` DIP at the bottom, and at the top only once the grid has scrolled. All on the
//! compositor: the top fade follows the scroll offset through an expression, no frame work.
use glass_ui::Host;
use windows::{
    UI::{Color, Composition::*},
    core::{Result, h},
};
use windows_numerics::Vector2;

pub struct Fade {
    frame: ContainerVisual,
    strips: Vec<SpriteVisual>,
}
impl Fade {
    /// `view`: the viewport layer, `rows`: its scrolling content (as `Input::viewport`).
    /// Only the two `len` strips go through an offscreen copy (a whole-viewport copy is
    /// megabytes the compositor keeps after the window closes); the frame is clipped between them.
    pub fn attach(host: &Host, view: usize, rows: usize, len: f32) -> Result<Self> {
        let frame = host.layer(view)?.clone();
        let content = host.layer(rows)?.clone();
        let c = frame.Compositor()?;
        let size = frame.Size()?;
        let l = (len * host.scale()).min(size.Y * 0.5).round();
        let shown = Color {
            A: 255,
            R: 0,
            G: 0,
            B: 0,
        };
        let gone = Color { A: 0, ..shown };
        let mut strips = vec![];
        for (y, from, to) in [(0., gone, shown), (size.Y - l, shown, gone)] {
            // The content itself (the frame's clip would blank the copy), at its scrolled place.
            let surface = c.CreateVisualSurface()?;
            surface.SetSourceVisual(&content)?;
            surface.SetSourceSize(Vector2 { X: size.X, Y: l })?;
            let place = c.CreateExpressionAnimationWithExpression(h!(
                "Vector2(-rows.Offset.X, y - rows.Offset.Y)"
            ))?;
            place.SetReferenceParameter(h!("rows"), &content)?;
            place.SetScalarParameter(h!("y"), y)?;
            surface.StartAnimation(h!("SourceOffset"), &place)?;
            let source = c.CreateSurfaceBrushWithSurface(&surface)?;
            source.SetStretch(CompositionStretch::None)?;
            source.SetHorizontalAlignmentRatio(0.)?;
            source.SetVerticalAlignmentRatio(0.)?;
            let ramp = c.CreateLinearGradientBrush()?;
            ramp.SetStartPoint(Vector2 { X: 0., Y: 0. })?;
            ramp.SetEndPoint(Vector2 { X: 0., Y: 1. })?;
            let stops = ramp.ColorStops()?;
            let first = c.CreateColorGradientStopWithOffsetAndColor(0., from)?;
            stops.Append(&first)?;
            stops.Append(&c.CreateColorGradientStopWithOffsetAndColor(1., to)?)?;
            if y == 0. {
                // Opaque at rest; fades in over the first `len` of scrolling.
                first.SetColor(shown)?;
                let follow = c.CreateExpressionAnimationWithExpression(h!(
                    "ColorLerp(shown, gone, Clamp(-rows.Offset.Y / span, 0, 1))"
                ))?;
                follow.SetReferenceParameter(h!("rows"), &content)?;
                follow.SetColorParameter(h!("shown"), shown)?;
                follow.SetColorParameter(h!("gone"), gone)?;
                follow.SetScalarParameter(h!("span"), l)?;
                first.StartAnimation(h!("Color"), &follow)?;
            }
            let mask = c.CreateMaskBrush()?;
            mask.SetSource(&source)?;
            mask.SetMask(&ramp)?;
            let sprite = c.CreateSpriteVisual()?;
            sprite.SetBrush(&mask)?;
            sprite.SetSize(Vector2 { X: size.X, Y: l })?;
            let at = frame.Offset()?;
            sprite.SetOffset(windows_numerics::Vector3 { Y: at.Y + y, ..at })?;
            frame.Parent()?.Children()?.InsertAbove(&sprite, &frame)?;
            strips.push(sprite);
        }
        // The masked strips replace the frame's own edges on screen.
        let clip = c.CreateInsetClip()?;
        clip.SetTopInset(l)?;
        clip.SetBottomInset(l)?;
        frame.SetClip(&clip)?;
        Ok(Self { frame, strips })
    }
}
impl Drop for Fade {
    fn drop(&mut self) {
        // Back to the plain clip `Scroll` gives the frame.
        if let Ok(clip) = self.frame.Compositor().and_then(|c| c.CreateInsetClip()) {
            let _ = self.frame.SetClip(&clip);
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
