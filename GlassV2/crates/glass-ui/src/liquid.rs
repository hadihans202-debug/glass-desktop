//! Compositor-only live glass. Each Ui owns one bounded, device-local cache.
//! Optional panel sample at open only. Never used for library windows or animation frames.
mod bend;
pub(crate) mod sample;
use crate::{Node, Paint, Ui, blur};
use glass_sys::tint;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};
use windows::{
    Graphics::{Effects::IGraphicsEffect, IGeometrySource2D, IGeometrySource2D_Impl},
    System::Power::*,
    UI::{
        Color,
        Composition::{Effects::SceneLightingEffect, *},
        ViewManagement::*,
    },
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::*, *},
        System::WinRT::Graphics::Direct2D::*,
    },
    core::*,
};
use windows_numerics::{Vector2, Vector3};

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct Style {
    pub wash: u32,
    pub frosted: bool,
    pub squircle: bool,
    pub active: bool,
}
#[derive(Default)]
pub(crate) struct Materials {
    pub(crate) proof: bool,
    #[cfg(test)]
    test_edges: bool,
    settings: std::cell::OnceCell<UISettings>,
    factory: std::cell::OnceCell<ID2D1Factory>,
    pub(crate) created: std::cell::Cell<u64>,
    lens: RefCell<Option<CompositionEffectFactory>>,
    filters: RefCell<HashMap<(u8, bool), CompositionEffectFactory>>,
    lighting: RefCell<Option<CompositionEffectFactory>>,
    maps: RefCell<HashMap<Profile, Maps>>,
    masks: RefCell<HashMap<MaskKey, CompositionSurfaceBrush>>,
}
/// Corner radius (px), squircle, border kind (see `rect_alpha`).
type MaskKey = (u32, bool, Option<bool>);
#[derive(Default)]
pub(crate) struct Lighting {
    pub(crate) refract: Lens,
    lights: Option<(AmbientLight, DistantLight)>,
    tune: Option<Rc<Tune>>,
}
/// The parts of a mounted plate that follow its glass level t (0 liquid, 1 frosted), so a level
/// change sets a few compositor properties: no remount, no new window, no surface.
#[derive(Default)]
struct Tune {
    /// `None`: fixed at mount by the old `glass_material` (`Style::frosted`).
    surface: Option<tint::Surface>,
    t: Cell<f32>,
    root: Option<ContainerVisual>,
    body: Option<CompositionPropertySet>,
    wash: Option<(CompositionColorBrush, u32)>,
    lens: Vec<Plane>,
    stack: Option<Visual>,
    plate: bool,
    // Same physical corner as the nine-grid mask, including its radius limit.
    corner: (u32, bool),
    sample: RefCell<Option<SpriteVisual>>,
    sampled_at: Cell<f32>,
    attachment: Cell<Option<sample::Attached>>,
    rim: Option<Visual>,
    milk: Option<Visual>,
    light: Option<Visual>,
    line: Option<Visual>,
}
// Leave more of the backdrop intact through the liquid half of the
// slider. The endpoints and full-frost fallback stay independent of tint.
fn diffusion(t: f32) -> (f32, u8, f32) {
    let q = t * t;
    (
        3.5 + 26.5 * q,
        (14. + 70. * q).round() as u8,
        q * (0.55 + 0.45 * t),
    )
}
#[test]
fn liquid_ramp_is_monotone_and_preserves_full_frost() {
    assert_eq!(diffusion(0.), (3.5, 14, 0.));
    assert_eq!(diffusion(1.), (30., 84, 1.));
    for i in 0..100 {
        let a = diffusion(i as f32 / 100.);
        let b = diffusion((i + 1) as f32 / 100.);
        assert!(a.0 <= b.0 && a.1 <= b.1 && a.2 <= b.2);
    }
}
fn plate_amount(surface: Option<tint::Surface>, depth: u8, frost: f32) -> f32 {
    if matches!(surface, Some(tint::Surface::Dock | tint::Surface::Menus)) {
        (1. - frost) * f32::from(depth.min(100)) / 100.
    } else {
        0.
    }
}
// Keep the extra layer bounded even at 200% scaling. No window capture.
fn plate_fits(size: Vector2, scale: f32) -> bool {
    size.X >= 96. * scale && size.Y >= 28. * scale && size.X * size.Y <= 4_194_304.
}
thread_local! {static GAME_CHECK:Cell<Option<(std::time::Instant,bool)>>=const{Cell::new(None)};}
fn game_active() -> bool {
    if let Some((at, active)) = GAME_CHECK.get()
        && at.elapsed() < std::time::Duration::from_millis(500)
    {
        return active;
    }
    let active = glass_sys::desktop::game_foreground();
    GAME_CHECK.set(Some((std::time::Instant::now(), active)));
    active
}
/// Same effective lens strength for the plate and its controls.
pub fn optical_mix() -> f32 {
    let surface = tint::drawing();
    if tint::lens_strength() == 0
        || !matches!(surface, Some(tint::Surface::Dock | tint::Surface::Menus))
        || !on_mains()
        || game_active()
    {
        return 0.;
    }
    plate_amount(
        surface,
        tint::lens_strength(),
        f32::from(tint::thread_level().unwrap_or(0)) / 100.,
    )
}
pub(crate) fn optical_cap(cap: u8, icons: bool) -> u8 {
    let k = optical_mix();
    // Icon tint already tracks the slider. A constant ceiling turned most
    // of the slider into a dead zone, even on a clear Dock.
    let target = if icons {
        (u16::from(cap) * 8 / 19) as u8
    } else if cap == Node::MENU_TINT_CAP {
        165
    } else {
        156
    };
    cap - ((cap.saturating_sub(target) as f32) * k).round() as u8
}
// The bitmap already incorporates both the frost level and lens strength.
// Reapplying settings must not multiply the frost attenuation a second time.
fn sample_opacity(amount: f32, captured: f32) -> f32 {
    if captured > 0. {
        (amount / captured).clamp(0., 1.)
    } else {
        0.
    }
}
#[test]
fn same_tint_keeps_the_original_sample_opacity() {
    for surface in [tint::Surface::Dock, tint::Surface::Menus] {
        for frost in [0., 0.25, 0.5, 0.99] {
            let captured = plate_amount(Some(surface), 75, frost);
            assert_eq!(sample_opacity(captured, captured), 1.);
            assert_eq!(sample_opacity(captured * 0.5, captured), 0.5);
            assert_eq!(sample_opacity(0., captured), 0.);
        }
    }
    assert_eq!(sample_opacity(0., 0.), 0.);
}
fn plate_diffusion(t: f32, amount: f32) -> (f32, u8, f32) {
    let (blur, wash, milk) = diffusion(t);
    (
        // At high optical strength keep the native backdrop visible through
        // the whole plate. Text contrast and the sampling gate stay independent.
        blur * (1. - 0.58 * amount),
        (f32::from(wash) * (1. - 0.65 * amount)).round() as u8,
        milk * (1. - 0.60 * amount),
    )
}
#[test]
fn full_plate_strength_preserves_frost_and_libraries() {
    use tint::Surface::*;
    let (blur, wash, milk) = plate_diffusion(0., 1.);
    assert!((1.0..=1.5).contains(&blur) && wash <= 5 && milk == 0.);
    for s in [Apps, Games, Bar] {
        assert_eq!(plate_amount(Some(s), 100, 0.), 0.);
    }
    for s in [Dock, Menus] {
        assert_eq!(plate_amount(Some(s), 100, 1.), 0.);
        for t in [0., 0.5, 1.] {
            let mut previous = diffusion(t);
            for depth in 0..=100 {
                let next = plate_diffusion(t, plate_amount(Some(s), depth, t));
                if depth == 0 || t == 1. {
                    assert_eq!(next, diffusion(t));
                }
                assert!(
                    next.0 > 0.
                        && next.0 <= previous.0
                        && next.1 <= previous.1
                        && next.2 <= previous.2
                );
                previous = next;
            }
            if t < 1. {
                assert!(previous.0 < diffusion(t).0);
            }
        }
    }
}
impl Tune {
    fn apply(&self, t: f32) -> Result<()> {
        self.t.set(t);
        // Blur and milk ease in: a linear ramp already looks frosted by the middle.
        let depth = tint::lens_strength();
        let amount = if depth > 0 && self.body.is_some() && on_mains() {
            plate_amount(self.surface, depth, t)
        } else {
            0.
        };
        if !tint::lens_sample() || amount == 0. {
            self.clear_sample();
        } else if let Some(sprite) = self.sample.borrow().as_ref() {
            sprite.SetOpacity(sample_opacity(amount, self.sampled_at.get()))?;
        }
        let (blur, wash, milk) = plate_diffusion(t, amount);
        if let Some(body) = &self.body {
            body.InsertScalar(h!("Blur.BlurAmount"), blur)?;
        }
        if let Some((brush, rgb)) = &self.wash {
            brush.SetColor(crate::native::rgba(
                (rgb & 0xffffff) | u32::from(wash) << 24,
            ))?;
        }
        let show = |v: &Option<Visual>, opacity: f32| -> Result<()> {
            if let Some(v) = v {
                v.SetOpacity(opacity)?;
                v.SetIsVisible(opacity > 0.)?;
            }
            Ok(())
        };
        show(&self.stack, if self.plate { amount.sqrt() } else { 1. - t })?;
        let rim = if self.stack.is_some() {
            0.05 * t
        } else {
            0.52 - 0.47 * t
        };
        show(&self.rim, rim)?;
        show(&self.milk, milk)?;
        show(&self.light, 0.22 - 0.06 * t + 0.16 * amount)?;
        show(&self.line, 0.78 - 0.53 * t + 0.18 * amount)?;
        match &self.root {
            Some(root) => self.resize(root.Size()?),
            None => Ok(()),
        }
    }
    fn resize(&self, size: Vector2) -> Result<()> {
        let k = if self.plate {
            plate_amount(self.surface, tint::lens_strength(), self.t.get())
        } else {
            1. - self.t.get()
        };
        for plane in &self.lens {
            plane.resize(size, k)?;
        }
        Ok(())
    }
}
thread_local! {
    static PLATES: RefCell<Vec<Weak<Tune>>> = const { RefCell::new(Vec::new()) };
    static SEEN: Cell<u32> = const { Cell::new(0) };
}
/// The glass level (or slider) moved since this thread last looked: retune its live plates.
pub(crate) fn follow() {
    let now = tint::generation();
    if SEEN.replace(now) == now {
        return;
    }
    PLATES.with_borrow_mut(|plates| {
        plates.retain(|plate| {
            let Some(tune) = plate.upgrade() else {
                return false;
            };
            if let Some(surface) = tune.surface {
                let _ = tune.apply(f32::from(tint::glass_level(surface)) / 100.);
            }
            true
        })
    });
}
/// The level a plate mounts at: its thread's surface level, else the old frosted flag.
fn strength(style: Style) -> (Option<tint::Surface>, f32) {
    match tint::drawing() {
        Some(s) => (Some(s), f32::from(tint::glass_level(s)) / 100.),
        None => (None, if style.frosted { 1. } else { 0. }),
    }
}
/// On a thread with a glass level, one (liquid) rim geometry serves every level.
fn geometry(style: Style) -> Style {
    Style {
        frosted: style.frosted && tint::drawing().is_none(),
        ..style
    }
}
const BANDS: usize = 4;
thread_local! {static SUPPLY:std::cell::Cell<Option<(std::time::Instant,bool)>>=const{std::cell::Cell::new(None)};}
pub(crate) fn invalidate_supply() {
    SUPPLY.set(None);
}
#[test]
fn unplug_evicts_cached_power() {
    SUPPLY.set(Some((std::time::Instant::now(), true)));
    invalidate_supply();
    assert!(SUPPLY.get().is_none())
}
pub(crate) fn on_mains() -> bool {
    // One power query per UI thread per second, shared by all mounted plates.
    use std::time::{Duration, Instant};
    SUPPLY.with(|cache| {
        if let Some((stamp, ac)) = cache.get()
            && stamp.elapsed() < Duration::from_secs(1)
        {
            return ac;
        }
        let ac = PowerManager::PowerSupplyStatus().is_ok_and(|v| v == PowerSupplyStatus::Adequate);
        cache.set(Some((Instant::now(), ac)));
        ac
    })
}
thread_local! {static SHINE:std::cell::Cell<Option<(std::time::Instant,bool)>>=const{std::cell::Cell::new(None)};}
/// Settings > Appearance "Glass highlights" (`highlights`, on unless 0/false/off): the lit,
/// specular layer on every glass plate. Read at most every 2 s per UI thread; applies to
/// plates mounted after the change (the next open of a menu or panel).
pub(crate) fn highlights() -> bool {
    use std::time::{Duration, Instant};
    SHINE.with(|cache| {
        if let Some((stamp, on)) = cache.get()
            && stamp.elapsed() < Duration::from_secs(2)
        {
            return on;
        }
        let on = shine_on(&glass_sys::settings_text());
        cache.set(Some((Instant::now(), on)));
        on
    })
}
fn shine_on(settings: &str) -> bool {
    !settings
        .lines()
        .filter_map(|l| l.split_once('='))
        .any(|(k, v)| k.trim() == "highlights" && matches!(v.trim(), "0" | "false" | "off"))
}
#[test]
fn highlights_key() {
    assert!(shine_on("") && shine_on("highlights=1\r\n") && shine_on("x_highlights=0"));
    assert!(!shine_on("a=1\r\nhighlights=0\r\n") && !shine_on("highlights = off"));
}

