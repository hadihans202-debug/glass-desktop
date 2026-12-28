//! Compositor-only effects these screens add on top of glass-ui: sheet open/close,
//! the padlock's shackle drop, the trash squash and the wallpaper crossfade.
//! Reduced motion swaps movement for quick fades; "instant" sets the end state.
use crate::{BODY, Result};
use glass_ui::{Appear, Host, Motion, Preset, Transform};
use windows::{Foundation::TimeSpan, core::h};
use windows_numerics::Vector3;

fn span(ms: f32, m: Motion) -> TimeSpan {
    TimeSpan {
        Duration: (10_000. * ms / m.speed.clamp(0.5, 2.)) as i64,
    }
}
/// Start scales: a menu grows from its anchor (0.92), a sheet from 0.96 (spec).
pub const MENU: f32 = 0.92;
pub const SHEET: f32 = 0.96;
/// Before the first show: the menu or sheet starts slightly small and clear.
pub fn prepare(host: &Host, scale: f32) -> Result<()> {
    Ok(host.seed(BODY, scale, 0.)?)
}
/// Grow from the pivot (the click point) on a snappy spring while fading in.
pub fn open(host: &Host, pivot: [f32; 2], m: Motion) -> Result<Transform> {
    let mut t = host.anchored(BODY, pivot)?;
    t.press(1., m)?;
    t.opacity(1., m)?;
    Ok(t)
}
/// Out in 120 ms, the words before their glass, and shrink to 0.96; keep the window until
/// the batch's `Done` (pumped, see `cli::settle`).
pub fn close(host: &Host, t: &mut Transform, m: Motion) -> windows::core::Result<()> {
    let out = Appear {
        ms: 120.,
        scale: 1.,
        ..Appear::EXIT
    };
    host.leave(BODY, out, m)?;
    if !m.instant && !m.fade {
        t.press(0.96, m)?
    }
    Ok(())
}
#[test]
fn a_closing_sheet_takes_its_words_out_before_its_glass() -> Result<()> {
    let ui = glass_ui::Ui::new_proof()?;
    let words = crate::rect(40, 10, u32::MAX, 2.)?.keyed(9);
    let look = crate::Look::new(|_| None, 0x101014);
    let sheet = look.sheet(120, 80, 12., vec![(20, 20, words)])?;
    let host = ui.host(glass_ui::Kind::Popup, &sheet, 100, false)?;
    let fades = |id| -> Result<bool> {
        Ok(host
            .layer(id)?
            .TryGetAnimationController(h!("Opacity"))
            .is_ok())
    };
    let full = Motion {
        preset: Preset::Snappy,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    for m in [full, Motion { fade: true, ..full }] {
        host.seed(BODY, 1., 1.)?;
        host.seed(9, 1., 1.)?;
        assert!(!fades(9)? && !fades(BODY)?);
        let mut t = host.anchored(BODY, [0.5, 0.5])?;
        close(&host, &mut t, m)?;
        assert!(fades(9)?, "the words have a fade of their own");
        assert!(fades(BODY)?, "and the glass follows");
    }
    Ok(())
}
pub const CLOSE_MS: u64 = 140;
/// The owner's pick for Lock: the shackle drops shut on a bouncy spring.
pub fn shackle(host: &Host, m: Motion) -> windows::core::Result<()> {
    host.arrive(
        crate::menu::SHACKLE,
        [0., -4.],
        Motion {
            preset: Preset::Bouncy,
            ..m
        },
    )
}
/// The owner's pick for Trash: the item squashes down into the drop point and vanishes.
pub fn squash(host: &Host, id: usize, m: Motion) -> Result<()> {
    let v = host.layer(id)?;
    if m.instant {
        // seed, not SetOpacity: a default entrance on a fresh keyed layer would win.
        return Ok(host.seed(id, 1., 0.)?);
    }
    let c = v.Compositor()?;
    let fade = c.CreateScalarKeyFrameAnimation()?;
    if !m.fade {
        let size = v.Size()?;
        v.SetCenterPoint(Vector3::new(size.X / 2., size.Y, 0.))?;
        let s = c.CreateVector3KeyFrameAnimation()?;
        for (t, x, y) in [(0.3, 1.12, 0.6), (0.7, 0.5, 0.18), (1., 0.2, 0.02)] {
            s.InsertKeyFrame(t, Vector3::new(x, y, 1.))?;
        }
        s.SetDuration(span(320., m))?;
        v.StartAnimation(h!("Scale"), &s)?;
        fade.InsertKeyFrame(0.6, 1.)?;
    }
    fade.InsertKeyFrame(1., 0.)?;
    fade.SetDuration(span(if m.fade { 150. } else { 320. }, m))?;
    Ok(v.StartAnimation(h!("Opacity"), &fade)?)
}
/// The owner's pick for a wallpaper change: the old picture (on top) fades away.
pub fn crossfade(host: &Host, old: usize, m: Motion) -> Result<()> {
    let v = host.layer(old)?;
    if m.instant {
        return Ok(host.seed(old, 1., 0.)?);
    }
    let fade = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
    fade.InsertKeyFrame(0., 1.)?;
    fade.InsertKeyFrame(1., 0.)?;
    fade.SetDuration(span(if m.fade { 200. } else { 650. }, m))?;
    Ok(v.StartAnimation(h!("Opacity"), &fade)?)
}
/// Stay opaque while a row springs home, then fade as it lands.
pub fn fade_late(host: &Host, id: usize, ms: f32, m: Motion) -> Result<()> {
    let v = host.layer(id)?;
    let fade = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
    fade.InsertKeyFrame(0.55, 1.)?;
    fade.InsertKeyFrame(1., 0.)?;
    fade.SetDuration(span(ms, m))?;
    Ok(v.StartAnimation(h!("Opacity"), &fade)?)
}
/// Back to opaque from wherever a fade-out had got to.
pub fn fade_in(host: &Host, id: usize, m: Motion) -> Result<()> {
    let v = host.layer(id)?;
    if m.instant {
        v.StopAnimation(h!("Opacity"))?;
        return Ok(v.SetOpacity(1.)?);
    }
    let fade = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
    fade.InsertExpressionKeyFrame(0., h!("this.StartingValue"))?;
    fade.InsertKeyFrame(1., 1.)?;
    fade.SetDuration(span(140., m))?;
    Ok(v.StartAnimation(h!("Opacity"), &fade)?)
}
/// The 0.6 s hold ring, filled on the compositor (linear: it is a timer, not motion).
/// Dropping it removes the ring, which is how an early release cancels.
pub struct Ring {
    parent: windows::UI::Composition::VisualCollection,
    visual: windows::UI::Composition::ShapeVisual,
}
impl Drop for Ring {
    fn drop(&mut self) {
        let _ = self.parent.Remove(&self.visual);
    }
}
pub fn hold_ring(host: &Host, slot: usize, white: bool) -> Result<Ring> {
    use windows::UI::{Color, Composition::CompositionStrokeCap};
    use windows_numerics::Vector2;
    let layer = host.layer(slot)?;
    let c = layer.Compositor()?;
    let size = layer.Size()?;
    let s = host.scale();
    let geo = c.CreateEllipseGeometry()?;
    geo.SetCenter(Vector2::new(size.X / 2., size.Y / 2.))?;
    let r = size.X / 2. - 1.75 * s;
    geo.SetRadius(Vector2::new(r, r))?;
    geo.SetTrimEnd(0.)?;
    let shape = c.CreateSpriteShapeWithGeometry(&geo)?;
    let [a, rr, g, b] = if white {
        [255, 255, 255, 255]
    } else {
        [255, 7, 100, 196]
    };
    shape.SetStrokeBrush(&c.CreateColorBrushWithColor(Color {
        A: a,
        R: rr,
        G: g,
        B: b,
    })?)?;
    shape.SetStrokeThickness(2.5 * s)?;
    shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
    shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
    // The ellipse starts at 3 o'clock; turn it so the ring fills from 12.
    shape.SetCenterPoint(Vector2::new(size.X / 2., size.Y / 2.))?;
    shape.SetRotationAngleInDegrees(-90.)?;
    let visual = c.CreateShapeVisual()?;
    visual.SetSize(size)?;
    visual.Shapes()?.Append(&shape)?;
    let parent = layer.Children()?;
    parent.InsertAtTop(&visual)?;
    let fill = c.CreateScalarKeyFrameAnimation()?;
    fill.InsertKeyFrameWithEasingFunction(1., 1., &c.CreateLinearEasingFunction()?)?;
    fill.SetDuration(TimeSpan {
        Duration: crate::menu::HOLD_MS as i64 * 10_000,
    })?;
    geo.StartAnimation(h!("TrimEnd"), &fill)?;
    Ok(Ring { parent, visual })
}
/// Undo a squash (the move failed): the row grows back from wherever it got to.
pub fn unsquash(host: &Host, id: usize, m: Motion) -> Result<()> {
    let v = host.layer(id)?;
    if !m.instant {
        let s = v.Compositor()?.CreateVector3KeyFrameAnimation()?;
        s.InsertExpressionKeyFrame(0., h!("this.StartingValue"))?;
        s.InsertKeyFrame(1., Vector3::new(1., 1., 1.))?;
        s.SetDuration(span(240., m))?;
        v.StartAnimation(h!("Scale"), &s)?;
    } else {
        v.SetScale(Vector3::new(1., 1., 1.))?;
    }
    fade_in(host, id, m)
}