// Scale about the plate center. Limit depth on narrow pills so the
// shoulders cannot fold over one another during interrupted resizes.
fn refraction(size: Vector2, depth: f32) -> windows_numerics::Matrix3x2 {
    let d = depth.min(size.X.min(size.Y) * 0.32);
    windows_numerics::Matrix3x2 {
        M11: 1. + 2. * d / size.X.max(1.),
        M12: 0.,
        M21: 0.,
        M22: 1. + 2. * d / size.Y.max(1.),
        M31: -d,
        M32: -d,
    }
}
impl Lighting {
    pub(crate) fn resize(&self, size: Vector2) -> Result<()> {
        self.tune.as_ref().map_or(Ok(()), |tune| tune.resize(size))
    }
    pub(crate) fn glow(&self, value: f32, motion: crate::Motion) -> Result<()> {
        if !(0.0..=1.).contains(&value) {
            return Err(E_INVALIDARG.into());
        }
        let Some((_, key)) = &self.lights else {
            return Ok(());
        };
        let end = 0.94 + value * 0.31;
        if motion.instant {
            key.StopAnimation(h!("Intensity"))?;
            return key.SetIntensity(end);
        }
        let animation = key.Compositor()?.CreateScalarKeyFrameAnimation()?;
        animation.InsertKeyFrame(1., end)?;
        animation.SetDuration(motion.fade_duration())?;
        key.StartAnimation(h!("Intensity"), &animation)
    }
}
impl Drop for Lighting {
    fn drop(&mut self) {
        if let Some((ambient, key)) = self.lights.take() {
            // Release compositor targets before retiring a plate or replacing its maps.
            let _ = ambient.Targets().and_then(|targets| targets.RemoveAll());
            let _ = key.Targets().and_then(|targets| targets.RemoveAll());
            let _ = ambient.Close();
            let _ = key.Close();
        }
    }
}
#[derive(Hash, Eq, PartialEq, Clone, Copy)]
struct Profile {
    radius: u32,
    rim: u32,
    frosted: bool,
    continuous: bool,
    refract: Lens,
}
#[derive(Clone)]
struct Maps {
    bands: Vec<(Edge, CompositionNineGridBrush, f32)>,
    normals: CompositionNineGridBrush,
    body: CompositionNineGridBrush,
    rim: CompositionNineGridBrush,
    line: CompositionNineGridBrush,
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Lens {
    #[default]
    Off,
    Pill,
    Edges,
    /// One isolated backdrop plane. The mask fades between the original
    /// background and its magnified sample across the whole plate.
    Plate,
}

fn policy(small: bool, frosted: bool, enabled: bool, game: bool) -> Lens {
    if frosted {
        Lens::Off
    } else if small {
        Lens::Pill
    } else if enabled && !game {
        Lens::Edges
    } else {
        Lens::Off
    }
}
// Keep large native layers out of the refraction path. Adjust only
// properties of the existing full plate, with no extra render targets.
pub(crate) fn refracts(size: Vector2, scale: f32, style: Style) -> Lens {
    policy(
        size.X.min(size.Y) <= 96. * scale,
        geometry(style).frosted,
        false,
        false,
    )
}
pub(crate) fn live_lens(size: Vector2, scale: f32, style: Style, proof: bool) -> Lens {
    // Only generated fixtures can compare all three strategies. Never
    // change the user's settings or force a live surface to use a lens.
    if proof && size.X.min(size.Y) > 96. * scale && !geometry(style).frosted {
        match std::env::var("GLASS_PROOF_LENS").as_deref() {
            Ok("off") => return Lens::Off,
            Ok("full") => return Lens::Pill,
            Ok("edges") => return Lens::Edges,
            _ => {}
        }
    }
    if on_mains() {
        if !proof {
            sample::warm();
        }
        let (surface, frost) = strength(style);
        // A single plane did not displace the calibration stripes at 200% DPI.
        // Keep that experiment out of desktop windows until pixel and frame proof pass.
        if proof
            && plate_amount(surface, tint::lens_strength(), frost) > 0.
            && plate_fits(size, scale)
            && !game_active()
        {
            return Lens::Plate;
        }
        refracts(size, scale, style)
    } else {
        Lens::Off
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Edge {
    Whole,
    Top,
    Bottom,
    Left,
    Right,
}
impl Edge {
    fn rect(self, size: Vector2, width: f32) -> (Vector2, Vector2) {
        let (w, h) = (size.X, size.Y);
        let d = width.min((w.min(h) * 0.5).floor());
        let (x, y, a, b) = match self {
            Self::Whole => (0., 0., w, h),
            Self::Top => (0., 0., w, d),
            Self::Bottom => (0., h - d, w, d),
            Self::Left => (0., d, d, h - 2. * d),
            Self::Right => (w - d, d, d, h - 2. * d),
        };
        (Vector2::new(x, y), Vector2::new(a, b))
    }
}
fn local_lens(size: Vector2, depth: f32, at: Vector2) -> windows_numerics::Matrix3x2 {
    let mut m = refraction(size, depth);
    m.M31 += at.X * (m.M11 - 1.);
    m.M32 += at.Y * (m.M22 - 1.);
    m
}
struct Plane {
    visual: LayerVisual,
    props: CompositionPropertySet,
    edge: Edge,
    width: f32,
    depth: f32,
}
impl Plane {
    fn resize(&self, size: Vector2, k: f32) -> Result<()> {
        let (at, extent) = self.edge.rect(size, self.width);
        if self.edge != Edge::Whole {
            self.visual.SetSize(extent)?;
            self.visual.SetOffset(Vector3::new(at.X, at.Y, 0.))?;
        }
        self.props.InsertMatrix3x2(
            h!("Lens.TransformMatrix"),
            local_lens(size, self.depth * k, at),
        )
    }
}
// A DWM thumbnail is composed outside the visual subtree. Match its HWND
// to the same physical contour once, without rebuilding it during the fade.
pub(crate) fn thumbnail_rows(size: Vector2, radius: f32, scale: f32) -> Vec<[u32; 4]> {
    let p = Profile::new(
        size,
        radius * scale,
        scale,
        Style {
            squircle: true,
            ..Default::default()
        },
    );
    let (w, h) = (size.X.round() as u32, size.Y.round() as u32);
    let half = Vector2::new(size.X / 2., size.Y / 2.);
    let mut rows = Vec::new();
    let mut top = 0;
    for y in 0..p.radius.min(h / 2) {
        let inset = (0..p.radius)
            .find(|x| p.distance(*x as f32 + 0.5 - half.X, y as f32 + 0.5 - half.Y, half) <= 0.)
            .unwrap_or(p.radius)
            .min(w / 2);
        if inset == 0 {
            break;
        }
        rows.push([inset, y, w - 2 * inset, 1]);
        rows.push([inset, h - y - 1, w - 2 * inset, 1]);
        top += 1;
    }
    rows.push([0, top, w, h - 2 * top]);
    rows
}
impl Profile {
    fn new(size: Vector2, radius: f32, scale: f32, style: Style) -> Self {
        let style = geometry(style);
        let limit = size.X.min(size.Y) * 0.5;
        let continuous = style.squircle && radius < limit * 0.7;
        let radius = if continuous { radius * 1.25 } else { radius };
        Self {
            radius: radius.min(limit).round().clamp(0., 128.) as u32,
            rim: (scale * if style.frosted { 2. } else { 11. })
                .round()
                .clamp(1., (limit * 0.60).floor().clamp(1., 32.)) as u32,
            frosted: style.frosted,
            refract: refracts(size, scale, style),
            continuous,
        }
    }
    // Signed distance to V1's rounded box. Exponent four for continuous
    // corners. Straight segments are preserved when the nine-grid stretches.
    fn distance(self, x: f32, y: f32, half: Vector2) -> f32 {
        let radius = self.radius as f32;
        let a = x.abs() - half.X + radius;
        let b = y.abs() - half.Y + radius;
        let (u, v) = (a.max(0.), b.max(0.));
        let corner = if self.continuous {
            (u.powi(4) + v.powi(4)).sqrt().sqrt()
        } else {
            u.hypot(v)
        };
        corner + a.max(b).min(0.) - radius
    }
    fn edge(self, x: f32, y: f32, half: Vector2) -> (f32, f32, Vector2) {
        let d = self.distance(x, y, half);
        let dx = self.distance(x + 0.5, y, half) - self.distance(x - 0.5, y, half);
        let dy = self.distance(x, y + 0.5, half) - self.distance(x, y - 0.5, half);
        let length = dx.hypot(dy).max(1e-6);
        let edge = (1. + d / self.rim as f32).clamp(0., 1.);
        (d, edge, Vector2::new(dx / length, dy / length))
    }
    fn pixels(self) -> [Vec<u8>; 4 + BANDS] {
        let side = self.side();
        let half = Vector2::new(side as f32 * 0.5, side as f32 * 0.5);
        let mut planes = std::array::from_fn::<_, { 4 + BANDS }, _>(|i| {
            if i >= 4 + self.band_count() {
                return Vec::new();
            }
            Vec::with_capacity((4 * side * side) as usize)
        });
        let byte = |x: f32| (255. * x.clamp(0., 1.)).round() as u8;
        for y in 0..side {
            for x in 0..side {
                let (d, e, n) = self.edge(x as f32 + 0.5 - half.X, y as f32 + 0.5 - half.Y, half);
                let alpha = (0.5 - d).clamp(0., 1.);
                let k = 0.92 * e;
                let z = (1. - k * k).sqrt();
                planes[0].extend([
                    byte(0.5 + z * 0.5),
                    byte(0.5 - n.Y * k * 0.5),
                    byte(0.5 + n.X * k * 0.5),
                    255,
                ]);
                planes[1].extend([byte(alpha); 4]);
                planes[2].extend([byte(alpha * e); 4]);
                let line = alpha * (1.5 + d).clamp(0., 1.);
                let weight = -n.Y * 0.85 - n.X * 0.55;
                // A narrow reflection on the shoulder, falling to zero
                // inside. The straight sides stay quiet on a stretched mask.
                let glint = if self.frosted {
                    0.
                } else {
                    let shoulder = (1. - ((e - 0.88) / 0.32).abs()).max(0.);
                    alpha * shoulder.powi(2) * (0.04 + 0.31 * weight.abs().powi(4))
                };
                let strength = if self.refract == Lens::Off { 1. } else { 0.72 };
                let a = byte((line * (0.16 + 0.34 * weight.abs()) + glint) * strength);
                let c = if weight > 0. { a } else { a / 2 };
                planes[3].extend([c, c, c, a]);
                if self.refract != Lens::Off {
                    // A convex shoulder blends adjacent magnifications. Its
                    // center has no displacement, including on stretched grids.
                    let count = self.band_count();
                    // Zero slope at the inner join prevents a visible seam on pale backdrops.
                    let depth = e * e * (3. - 2. * e) * count as f32;
                    let depth = if self.refract == Lens::Plate {
                        0.38 + 0.62 * depth
                    } else {
                        depth
                    };
                    for (i, band) in planes[4..4 + count].iter_mut().enumerate() {
                        band.extend([byte(alpha * (depth - i as f32).clamp(0., 1.)); 4]);
                    }
                }
            }
        }
        planes
    }
    fn band_count(self) -> usize {
        match self.refract {
            Lens::Off => 0,
            Lens::Pill => BANDS,
            Lens::Edges => 2,
            Lens::Plate => 1,
        }
    }
    fn side(self) -> u32 {
        2 * self.radius.max(self.rim) + 3
    }
    fn strip_width(self) -> u32 {
        // Allow the transformed brush to read past the visible shoulder.
        self.radius.max((self.rim * 23).div_ceil(10) + 1)
    }
    fn raster(self, ui: &Ui, c: &Compositor) -> Result<Maps> {
        let grid = |p: Profile, bgra: Vec<u8>, hollow: bool| -> Result<_> {
            let side = p.side();
            let n = Node::leaf(
                side,
                side,
                Paint::Image {
                    width: side,
                    height: side,
                    bgra: bgra.into(),
                },
            )?;
            let source = c.CreateSurfaceBrushWithSurface(&ui.raster(&n, 1.)?)?;
            let brush = c.CreateNineGridBrush()?;
            source.SetStretch(CompositionStretch::Fill)?;
            brush.SetInsets(p.radius.max(p.rim) as f32)?;
            brush.SetIsCenterHollow(hollow)?;
            brush.SetSource(&source)?;
            Ok(brush)
        };
        // All planes share the same capsule radius. Only the relief
        // depth uses the narrow rim. The stretch band stays flat.
        let [normals, body, rim, line, bands @ ..] = self.pixels();
        let mut fields = Vec::new();
        for (i, band) in bands.into_iter().take(self.band_count()).enumerate() {
            let depth = self.rim as f32 * 1.20 * (i + 1) as f32 / self.band_count() as f32;
            if matches!(self.refract, Lens::Pill | Lens::Plate) {
                fields.push((
                    Edge::Whole,
                    grid(self, band, self.refract == Lens::Pill)?,
                    depth,
                ));
                continue;
            }
            // Crop the cached contour, padding only the inner side with
            // transparent pixels. Side strips repeat the straight middle row.
            let side = self.side();
            let inset = self.radius.max(self.rim);
            let width = self.strip_width();
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                let horizontal = matches!(edge, Edge::Top | Edge::Bottom);
                let (w, h) = if horizontal {
                    (side, width)
                } else {
                    (width, 1)
                };
                let mut pixels = vec![0u8; (w * h * 4) as usize];
                for y in 0..h {
                    for x in 0..w {
                        let d = match edge {
                            Edge::Top => y,
                            Edge::Bottom => h - y - 1,
                            Edge::Left => x,
                            _ => w - x - 1,
                        };
                        if d >= inset {
                            continue;
                        }
                        let (sx, sy) = if horizontal { (x, d) } else { (d, side / 2) };
                        let src = ((sy * side + sx) * 4) as usize;
                        let dst = ((y * w + x) * 4) as usize;
                        pixels[dst..dst + 4].copy_from_slice(&band[src..src + 4]);
                    }
                }
                let node = Node::leaf(
                    w,
                    h,
                    Paint::Image {
                        width: w,
                        height: h,
                        bgra: pixels.into(),
                    },
                )?;
                let source = c.CreateSurfaceBrushWithSurface(&ui.raster(&node, 1.)?)?;
                source.SetStretch(CompositionStretch::Fill)?;
                let mask = c.CreateNineGridBrush()?;
                if horizontal {
                    mask.SetInsetsWithValues(inset as f32, 0., inset as f32, 0.)?;
                }
                mask.SetSource(&source)?;
                fields.push((edge, mask, depth));
            }
        }
        Ok(Maps {
            bands: fields,
            normals: grid(self, normals, false)?,
            body: grid(self, body, false)?,
            rim: grid(self, rim, true)?,
            line: grid(self, line, true)?,
        })
    }
}

/// Coverage of a rounded (or squircle) rect of corner `radius` px filling a
/// `2 * (radius + 1) + 1` px square mask (`2 * radius + 1` for a fill), one byte
/// per pixel. `border`: a 1 px line on the edge; `Some(false)` keeps only its inner
/// half (the rect was clipped to its own outline), `Some(true)` the whole line
/// inside the mask (curves show both halves, straight edges the inner one).
fn rect_alpha(radius: u32, continuous: bool, border: Option<bool>) -> Vec<u8> {
    let side = 2 * (radius + u32::from(border.is_some())) + 1;
    let p = Profile {
        radius,
        rim: 1,
        frosted: false,
        continuous,
        refract: Lens::Off,
    };
    let half = Vector2::new(side as f32 * 0.5, side as f32 * 0.5);
    let c = |v: u32| v as f32 + 0.5 - side as f32 * 0.5;
    let mut out = Vec::with_capacity((side * side) as usize);
    for y in 0..side {
        for x in 0..side {
            let d = p.distance(c(x), c(y), half);
            // Pixel [d - 0.5, d + 0.5] against the inside (d < 0) or the line.
            let a = match border {
                None => 0.5 - d,
                Some(outer) => (d + 0.5).min(if outer { 0.5 } else { 0. }) - (d - 0.5).max(-0.5),
            };
            out.push((255. * a.clamp(0., 1.)).round() as u8);
        }
    }
    out
}
#[test]
fn rect_masks() {
    // Fill: straight edges are solid to the last pixel, corners fade.
    let fill = rect_alpha(4, false, None);
    assert_eq!(fill.len(), 81);
    assert_eq!((fill[4], fill[36], fill[40]), (255, 255, 255));
    assert!(fill[0] < 40);
    // Border: the outermost pixel row at half strength, nothing further in.
    let ring = rect_alpha(4, false, Some(false));
    assert_eq!(ring.len(), 121);
    assert_eq!((ring[5], ring[55], ring[16], ring[60]), (128, 128, 0, 0));
    // An unclipped border is the same on straight edges, stronger around curves.
    let whole = rect_alpha(4, false, Some(true));
    assert_eq!((whole[5], whole[55], whole[16]), (128, 128, 0));
    assert!(whole[11 + 1] > ring[11 + 1]);
    // Square corners still get the band in the edge pieces.
    assert_eq!(
        rect_alpha(0, false, Some(false)),
        vec![128, 128, 128, 128, 0, 128, 128, 128, 128]
    );
    // A squircle corner is fuller than a circular one of the same radius.
    let squircle = rect_alpha(8, true, None);
    let circle = rect_alpha(8, false, None);
    assert!(squircle[2 * 17 + 2] > circle[2 * 17 + 2]);
}
fn layer(
    c: &Compositor,
    root: &ContainerVisual,
    source: &CompositionBrush,
    mask: Option<&CompositionNineGridBrush>,
    opacity: f32,
) -> Result<SpriteVisual> {
    let visual = c.CreateSpriteVisual()?;
    visual.SetRelativeSizeAdjustment(Vector2::new(1., 1.))?;
    visual.SetOpacity(opacity)?;
    if let Some(map) = mask {
        let brush = c.CreateMaskBrush()?;
        brush.SetSource(source)?;
        brush.SetMask(map)?;
        visual.SetBrush(&brush)?;
    } else {
        visual.SetBrush(source)?
    }
    root.Children()?.InsertAtTop(&visual)?;
    Ok(visual)
}
fn color(c: &Compositor, rgb: u32, alpha: u8) -> Result<CompositionBrush> {
    c.CreateColorBrushWithColor(Color {
        R: (rgb >> 16) as u8,
        G: (rgb >> 8) as u8,
        B: rgb as u8,
        A: alpha,
    })?
    .cast()
}
/// Glass needs Windows' transparency effects and no energy saver running. Plugged in,
/// Windows reports the saver `Disabled` (not `Off`): that once made every live panel
/// opaque slate whenever the laptop was on the charger.
fn glass_allowed(transparency: bool, saver: Result<EnergySaverStatus>) -> bool {
    transparency && saver.is_ok_and(|s| s != EnergySaverStatus::On)
}
#[test]
fn glass_on_the_charger() {
    assert!(glass_allowed(true, Ok(EnergySaverStatus::Disabled)));
    assert!(glass_allowed(true, Ok(EnergySaverStatus::Off)));
    assert!(!glass_allowed(true, Ok(EnergySaverStatus::On)));
    assert!(!glass_allowed(false, Ok(EnergySaverStatus::Off)));
}
impl Materials {
    fn settings(&self) -> Result<&UISettings> {
        if self.settings.get().is_none() {
            let _ = self.settings.set(UISettings::new()?);
        }
        self.settings.get().ok_or(E_FAIL.into())
    }
    pub(crate) fn light_theme(&self) -> bool {
        self.settings()
            .and_then(|s| s.GetColorValue(UIColorType::Background))
            .is_ok_and(|v| v.G > 127)
    }
    pub(crate) fn effects(&self) -> bool {
        glass_allowed(
            self.settings()
                .and_then(|s| s.AdvancedEffectsEnabled())
                .unwrap_or(false),
            PowerManager::EnergySaverStatus(),
        )
    }
    pub(crate) fn outline(
        &self,
        c: &Compositor,
        size: Vector2,
        radius: f32,
        scale: f32,
        style: Style,
    ) -> Result<Option<CompositionPathGeometry>> {
        let profile = Profile::new(size, radius, scale, style);
        if !profile.continuous {
            return Ok(None);
        }
        if self.factory.get().is_none() {
            // SAFETY: one multithreaded path factory shared by all plates in this Ui.
            let factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)? };
            let _ = self.factory.set(factory);
        }
        continuous_path(
            self.factory.get().ok_or(E_FAIL)?,
            c,
            size,
            profile.radius as f32,
        )
        .map(Some)
    }
    pub(crate) fn clear(&self) {
        self.maps.borrow_mut().clear();
        self.masks.borrow_mut().clear();
        self.filters.borrow_mut().clear();
        self.lighting.borrow_mut().take();
        self.lens.borrow_mut().take();
    }
    /// Corner radius (px) and squircle flag a `Rect` paint is drawn with, as the
    /// plate maps and the D2D raster decide them.
    pub(crate) fn rect_corner(
        size: Vector2,
        radius: f32,
        scale: f32,
        squircle: bool,
    ) -> (u32, bool) {
        let style = Style {
            squircle,
            ..Default::default()
        };
        let p = Profile::new(size, radius, scale, style);
        (p.radius, p.continuous)
    }
    /// A `Rect` paint's fill (or `border`, see `rect_alpha`) as a nine-grid alpha
    /// mask, rasterised once per corner. Masked sprites replace vector shapes: DWM
    /// tessellates shapes and path clips on its CPU every frame they are dirty,
    /// which cost full-screen surfaces their 120 Hz.
    pub(crate) fn rect_mask(
        &self,
        ui: &Ui,
        c: &Compositor,
        radius: u32,
        continuous: bool,
        border: Option<bool>,
    ) -> Result<CompositionNineGridBrush> {
        // A border's band pixel must sit in the edge pieces, not the hollow centre.
        let inset = radius + u32::from(border.is_some());
        let key = (radius, continuous, border);
        let cached = self.masks.borrow().get(&key).cloned();
        let source = match cached {
            Some(source) => source,
            None => {
                let side = 2 * inset + 1;
                let alpha = rect_alpha(radius, continuous, border);
                let n = Node::leaf(
                    side,
                    side,
                    Paint::Image {
                        width: side,
                        height: side,
                        bgra: alpha
                            .into_iter()
                            .flat_map(|a| [a; 4])
                            .collect::<Vec<_>>()
                            .into(),
                    },
                )?;
                let source = c.CreateSurfaceBrushWithSurface(&ui.raster(&n, 1.)?)?;
                source.SetStretch(CompositionStretch::Fill)?;
                let mut cache = self.masks.borrow_mut();
                crate::make_room(&mut cache, 64);
                cache.insert(key, source.clone());
                self.created.set(self.created.get() + 1);
                source
            }
        };
        // Each sprite owns its grid, so its inset scales can follow its size.
        let mask = c.CreateNineGridBrush()?;
        mask.SetInsets(inset as f32)?;
        mask.SetIsCenterHollow(border.is_some())?;
        mask.SetSource(&source)?;
        Ok(mask)
    }
    pub(crate) fn backdrop(
        &self,
        c: &Compositor,
        source: &CompositionBackdropBrush,
        amount: u8,
        wash: u32,
    ) -> Result<CompositionBrush> {
        let mut cache = self.filters.borrow_mut();
        let factory = match cache.entry((amount, wash != 0)) {
            std::collections::hash_map::Entry::Vacant(v) => {
                let f = blur::factory(c, amount as f32, wash != 0)?;
                self.created.set(self.created.get() + 1);
                v.insert(f)
            }
            std::collections::hash_map::Entry::Occupied(v) => v.into_mut(),
        };
        let brush = factory.CreateBrush()?;
        brush.SetSourceParameter(h!("Source"), source)?;
        if wash != 0 {
            brush.SetSourceParameter(h!("Tint"), &color(c, wash, 84)?)?;
        }
        brush.cast()
    }
    fn light(
        &self,
        c: &Compositor,
        root: &ContainerVisual,
        maps: &Maps,
        style: Style,
    ) -> Result<(Lighting, Visual)> {
        let mut factory = self.lighting.borrow_mut();
        if factory.is_none() {
            let effect = SceneLightingEffect::new()?;
            effect.SetNormalMapSource(&CompositionEffectSourceParameter::Create(h!("Normals"))?)?;
            effect.SetAmbientAmount(0.25)?;
            effect.SetDiffuseAmount(0.72)?;
            effect.SetSpecularAmount(0.9)?;
            effect.SetSpecularShine(12.)?;
            *factory = Some(c.CreateEffectFactory(&effect.cast::<IGraphicsEffect>()?)?);
            self.created.set(self.created.get() + 1);
        }
        let brush = factory.as_ref().ok_or(E_FAIL)?.CreateBrush()?;
        brush.SetSourceParameter(h!("Normals"), &maps.normals)?;
        let ambient = c.CreateAmbientLight()?;
        ambient.SetIntensity(0.38)?;
        let key = c.CreateDistantLight()?;
        key.SetDirection(Vector3::new(0.55, 0.85, -1.))?;
        key.SetIntensity(if style.active { 1.25 } else { 0.94 })?;
        let visual = layer(
            c,
            root,
            &brush.cast()?,
            Some(&maps.rim),
            if style.frosted { 0.16 } else { 0.22 },
        )?;
        ambient.Targets()?.Add(&visual)?;
        key.Targets()?.Add(&visual)?;
        let lighting = Lighting {
            lights: Some((ambient, key)),
            refract: Lens::Off,
            tune: None,
        };
        Ok((lighting, visual.cast()?))
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn mount(
        &self,
        ui: &Ui,
        c: &Compositor,
        hwnd: HWND,
        root: &ContainerVisual,
        radius_px: f32,
        scale: f32,
        style: Style,
    ) -> Result<Lighting> {
        let size = root.Size()?;
        let mut profile = Profile::new(size, radius_px, scale, style);
        profile.refract = live_lens(size, scale, style, self.proof);
        #[cfg(test)]
        if self.proof && self.test_edges {
            profile.refract = Lens::Edges;
        }
        let maps = {
            let mut cache = self.maps.borrow_mut();
            if let Some(m) = cache.get(&profile) {
                m.clone()
            } else {
                let m = profile.raster(ui, c)?;
                crate::make_room(&mut cache, 16);
                cache.insert(profile, m.clone());
                m
            }
        };
        let group = c.CreateContainerVisual()?;
        group.SetRelativeSizeAdjustment(Vector2::new(1., 1.))?;
        let effects = self.effects();
        let (surface, t) = strength(style);
        let mut tune = Tune {
            surface,
            root: Some(root.clone()),
            plate: profile.refract == Lens::Plate,
            corner: (profile.radius, profile.continuous),
            ..Default::default()
        };
        // Every level's layers are built once; the level only sets their opacities and the
        // blur radius (`Tune::apply`). Hidden layers (opacity 0) cost DWM nothing.
        let live = |tune: &mut Tune| -> Result<()> {
            let source = if self.proof {
                c.CreateBackdropBrush()?
            } else {
                blur::enable(hwnd)?;
                c.CreateHostBackdropBrush()?
            };
            let body = self.backdrop(c, &source, 0, style.wash)?;
            let effect = body.cast::<CompositionEffectBrush>()?;
            tune.body = Some(effect.Properties()?);
            if style.wash != 0 {
                tune.wash = Some((effect.GetSourceParameter(h!("Tint"))?.cast()?, style.wash));
            }
            // Match the optical transition width to the raster scale.
            let sigma = if profile.frosted {
                1
            } else {
                scale.round().clamp(1., 3.) as u8
            };
            let rim = self.backdrop(c, &source, sigma, 0)?;
            layer(c, &group, &body, Some(&maps.body), 1.)?;
            let build = |lens: &mut Vec<_>| -> Result<ContainerVisual> {
                let stack = c.CreateContainerVisual()?;
                stack.SetRelativeSizeAdjustment(Vector2::new(1., 1.))?;
                let strip = profile.refract == Lens::Edges;
                let mut factory = self.lens.borrow_mut();
                if factory.is_none() {
                    *factory = Some(blur::lens_factory(c)?);
                    self.created.set(self.created.get() + 1);
                }
                // Post-process only backdrop pixels. Each successive contour
                // samples farther inward. Icons and text are sibling visuals.
                for (edge, mask, depth) in &maps.bands {
                    let fx = factory.as_ref().ok_or(E_FAIL)?.CreateBrush()?;
                    fx.SetSourceParameter(h!("Field"), mask)?;
                    let props = fx.Properties()?;
                    let plane = c.CreateLayerVisual()?;
                    if *edge == Edge::Whole {
                        plane.SetRelativeSizeAdjustment(Vector2::new(1., 1.))?;
                    }
                    plane.SetEffect(&fx)?;
                    // The body already blurs the backdrop. Avoid a second blur
                    // pass per edge and band on large surfaces.
                    if strip || profile.refract == Lens::Plate {
                        layer(c, &plane.cast()?, &source.cast()?, None, 1.)?;
                    } else {
                        layer(c, &plane.cast()?, &rim, None, 1.)?;
                    }
                    stack.Children()?.InsertAtTop(&plane)?;
                    lens.push(Plane {
                        visual: plane,
                        props,
                        edge: *edge,
                        width: profile.strip_width() as f32,
                        depth: *depth,
                    });
                }
                group.Children()?.InsertAtTop(&stack)?;
                Ok(stack)
            };
            if profile.refract != Lens::Off {
                match build(&mut tune.lens) {
                    Ok(stack) => tune.stack = Some(stack.cast()?),
                    Err(e) if self.proof && profile.refract == Lens::Plate => return Err(e),
                    Err(_) => tune.lens.clear(),
                }
            }
            tune.rim = Some(layer(c, &group, &rim, Some(&maps.rim), 0.)?.cast()?);
            let milk = color(c, 0xfffcfa, 144)?;
            tune.milk = Some(layer(c, &group, &milk, Some(&maps.body), 0.)?.cast()?);
            Ok(())
        };
        if self.proof {
            live(&mut tune)?
        } else if !effects || live(&mut tune).is_err() {
            tune = Tune {
                surface,
                ..Default::default()
            };
            group.Children()?.RemoveAll()?;
            let light = self.light_theme();
            layer(
                c,
                &group,
                &color(c, if light { 0xf6f9fe } else { 0x171e2b }, 255)?,
                Some(&maps.body),
                1.,
            )?;
        }
        let mut lights = Lighting::default();
        if highlights()
            && let Ok((lit, glow)) = self.light(c, &group, &maps, style)
        {
            lights = lit;
            tune.light = Some(glow);
        }
        lights.refract = profile.refract;
        // The tint is a sibling, not part of the backdrop. A reflection
        // behind it loses up to 90% of its brightness on text-heavy plates.
        let face = if tune.body.is_some() { root } else { &group };
        tune.line = Some(layer(c, face, &maps.line.cast()?, None, 1.)?.cast()?);
        tune.apply(t)?;
        root.Children()?.InsertAtBottom(&group)?;
        let tune = Rc::new(tune);
        if surface.is_some() {
            PLATES.with_borrow_mut(|plates| {
                plates.retain(|p| p.strong_count() > 0);
                plates.push(Rc::downgrade(&tune));
            });
        }
        lights.tune = Some(tune);
        Ok(lights)
    }
}

#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
struct Outline(ID2D1Geometry);
impl IGeometrySource2D_Impl for Outline_Impl {}
impl IGeometrySource2DInterop_Impl for Outline_Impl {
    fn GetGeometry(&self) -> Result<ID2D1Geometry> {
        Ok(self.0.clone())
    }
    fn TryGetGeometryUsingFactory(&self, _: Ref<ID2D1Factory>) -> Result<ID2D1Geometry> {
        Err(E_NOTIMPL.into())
    }
}
fn continuous_path(
    factory: &ID2D1Factory,
    c: &Compositor,
    size: Vector2,
    r: f32,
) -> Result<CompositionPathGeometry> {
    let geometry = contour(factory, Vector2::new(0., 0.), size, r)?;
    let source: IGeometrySource2D = Outline(geometry).into();
    c.CreatePathGeometryWithPath(&CompositionPath::Create(&source)?)
}

pub(crate) fn contour(
    factory: &ID2D1Factory,
    origin: Vector2,
    size: Vector2,
    r: f32,
) -> Result<ID2D1Geometry> {
    // SAFETY: create and complete a single closed contour on the current thread.
    unsafe {
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(
            Vector2::new(size.X + origin.X, r + origin.Y),
            D2D1_FIGURE_BEGIN_FILLED,
        );
        for (i, (x, y)) in [
            (size.X - r, size.Y - r),
            (r, size.Y - r),
            (r, r),
            (size.X - r, r),
        ]
        .into_iter()
        .enumerate()
        {
            for step in 0..=24 {
                let a = (i as f32 + step as f32 / 24.) * std::f32::consts::FRAC_PI_2;
                let component = |v: f32| r * v.abs().sqrt().copysign(v);
                sink.AddLine(Vector2::new(
                    x + origin.X + component(a.cos()),
                    y + origin.Y + component(a.sin()),
                ));
            }
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        path.cast()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_contour_excludes_corners_only() {
        for scale in [1., 1.25, 1.5, 2.] {
            let size = Vector2::new((214_f32 * scale).round(), (162_f32 * scale).round());
            let rows = thumbnail_rows(size, 19., scale);
            let (w, h) = (size.X as u32, size.Y as u32);
            let inside = |x, y| {
                rows.iter()
                    .any(|&[a, b, c, d]| x >= a && x < a + c && y >= b && y < b + d)
            };
            for x in [0, w - 1] {
                assert!(inside(x, h / 2));
                for y in [0, h - 1] {
                    assert!(!inside(x, y));
                    assert!(inside(w / 2, y));
                }
            }
            assert_eq!(rows.iter().map(|r| r[3]).sum::<u32>(), h);
        }
    }
    #[test]
    fn lens_is_centered_through_reversal_and_dpi_changes() {
        for width in [320., 160., 26., 160., 320.] {
            for scale in [1., 1.5, 2.] {
                let size = Vector2::new(width * scale, 60. * scale);
                let mut prev = 0.;
                for i in 1..=BANDS {
                    let m = refraction(size, i as f32 * 3. * scale);
                    for (length, gain, offset) in [(size.X, m.M11, m.M31), (size.Y, m.M22, m.M32)] {
                        let half = length / 2.;
                        assert!((half * gain + offset - half).abs() < 0.001);
                        let sample = -offset / gain;
                        assert!(sample > 0. && sample < half);
                    }
                    assert!(-m.M31 >= prev);
                    prev = -m.M31;
                }
            }
        }
    }

    #[test]
    fn lens_has_nested_shoulders_and_a_clear_center() {
        for squircle in [false, true] {
            for frosted in [false, true] {
                let p = Profile::new(
                    Vector2::new(480., 120.),
                    28.,
                    2.,
                    Style {
                        squircle,
                        frosted,
                        ..Default::default()
                    },
                );
                let [_, body, _, _, bands @ ..] = p.pixels();
                if frosted {
                    assert!(bands.iter().all(Vec::is_empty));
                    continue;
                }
                let side = p.side() as usize;
                for (i, band) in bands.iter().enumerate() {
                    assert_eq!(band.len(), body.len());
                    assert!(band[(side / 2) * 4 + 3] > 0);
                    assert_eq!(band[body.len() / 2], 0);
                    let outer = if i == 0 { &body } else { &bands[i - 1] };
                    assert!(band.iter().zip(outer).all(|(a, b)| a <= b));
                }
            }
        }
    }
    #[test]
    fn plate_optics_and_budget() {
        assert!(!plate_fits(Vector2::new(4096., 2160.), 2.));
        for (w, h) in [(1460., 128.), (720., 1420.), (820., 640.), (1840., 1300.)] {
            let size = Vector2::new(w, h);
            assert!(plate_fits(size, 2.));
            let mut p = Profile::new(size, 40., 2., Style::default());
            p.refract = Lens::Plate;
            let a = p.pixels();
            let side = p.side() as usize;
            assert!(a[5..].iter().all(Vec::is_empty));
            assert_eq!(a[4][3], 0);
            assert!(a[4][(side / 2 * side + side / 2) * 4 + 3] > 0);
            assert!(
                a[4][(2 * side + side / 2) * 4 + 3] > a[4][(side / 2 * side + side / 2) * 4 + 3]
            );
            for d in [0., 0.25, 0.5, 1.] {
                let m = refraction(size, d * 1.2 * p.rim as f32);
                assert!((m.M11 * w * 0.5 + m.M31 - w * 0.5).abs() < 0.001);
                assert!((m.M22 * h * 0.5 + m.M32 - h * 0.5).abs() < 0.001);
                assert_eq!(m.M31 < 0., d > 0.);
            }
        }
    }

    #[test]
    #[ignore = "Owner-approved isolated compositor calibration only"]
    fn plate_calibration() -> Result<()> {
        use crate::{Input, Kind, diagnostics};
        use std::time::{Duration, Instant};
        assert!(!glass_sys::desktop::game_holds_screen());
        let path = std::path::PathBuf::from(std::env::var_os("GLASS_CAL_DIR").ok_or(E_FAIL)?);
        let ui = Ui::new_proof()?;
        tint::draw_as(Some(tint::Surface::Menus));
        tint::set_glass_level(None, Some(0));
        tint::preview_lens(0);
        let rect = |w, h, argb, radius| {
            Node::leaf(
                w,
                h,
                Paint::Rect {
                    argb,
                    radius,
                    border: None,
                },
            )
        };
        let wall = Node::leaf(520, 288, Paint::Empty)?.keyed(3).with_children(
            (0..32)
                .map(|i| {
                    Ok((
                        16 * i,
                        0,
                        rect(
                            16,
                            288,
                            if i % 2 == 0 { 0xff376ac0 } else { 0xffc9f1ff },
                            0.,
                        )?,
                    ))
                })
                .collect::<Result<Vec<_>>>()?,
        )?;
        let plate = rect(336, 204, 0x40172648, 28.)?.keyed(2).material(Style {
            squircle: true,
            ..Default::default()
        });
        let scene = Node::leaf(520, 288, Paint::Empty)?
            .keyed(1)
            .with_children(vec![(0, 0, wall), (92, 42, plate)])?;
        let mut host = ui.host(Kind::Bar, &scene, 200, true)?;
        host.place([960, 480], 0., 0)?;
        tint::preview_lens_with_sample(100, true);
        let mut pixels = Vec::with_capacity(168 * 102 * 4);
        for _ in 0..102 {
            for x in 0..168 {
                let color: u32 = if ((92 + x * 2) / 16) % 2 == 0 {
                    0xff376ac0
                } else {
                    0xffc9f1ff
                };
                pixels.extend_from_slice(&color.to_le_bytes());
            }
        }
        let adapter = host.adapter()?;
        let gpu = || -> Result<u64> {
            let (local, shared) = glass_sys::gpu_bytes(&adapter)?;
            Ok(local + shared)
        };
        let baseline = gpu()?;
        let draw_started = Instant::now();
        PLATES.with_borrow(|plates| -> Result<()> {
            let t = plates.iter().rev().find_map(Weak::upgrade).ok_or(E_FAIL)?;
            assert!(!t.plate);
            t.apply(0.)?;
            sample::upload(
                &ui,
                &t,
                t.root.as_ref().ok_or(E_FAIL)?,
                pixels,
                [168, 102],
                4.,
                (13., false),
            )?;
            assert!(t.sample.borrow().is_some());
            Ok(())
        })?;
        let draw_us = draw_started.elapsed().as_micros();
        host.show_inactive()?;
        let start = Instant::now();
        let mut obs = diagnostics::Observer::new(&host)?;
        let mut saved = false;
        let mut anim = None;
        let mut frames = Vec::new();
        while start.elapsed() < Duration::from_millis(2500) {
            Input::pump(&mut [])?;
            Input::wait(&host, Duration::from_millis(2))?;
            if !saved {
                if start.elapsed() > Duration::from_millis(200)
                    && obs.save_fixture(&path.join("plate.png"))?
                {
                    saved = true;
                }
            } else if anim.is_none() {
                let a = ui.c.CreateScalarKeyFrameAnimation()?;
                a.InsertKeyFrame(0., 0.)?;
                a.InsertKeyFrame(1., -136.)?;
                a.SetDuration(windows::Foundation::TimeSpan {
                    Duration: 20_000_000,
                })?;
                host.layer(3)?.StartAnimation(h!("Offset.X"), &a)?;
                anim = Some(a);
            } else {
                while let Some(t) = obs.time()? {
                    frames.push(t);
                }
            }
        }
        assert!(saved);
        let after = gpu()?;
        eprintln!("plate n=GPU before={baseline} after={after} upload_us={draw_us}");
        host.clear_lens();
        PLATES.with_borrow(|plates| {
            assert!(
                plates
                    .iter()
                    .filter_map(Weak::upgrade)
                    .all(|t| t.sample.borrow().is_none())
            )
        });
        let mut gaps: Vec<_> = frames
            .windows(2)
            .map(|p| (p[1] - p[0]) as f64 / 1e4)
            .collect();
        gaps.sort_by(f64::total_cmp);
        let n = gaps.len();
        assert!(n > 0);
        eprintln!(
            "plate n={n} median={:.2} p95={:.2} over12ms={}",
            gaps[n / 2],
            gaps[n * 95 / 100],
            gaps.iter().filter(|&&x| x > 12.).count()
        );
        Ok(())
    }

    #[test]
    #[ignore = "Visible own-window DWM proof. Synthetic grid and moving backdrop only."]
    fn edge_workload() -> Result<()> {
        use crate::{Input, Kind, diagnostics};
        use std::time::{Duration, Instant};
        let ui = Ui::new_proof()?;
        let phase = std::env::var("GLASS_PROOF_PHASE").expect("phase");
        assert!(!glass_sys::desktop::game_holds_screen());
        tint::draw_as(Some(tint::Surface::Apps));
        tint::set_glass_level(None, Some(0));
        let rect = |w, h, argb, radius| {
            Node::leaf(
                w,
                h,
                Paint::Rect {
                    argb,
                    radius,
                    border: None,
                },
            )
        };
        let mut stripes = Vec::new();
        for i in 0..26 {
            stripes.push((
                32 * i,
                0,
                rect(
                    32,
                    524,
                    if i % 2 == 0 { 0xff326faf } else { 0xffe0e9fe },
                    0.,
                )?,
            ));
        }
        let wall = Node::leaf(832, 524, Paint::Empty)?
            .keyed(3)
            .with_children(stripes)?;
        let mut tiles = Vec::new();
        for i in 0..18 {
            tiles.push((
                60 + (i % 6) * 104,
                60 + (i / 6) * 120,
                rect(
                    72,
                    72,
                    if i % 2 == 0 { 0xff3463de } else { 0xff30b562 },
                    16.,
                )?,
            ));
        }
        let grid = Node::leaf(720, 440, Paint::Empty)?
            .keyed(4)
            .with_children(tiles)?;
        let card = rect(720, 440, 0x36212121, 32.)?
            .keyed(2)
            .material(Style {
                squircle: true,
                ..Default::default()
            })
            .with_children(vec![(0, 0, grid)])?;
        let scene = Node::leaf(832, 524, Paint::Empty)?
            .keyed(1)
            .with_children(vec![(0, 0, wall), (42, 42, card)])?;
        let mut host = ui.host(Kind::Bar, &scene, 200, true)?;
        host.place([636, 376], 0., 0)?;
        host.show_inactive()?;
        let base = Instant::now();
        let mut animation = None;
        let mut observer = None;
        let mut frames = Vec::new();
        let mut counts = None;
        while base.elapsed() < Duration::from_millis(5100) {
            Input::pump(&mut [])?;
            Input::wait(&host, Duration::from_millis(2))?;
            if base.elapsed() >= Duration::from_millis(350) && counts.is_none() {
                counts = Some(diagnostics::presentation_counts()?);
                if phase != "idle" {
                    let (id, axis) = if phase == "scroll" {
                        (4, h!("Offset.Y"))
                    } else {
                        (3, h!("Offset.X"))
                    };
                    let a = ui.c.CreateScalarKeyFrameAnimation()?;
                    for n in 0..=10 {
                        a.InsertKeyFrame(n as f32 / 10., if n % 2 == 0 { 0. } else { -54. })?;
                    }
                    a.SetDuration(windows::Foundation::TimeSpan {
                        Duration: 48_000_000,
                    })?;
                    host.layer(id)?.StartAnimation(axis, &a)?;
                    animation = Some(a);
                }
            }
            if base.elapsed() >= Duration::from_millis(3100)
                && observer.is_none()
                && phase != "idle"
            {
                observer = Some(diagnostics::Observer::new(&host)?);
            }
            if let Some(obs) = &mut observer {
                while let Some(stamp) = obs.time()? {
                    frames.push(stamp);
                }
            }
        }
        drop(animation);
        let (miss, drop_count) = counts.expect("DWM baseline");
        let (m, d) = diagnostics::presentation_counts()?;
        let mut gaps: Vec<f64> = frames
            .windows(2)
            .map(|p| (p[1] - p[0]) as f64 / 1e4)
            .collect();
        gaps.sort_by(f64::total_cmp);
        let n = gaps.len();
        let late = gaps.iter().filter(|&&v| v > 12.555).count();
        eprintln!(
            "edgeproof phase={phase} n={n} avg={:.3} p99={:.3} late={late} missed={} dropped={}",
            gaps.iter().sum::<f64>() / n.max(1) as f64,
            gaps.get(n * 99 / 100).copied().unwrap_or_default(),
            m - miss,
            d - drop_count
        );
        assert!(phase == "idle" || n > 10);
        Ok(())
    }
    #[test]
    fn edge_grid_cache_and_resize() -> Result<()> {
        let ui = Ui::new_proof()?;
        let c = &ui.c;
        let mats = Materials {
            test_edges: true,
            proof: true,
            ..Default::default()
        };
        let root = c.CreateContainerVisual()?;
        for width in [800., 1160.] {
            root.SetSize(Vector2::new(width, 1320.))?;
            let light = mats.mount(&ui, c, HWND::default(), &root, 44., 2., Style::default())?;
            assert_eq!(light.refract, Lens::Edges);
            let t = light.tune.as_ref().expect("tuning");
            assert!(t.line.as_ref().expect("reflection").Parent()? == root);
            assert_eq!(t.lens.len(), 8);
            assert_eq!(mats.maps.borrow().len(), 1);
            t.resize(Vector2::new(width + 100., 1320.))?;
            assert_eq!(t.lens[0].visual.Size()?.X, width + 100.);
            t.apply(1.)?;
            assert!(!t.stack.as_ref().expect("stack").IsVisible()?);
        }
        Ok(())
    }
    #[test]
    fn edge_budget_and_transform() {
        assert_eq!(policy(false, false, true, true), Lens::Off);
        assert_eq!(policy(false, true, true, false), Lens::Off);
        assert_eq!(policy(false, false, false, false), Lens::Off);
        assert_eq!(policy(false, false, true, false), Lens::Edges);
        assert_eq!(policy(true, false, false, false), Lens::Pill);
        for scale in [1., 1.5, 2.] {
            let s = Vector2::new(1400. * scale, 900. * scale);
            let d = 24. * scale;
            let mut area = 0.;
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                let (at, size) = edge.rect(s, d);
                area += size.X * size.Y;
                let local = local_lens(s, 10., at);
                let full = refraction(s, 10.);
                assert!((local.M31 + at.X - at.X * full.M11 - full.M31).abs() < 0.001);
                assert!((local.M32 + at.Y - at.Y * full.M22 - full.M32).abs() < 0.001);
            }
            assert_eq!(area, s.X * s.Y - (s.X - 2. * d) * (s.Y - 2. * d));
        }
    }
    #[test]
    fn small_and_large_surfaces() {
        for scale in [1., 1.5, 2.] {
            for h in [26., 96., 97., 180., 660.] {
                let p = Profile::new(
                    Vector2::new(380. * scale, h * scale),
                    13. * scale,
                    scale,
                    Style::default(),
                );
                assert_eq!(p.refract, if h <= 96. { Lens::Pill } else { Lens::Off });
                assert!(p.rim as f32 <= h * scale * 0.301);
                if p.refract == Lens::Off {
                    assert!(p.pixels()[4..].iter().all(Vec::is_empty));
                }
            }
        }
    }
    #[test]
    fn bevel() {
        let p = Profile::new(
            Vector2::new(120., 26.),
            13.,
            1.,
            Style {
                squircle: true,
                ..Default::default()
            },
        );
        assert!(!p.continuous);
        let [normal, body, rim, line, ..] = p.pixels();
        let stride = 4 * p.side() as usize;
        let top = stride / 2 - 2;
        assert_eq!(body[3], 0);
        assert_eq!(body[top + 3], 255);
        assert_eq!(rim[(stride / 4 / 2) * stride + top + 3], 0);
        assert!(normal[top + 1] > 128);
        assert!(line[top] > 0);
        let bottom = line.len() - stride + top;
        assert!(line[bottom] > 0 && line[bottom] < line[top]);
        assert_eq!(line[bottom], line[bottom + 3] / 2);
    }

    #[test]
    fn normal_picture_has_no_interior_bump() {
        for dpi in [100, 125, 150, 175, 200] {
            for frosted in [false, true] {
                let scale = dpi as f32 / 100.;
                let size = Vector2::new(190. * scale, 26. * scale);
                let p = Profile::new(
                    size,
                    13. * scale,
                    scale,
                    Style {
                        frosted,
                        ..Default::default()
                    },
                );
                assert_eq!(p.radius, (size.Y * 0.5).round() as u32);
                let width = p.side() as usize;
                let [normal, ..] = p.pixels();
                let rim = p.rim as usize;
                let flat = [255u8, 128, 128, 255];
                for y in rim..width - rim {
                    for x in p.radius as usize..width - p.radius as usize {
                        let i = (y * width + x) * 4;
                        assert!(
                            normal[i..i + 4]
                                .iter()
                                .zip(flat)
                                .all(|(&n, f)| n.abs_diff(f) <= 2)
                        );
                    }
                }
                // A flat centre must not flatten the highlight on the top rim.
                assert!(normal[width / 2 * 4 + 1] > 155);
            }
        }
    }
    #[test]
    #[ignore = "synthetic compositor graph and displacement comparison, no window"]
    fn synthetic() -> Result<()> {
        let ui = Ui::new()?;
        let c = &ui.c;
        let materials = Materials::default();
        let source = c.CreateHostBackdropBrush()?;
        for wash in [0, 0xff146ee6] {
            for sigma in [2, 8, 16] {
                let _brush = materials.backdrop(c, &source, sigma, wash)?;
            }
        }
        for scale in [1., 2.] {
            let size = Vector2::new(160. * scale, 26. * scale);
            let root = c.CreateContainerVisual()?;
            root.SetSize(size)?;
            let _clip = materials
                .outline(
                    c,
                    size,
                    6. * scale,
                    scale,
                    Style {
                        squircle: true,
                        ..Default::default()
                    },
                )?
                .ok_or(E_FAIL)?;
            let profile = Profile::new(size, 13. * scale, scale, Style::default());
            let maps = profile.raster(&ui, c)?;
            let _lighting = materials.light(c, &root, &maps, Style::default())?;
            let _mounted = materials.mount(
                &ui,
                c,
                HWND::default(),
                &root,
                13. * scale,
                scale,
                Style::default(),
            )?;
            synthetic_rim(&ui, profile, size)?;
        }
        materials.clear();
        Ok(())
    }

    fn synthetic_rim(ui: &Ui, profile: Profile, size: Vector2) -> Result<()> {
        use windows::Win32::{
            Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            System::WinRT::Composition::ICompositionDrawingSurfaceInterop2,
        };
        let (w, h) = (size.X as u32, size.Y as u32);
        let mut image = Vec::new();
        let mut map = Vec::new();
        let half = Vector2::new(size.X / 2., size.Y / 2.);
        for y in 0..h {
            for x in 0..w {
                let (d, e, n) =
                    profile.edge(x as f32 + 0.5 - half.X, y as f32 + 0.5 - half.Y, half);
                let bend = if d <= 0. {
                    e.powi(3) * (3. - 2. * e)
                } else {
                    0.
                };
                let component = |v: f32| (127.5 * (1. - v * bend)).round() as u8;
                map.extend([0, component(n.Y), component(n.X), 255]);
                let stripe = if (x / 5 + y / 3) % 2 == 0 { 220u8 } else { 35 };
                image.extend([stripe, (40 + x % 200) as u8, 255 - stripe, 255]);
            }
        }
        let surface = ui
            .raster(&Node::leaf(1, 1, Paint::Empty)?, 1.)?
            .cast::<ICompositionDrawingSurfaceInterop2>()?;
        // SAFETY: borrow a D2D device from our synthetic drawing surface, balance
        // BeginDraw and EndDraw, and use dedicated in-memory targets only.
        let dc = unsafe {
            let mut origin = POINT::default();
            let context: ID2D1DeviceContext = surface.BeginDraw(None, &mut origin)?;
            let device = context.GetDevice();
            drop(context);
            surface.EndDraw()?;
            device?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?
        };
        let bitmap = |data: Option<&Vec<u8>>, options| {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.,
                dpiY: 96.,
                bitmapOptions: options,
                ..Default::default()
            };
            // SAFETY: input holds four bytes per pixel for all w*h pixels.
            unsafe {
                dc.CreateBitmap(
                    D2D_SIZE_U {
                        width: w,
                        height: h,
                    },
                    data.map(|v| v.as_ptr().cast()),
                    4 * w,
                    &props,
                )
            }
        };
        // SAFETY: typed effect parameters. EndDraw before readback, read each
        // mapped row within its pitch and unmap before leaving the scope.
        unsafe {
            let adapter = dc
                .GetDevice()?
                .cast::<ID2D1Device2>()?
                .GetDxgiDevice()?
                .GetAdapter()?
                .cast()?;
            let sample = || -> Result<_> {
                let (local, shared) = glass_sys::gpu_bytes(&adapter)?;
                Ok((glass_sys::sample()?, local + shared))
            };
            let target = bitmap(None, D2D1_BITMAP_OPTIONS_TARGET)?;
            let read = bitmap(
                None,
                D2D1_BITMAP_OPTIONS_CANNOT_DRAW | D2D1_BITMAP_OPTIONS_CPU_READ,
            )?;
            dc.SetTarget(&target);
            let overall = std::time::Instant::now();
            let baseline = sample()?;
            let report = |label: &str,
                          before: &(glass_sys::ProcessSample, u64),
                          elapsed: std::time::Duration|
             -> Result<()> {
                let (after, bytes) = sample()?;
                println!(
                    "D2D {w}x{h} {label} elapsed {elapsed:?}, CPU {:?}, WS {} ({:+}), commit {} ({:+}), GPU bytes {} ({:+})",
                    after.cpu.saturating_sub(before.0.cpu),
                    after.private_working_set,
                    after.private_working_set as i64 - before.0.private_working_set as i64,
                    after.private_commit,
                    after.private_commit as i64 - before.0.private_commit as i64,
                    bytes,
                    bytes as i64 - before.1 as i64
                );
                Ok(())
            };
            let draw = |effect: &ID2D1Effect| -> Result<Vec<u8>> {
                let output = effect.GetOutput()?;
                dc.BeginDraw();
                dc.Clear(None);
                dc.DrawImage(
                    &output,
                    None,
                    None,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    D2D1_COMPOSITE_MODE_SOURCE_OVER,
                );
                dc.EndDraw(None, None)?;
                read.CopyFromBitmap(None, &target, None)?;
                let result = read.Map(D2D1_MAP_OPTIONS_READ)?;
                let mut pixels = Vec::new();
                for row in 0..h {
                    pixels.extend_from_slice(std::slice::from_raw_parts(
                        result.bits.add((row * result.pitch) as usize),
                        (4 * w) as usize,
                    ));
                }
                read.Unmap()?;
                Ok(pixels)
            };
            let scale = w / 160;
            let mut text = image.clone();
            // A repeated 3x5 digit pattern crossing the rim, with a 2-DIP cell.
            let digits = [
                [7u8, 5, 5, 5, 7],
                [2, 6, 2, 2, 7],
                [7, 1, 7, 4, 7],
                [7, 1, 7, 1, 7],
                [5, 5, 7, 1, 1],
            ];
            for (i, p) in text.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = i as u32 % w / (2 * scale);
                let y = i as u32 / w / (2 * scale);
                let ink = digits[((x / 4) % 5) as usize][(y % 5) as usize] & (8 >> (x % 4)) != 0;
                p[..3].fill(if ink { 12 } else { 249 });
            }
            let mut frames = vec![image, text];
            for shift in 1..=8 {
                let mut moved = frames[0].clone();
                for row in moved.chunks_exact_mut(4 * w as usize) {
                    row.rotate_left(4 * shift * scale as usize);
                }
                frames.push(moved);
            }
            let mut proof = Vec::new();
            let mut last = Vec::new();
            for method in 0..2 {
                let before = sample()?;
                let start = std::time::Instant::now();
                let blur = |radius: f32| -> Result<_> {
                    let e = dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
                    e.SetValue(0, D2D1_PROPERTY_TYPE_FLOAT, &radius.to_ne_bytes())?;
                    e.SetValue(2, D2D1_PROPERTY_TYPE_ENUM, &1u32.to_ne_bytes())?;
                    Ok(e)
                };
                let body = blur(8.)?;
                let rim = blur(2.)?;
                let lens = if method == 1 {
                    let effect = dc.CreateEffect(&CLSID_D2D1DisplacementMap)?;
                    let offset = bitmap(Some(&map), D2D1_BITMAP_OPTIONS_NONE)?;
                    effect.SetInput(1, &offset, true);
                    effect.SetValue(
                        0,
                        D2D1_PROPERTY_TYPE_FLOAT,
                        &(18. * size.Y / 26.).to_ne_bytes(),
                    )?;
                    effect.SetValue(
                        1,
                        D2D1_PROPERTY_TYPE_ENUM,
                        &D2D1_CHANNEL_SELECTOR_R.0.to_ne_bytes(),
                    )?;
                    effect.SetValue(
                        2,
                        D2D1_PROPERTY_TYPE_ENUM,
                        &D2D1_CHANNEL_SELECTOR_G.0.to_ne_bytes(),
                    )?;
                    Some(effect)
                } else {
                    None
                };
                for (index, input) in frames.iter().enumerate() {
                    let base = bitmap(Some(input), D2D1_BITMAP_OPTIONS_NONE)?;
                    body.SetInput(0, &base, true);
                    rim.SetInput(0, &base, true);
                    let mut center = draw(&body)?;
                    let edge = if let Some(effect) = &lens {
                        effect.SetInput(0, &rim.GetOutput()?, true);
                        draw(effect)?
                    } else {
                        draw(&rim)?
                    };
                    // CPU reference mix for proof pictures only. Never used live.
                    for (i, (p, q)) in center
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(edge.as_chunks::<4>().0)
                        .enumerate()
                    {
                        let x = (i as u32 % w) as f32 + 0.5 - half.X;
                        let y = (i as u32 / w) as f32 + 0.5 - half.Y;
                        let d = profile.distance(x, y, half);
                        if d > 0. {
                            p.fill(0);
                            continue;
                        }
                        let e = (1. + d / profile.rim as f32).clamp(0., 1.);
                        for j in 0..3 {
                            p[j] = (p[j] as f32 * (1. - e) + q[j] as f32 * e) as u8
                        }
                    }
                    if matches!(index, 0 | 1 | 9) {
                        proof.extend_from_slice(&center);
                    }
                    if index == 9 {
                        if method == 1 {
                            assert_ne!(last, center)
                        }
                        last = center;
                    }
                }
                report(
                    if method == 0 {
                        "two-blur proxy, 10 frames"
                    } else {
                        "lens, 10 frames"
                    },
                    &before,
                    start.elapsed(),
                )?;
            }
            drop(frames);
            drop(map);
            dc.SetTarget(None::<&ID2D1Image>);
            drop(read);
            drop(target);
            let before = sample()?;
            let start = std::time::Instant::now();
            std::thread::sleep(std::time::Duration::from_millis(350));
            report("idle after release", &before, start.elapsed())?;
            report("overall", &baseline, overall.elapsed())?;
            let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("../../target/rim-proof-{w}.png"));
            crate::diagnostics::png(&out, w, h * 6, proof)?;
        }
        Ok(())
    }
}
