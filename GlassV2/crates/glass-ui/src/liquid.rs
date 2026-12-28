//! Compositor-only live glass. Each Ui owns one bounded, device-local cache.
//! A plate with a picture (read at open: big panels and pop-ups; the wallpaper: menu bar, Dock,
//! widgets) is that one picture from edge to edge: bent at its rim, then blurred and washed as a
//! whole, so no layer starts or stops inside it. Without one it is the live backdrop.
mod bend;
pub(crate) mod sample;
pub(crate) mod wall;
use crate::{Node, Paint, Ui, blur};
use glass_sys::tint;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};
use windows::{
    Graphics::{IGeometrySource2D, IGeometrySource2D_Impl},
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
    settings: std::cell::OnceCell<UISettings>,
    factory: std::cell::OnceCell<ID2D1Factory>,
    pub(crate) created: std::cell::Cell<u64>,
    lens: RefCell<Option<CompositionEffectFactory>>,
    filters: RefCell<HashMap<(u8, bool), CompositionEffectFactory>>,
    lighting: RefCell<Option<CompositionEffectFactory>>,
    maps: RefCell<HashMap<Profile, Maps>>,
    masks: RefCell<HashMap<MaskKey, CompositionSurfaceBrush>>,
    /// Shadow masks by corner radius, squircle flag and reach, all in px.
    shadows: RefCell<HashMap<(u32, bool, u32), CompositionSurfaceBrush>>,
    /// The soft white dot every press light is made of.
    dot: RefCell<Option<CompositionDrawingSurface>>,
}
/// The dot's side in px.
const DOT: u32 = 128;
/// One press light of a plate: kept at opacity 0 for the plate's life, so it costs nothing at
/// rest and needs no cleanup.
struct Light {
    sprite: SpriteVisual,
    source: CompositionSurfaceBrush,
}
/// Corner radius (px), squircle, border kind (see `rect_alpha`).
type MaskKey = (u32, bool, Option<bool>);
#[cfg(test)]
impl Lighting {
    /// The plate has a live backdrop under its tint (not one opaque layer).
    pub(crate) fn frosts(&self) -> bool {
        self.tune.as_ref().is_some_and(|t| t.body.is_some())
    }
    pub(crate) fn key_intensity(&self) -> Option<f32> {
        self.lights.as_ref()?.1.Intensity().ok()
    }
}
#[derive(Default)]
pub(crate) struct Lighting {
    pub(crate) refract: Lens,
    lights: Option<(AmbientLight, DistantLight)>,
    tune: Option<Rc<Tune>>,
}
/// The parts of a mounted plate that follow the glass value (t: 0 liquid, 1 frosted), so a
/// change sets a few compositor properties: no remount, no new window, no surface.
#[derive(Default)]
struct Tune {
    /// The surface its thread named: the lens and sampling policy only.
    surface: Option<tint::Surface>,
    /// The window it lies in: one picture there judges every plate of that window.
    hwnd: HWND,
    t: Cell<f32>,
    root: Option<ContainerVisual>,
    /// The glass under the plate's tint: body, live bands, picture, light.
    group: Option<ContainerVisual>,
    /// The plate's outline, which also cuts the picture.
    mask: Option<CompositionNineGridBrush>,
    body: Option<CompositionPropertySet>,
    /// Energy Saver: glass with a picture and no live body. `nested`: a plate on a plate,
    /// which keeps only its tint and rim, or it would be a flat box on the glass.
    still: bool,
    nested: bool,
    /// The host's device pixels per DIP.
    scale: f32,
    body_visual: Option<Visual>,
    wash: Option<(CompositionColorBrush, u32)>,
    /// The plate's tint sprite (its brush keeps the colour, this opacity is the strength).
    fill: Option<Visual>,
    fill_kind: Cell<Fill>,
    /// The tint's colour, and the opacity it has or glides to.
    fill_rgb: Cell<u32>,
    /// The ink of the words on a music card (`Node::ink`).
    ink: Cell<Option<crate::Tone>>,
    filled: Cell<Option<f32>>,
    lens: Vec<Plane>,
    stack: Option<Visual>,
    // Same physical corner as the nine-grid mask, including its radius limit.
    corner: (u32, bool),
    sample: RefCell<Option<sample::Picture>>,
    /// What a picture's sprite is made of, for one made again with no `Ui` at hand.
    maker: RefCell<Option<(CompositionGraphicsDevice, CompositionEffectFactory)>>,
    /// A new picture is owed once what is behind rests (`sample::Tune::look`).
    want: RefCell<Option<sample::Want>>,
    /// The strips round a pop-up, read by the privacy thread.
    looked: sample::Slot,
    /// The picture on its way out, until its fade landed.
    fading: RefCell<Option<(SpriteVisual, crate::Done)>>,
    /// An opaque fill of the same window lies right under the plate.
    covered: Cell<bool>,
    /// A layer above the plate is fading out: the picture leaves with it, on its curve, and
    /// nothing drops or reads it again (`Lighting::leaving`).
    leaving: Cell<bool>,
    light: Option<Visual>,
    line: Option<Visual>,
    /// The press lights and which is next: a quick second click must not stop the first.
    press: RefCell<([Option<Light>; 2], usize)>,
}
/// Every material parameter at the glass value `g` (100 pure liquid glass, 0 frosted with a
/// hint of liquid). Check A (2026-12-23): Windows hands the host backdrop over already
/// blurred, so clearer means less added blur, wash and tint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    /// Blur added on top of Windows' own.
    blur: f32,
    /// Alpha of the glass-colour wash inside the body.
    wash: u8,
    /// Opacity of the plate's tint.
    fill: f32,
    /// Blur of a plate's picture (a Gaussian sigma, DIPs): the whole plate, rim and middle.
    soft: f32,
    light: f32,
    line: f32,
}
/// How clear the body, blur, tint and inner cards are at glass value 100, as a share of the
/// whole way: the owner's pick on his screen (2026-12-23) is what 40 used to be.
pub const CLEAR_END: f32 = 0.40;
pub(crate) fn look(g: u8) -> Look {
    // The lens and the light go the whole way; what lets the window through stops early.
    let k = f32::from(g.min(100)) / 100.;
    let t = CLEAR_END * k;
    let f = 1. - t;
    Look {
        blur: 12. * f * f,
        wash: (14. + 70. * f * f).round() as u8,
        fill: 0.10 + 0.25 * f * f.sqrt(),
        soft: 3. + 11. * (1. - k),
        light: 0.18 + 0.20 * k,
        line: 0.55 + 0.41 * k,
    }
}
/// The least opacity of the tint of a plate that lies over other windows (it holds a read of
/// them): one even dim over the middle and the rim, so their words stay under its own.
const DIM: f32 = 0.40;
/// The least opacity of the bar's and the Dock's tint under the app's own "More solid".
const APP_SOLID: f32 = 0.92;
/// The Dock's under "Clearer": it has no words to keep readable.
const APP_CLEAR_DOCK: f32 = 0.10;
/// How strongly a plate's own colour shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Fill {
    #[default]
    Glass,
    /// A colour the user picked or one that marks a state: never fainter than 35%.
    Colour,
    /// The music card: a little more of the song's cover colour at the clear end.
    Song,
}
pub(crate) fn fill_opacity(g: u8, kind: Fill) -> f32 {
    let fill = look(g).fill;
    match kind {
        Fill::Glass => fill,
        Fill::Colour => fill.max(0.35),
        Fill::Song => fill + 0.06 * CLEAR_END * f32::from(g.min(100)) / 100.,
    }
}
/// `readable_as` with the ink told by the plate's own colour.
#[cfg(test)]
pub(crate) fn readable(rgb: u32, behind: Option<[f32; 2]>) -> f32 {
    readable_as(None, rgb, behind)
}
/// The least opacity of a plate's own colour `rgb` that keeps its ink at 4.5:1. `behind`: the
/// darkest and brightest parts of its picture: white ink must read over the brightest, dark
/// ink over the darkest (a mean says nothing about a background half dark, half light). `None`: nobody may look, so
/// over anything, pure white or black included, and for the palettes' faintest words too.
/// Without the text shadow, which small words lose first.
/// `words_in`: the ink of the words, where the plate's own colour does not tell it (a
/// cover's colour washed in).
fn readable_as(words_in: Option<crate::Tone>, rgb: u32, behind: Option<[f32; 2]>) -> f32 {
    use crate::Tone::{Dark, Light};
    let level = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let part = |argb: u32, i: u32| f32::from((argb >> (8 * i)) as u8) / 255.;
    // Of `rgb` at opacity `a` over a grey.
    let seen = |rgb: u32, a: f32, under: f32| {
        [0.0722, 0.7152, 0.2126]
            .iter()
            .zip(0..)
            .map(|(k, i)| k * level(part(rgb, i) * a + under * (1. - a)))
            .sum::<f32>()
    };
    let contrast = |a: f32, b: f32| (a.max(b) + 0.05) / (a.min(b) + 0.05);
    let ink = |t: crate::Tone| seen(t.ink(), 1., 0.);
    let (tone, worst, quiet) = if words_in.unwrap_or_else(|| ink_on(rgb)) == Dark {
        (Dark, 1., 0xd0d0da)
    } else {
        (Light, 0., 0x535864)
    };
    // The second ink over a picture: `Theme::new`'s `muted` values (weekdays, day numbers),
    // which read worse than the plate's own ink.
    let second = if tone == Dark { 0xeff3ff } else { 0x232630 };
    let words = [
        ink(tone),
        seen(if behind.is_none() { quiet } else { second }, 1., 0.),
    ];
    let reads = |a: &f32| {
        let against = behind.map(|[darkest, brightest]| match tone {
            Dark => brightest,
            Light => darkest,
        });
        let under = seen(rgb, *a, against.unwrap_or(worst));
        words.iter().all(|ink| contrast(under, *ink) >= 4.5)
    };
    // A colour these inks never read on: whole where nobody may look, else as it is.
    let never = if behind.is_none() { 1. } else { 0. };
    (0..=100)
        .map(|a| a as f32 / 100.)
        .find(reads)
        .unwrap_or(never)
}
/// The ink a plate of the colour `rgb` carries: `Dark` is a dark plate with white words.
fn ink_on(rgb: u32) -> crate::Tone {
    use crate::Tone::{Dark, Light};
    let level = |v: u32| {
        let v = f32::from(v as u8) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let seen = |c: u32| 0.0722 * level(c) + 0.7152 * level(c >> 8) + 0.2126 * level(c >> 16);
    let contrast = |a: f32, b: f32| (a.max(b) + 0.05) / (a.min(b) + 0.05);
    let plate = seen(rgb);
    if contrast(plate, seen(Dark.ink())) >= contrast(plate, seen(Light.ink())) {
        Dark
    } else {
        Light
    }
}
/// The alpha (0 to 255) a glass plate's own colour is drawn with at glass value `g` while its
/// picture is known (without one the engine makes it more solid, see `readable`); `song`:
/// the music card. The one place this number comes from: never copy it.
pub fn plate_alpha(g: u8, song: bool) -> u8 {
    let kind = if song { Fill::Song } else { Fill::Glass };
    (255. * fill_opacity(g, kind)).round() as u8
}
/// Half dark, half light behind: white words are judged over the light half, dark ones over
/// the dark half, and a plain background gets no more tint than it did.
#[test]
fn a_mixed_background_is_dimmed_by_its_worst_part() {
    // 32 x 16: black on the left, white on the right.
    let px: Vec<u8> = (0..32 * 16)
        .flat_map(|i| [if i % 32 < 16 { 0 } else { 255 }; 4])
        .collect();
    let [darkest, brightest] = sample::spread(&px, 32, 16, 1.);
    assert!(darkest < 0.01 && brightest > 0.99);
    for (rgb, plain, mean) in [(0x0c1016, 0.1, 0.5), (0xf5f5f7, 0.9, 0.5)] {
        let mixed = readable(rgb, Some([darkest, brightest]));
        assert!(
            mixed > 0.5 && mixed > readable(rgb, Some([mean; 2])),
            "{mixed}"
        );
        assert!(readable(rgb, Some([plain; 2])) < DIM);
    }
}
/// A calendar card over strong stripes: its quieter words read too, and a stripe narrower
/// than an eighth of the card still counts as dark.
#[test]
fn quiet_words_read_over_a_picture_and_a_narrow_stripe_counts() {
    // 0x232630 over the plate's colour at `a`, over a grey of 0.05.
    let level = |v: f32| ((v + 0.055) / 1.055).powf(2.4);
    let a = readable(0xf5f5f7, Some([0.05, 0.9]));
    let seen = |rgb: u32, a: f32| {
        [0.0722, 0.7152, 0.2126]
            .iter()
            .zip(0..)
            .map(|(k, i)| k * level(f32::from((rgb >> (8 * i)) as u8) / 255. * a + 0.05 * (1. - a)))
            .sum::<f32>()
    };
    let contrast = (seen(0xf5f5f7, a) + 0.05) / (seen(0x232630, 1.) + 0.05);
    assert!(contrast >= 4.5, "{a}: {contrast}");
    // 24 px black and white stripes, 376 px across.
    let px: Vec<u8> = (0..376 * 64)
        .flat_map(|i| [if (i % 376) / 24 % 2 == 0 { 0 } else { 255 }; 4])
        .collect();
    let [darkest, _] = sample::spread(&px, 376, 64, 1.);
    assert!(darkest < 0.1, "{darkest}");
}
/// A tall window (Settings) over a dark patch about a heading high: wherever it lies, one block
/// falls whole inside it, so the fill rises for the heading over it.
#[test]
fn a_dark_patch_under_a_tall_window_is_found_wherever_it_lies() {
    let (w, h) = (930, 982);
    let level = |v: f32| ((v + 0.055) / 1.055).powf(2.4);
    let lit = |rgb: u32, a: f32| {
        [0.0722, 0.7152, 0.2126]
            .iter()
            .zip(0..)
            .map(|(k, i)| k * level(f32::from((rgb >> (8 * i)) as u8) / 255. * a))
            .sum::<f32>()
    };
    for top in 400..462 {
        let mut px = vec![255; w * h * 4];
        for y in top..top + 70 {
            px[(y * w + 300) * 4..(y * w + 600) * 4].fill(0);
        }
        let range = sample::spread(&px, w, h, 1.);
        assert!(range[0] < 0.05, "at {top}: {range:?}");
        let a = readable(0xffffff, Some(range));
        let contrast = (lit(0xffffff, a) + 0.05) / (lit(0x232630, 1.) + 0.05);
        assert!(contrast >= 4.5, "at {top}: {a} {contrast}");
    }
    // A bar or a pill keeps the 16 rows it had.
    let px: Vec<u8> = (0..64 * 30).flat_map(|i| [(i / 64 * 8) as u8; 4]).collect();
    assert_eq!(
        sample::spread(&px, 64, 30, 1.),
        sample::spread(&px, 64, 30, 100.)
    );
}
/// The music card (a cover's colour washed in) over a half dark, half light window: its words
/// read on both halves, dark ones over the dark half too.
#[test]
fn a_music_card_is_dimmed_for_the_words_it_carries() -> windows::core::Result<()> {
    use crate::{Kind, Tone, Ui};
    let ui = Ui::new_proof()?;
    tint::force_liquid(Some(100));
    tint::draw_as(Some(tint::Surface::Menus));
    let wall: Vec<u8> = (0..672 * 408)
        .flat_map(|i| [if i % 672 < 336 { 255 } else { 20 }; 4])
        .collect();
    for (plate, ink) in [(0xc0bfb0, Tone::Light), (0x3a2418, Tone::Dark)] {
        let words = ui.label("words", 14., 400, 200, false, ink.ink())?;
        let paint = Paint::Rect {
            argb: 0xff00_0000 | plate,
            radius: 28.,
            border: None,
        };
        let node = Node::leaf(336, 204, paint)?
            .keyed(2)
            .material(Style::default())
            .song_fill()
            .with_children(vec![(10, 10, words)])?;
        let host = ui.host(Kind::Bar, &node, 200, false)?;
        tint::force_lens(Some((75, true)));
        host.proof_lens(&wall, [672, 408])?;
        let lit = host.lighting.values().find_map(|l| l.tune.as_ref());
        let t = lit.expect("the plate");
        let range = t.behind().expect("a picture");
        let need = readable_as(Some(ink), plate, Some(range));
        assert!(need > fill_opacity(100, Fill::Song), "{ink:?} {need}");
        assert_eq!(t.filled.get(), Some(need.max(DIM)), "{ink:?}");
    }
    tint::force_lens(None);
    tint::force_liquid(None);
    tint::draw_as(None);
    Ok(())
}
#[test]
fn look_follows_the_table_and_is_monotone() {
    // g: blur, fill, soft, light, line.
    for (g, want) in [
        (0, [12., 0.35, 14., 0.18, 0.55]),
        (25, [9.72, 0.314, 11.25, 0.23, 0.65]),
        (50, [7.68, 0.279, 8.5, 0.28, 0.755]),
        (75, [5.88, 0.246, 5.75, 0.33, 0.86]),
        (100, [4.32, 0.216, 3., 0.38, 0.96]),
    ] {
        let l = look(g);
        let got = [l.blur, l.fill, l.soft, l.light, l.line];
        for (a, b) in got.into_iter().zip(want) {
            assert!((a - b).abs() < 0.006, "g {g}: {got:?}");
        }
    }
    for g in 0..100 {
        let (a, b) = (look(g), look(g + 1));
        assert!(a.blur >= b.blur && a.wash >= b.wash && a.fill >= b.fill);
        assert!(a.soft >= b.soft && a.light <= b.light && a.line <= b.line);
        assert!(fill_opacity(g, Fill::Colour) >= 0.35);
    }
    for (g, wash, alpha) in [
        (0, 84, 89),
        (25, 71, 80),
        (50, 59, 71),
        (75, 48, 63),
        (100, 39, 55),
    ] {
        assert_eq!(
            (look(g).wash, plate_alpha(g, false)),
            (wash, alpha),
            "g {g}"
        );
    }
    assert!((fill_opacity(100, Fill::Song) - 0.240).abs() < 0.001);
    assert_eq!(plate_alpha(100, true), 61);
    assert_eq!(fill_opacity(0, Fill::Song), look(0).fill);
}
// Keep the extra layer bounded even at 200% scaling, and leave tiny marks without one.
fn plate_fits(size: Vector2, scale: f32) -> bool {
    size.X >= 20. * scale && size.Y >= 20. * scale && size.X * size.Y <= 4_194_304.
}
thread_local! {static GAME_CHECK:Cell<Option<(std::time::Instant,bool)>>=const{Cell::new(None)};}
fn game_active() -> bool {
    if let Some((at, active)) = GAME_CHECK.get()
        && at.elapsed() < std::time::Duration::from_millis(500)
    {
        return active;
    }
    // Also a fullscreen game from a folder Glass does not know, as the privacy watch asks.
    let active = glass_sys::desktop::game_foreground() || glass_sys::desktop::game_holds_screen();
    GAME_CHECK.set(Some((std::time::Instant::now(), active)));
    active
}
/// What Windows and the settings allow a plate to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    /// Live glass.
    Live,
    /// Energy Saver: one still picture, bent at the rim; nothing under it is blurred live.
    Still,
    Solid,
}
thread_local! {static EFFECTS:Cell<Option<(u64,std::time::Instant,Shown)>>=const{Cell::new(None)};}
#[cfg(test)]
thread_local! {static FORCE_SHOWN:Cell<Option<Shown>>=const{Cell::new(None)};}
/// `advanced`: Windows' effects run now; `chosen`: the user's own transparency switch (Windows
/// may answer "no effects" just because the saver runs); `wanted`: "Glass in Energy Saver".
/// Plugged in, Windows reports the saver `Disabled` (not `Off`): that once made every live
/// panel opaque slate whenever the laptop was on the charger.
fn shown(advanced: bool, chosen: bool, saver: Result<EnergySaverStatus>, wanted: bool) -> Shown {
    match saver {
        Ok(EnergySaverStatus::On) if chosen && wanted => Shown::Still,
        Ok(s) if s != EnergySaverStatus::On && advanced => Shown::Live,
        _ => Shown::Solid,
    }
}
fn windows_allows() -> Shown {
    shown(
        UISettings::new()
            .and_then(|s| s.AdvancedEffectsEnabled())
            .unwrap_or(false),
        glass_sys::theme::transparency(),
        PowerManager::EnergySaverStatus(),
        tint::saver_glass(),
    )
}
/// Read once a second at most, and again when a preference changed. A forced glass value
/// (tests, proof pictures) stands for a machine with live glass.
fn glass_shown() -> Shown {
    use std::time::{Duration, Instant};
    #[cfg(test)]
    if let Some(forced) = FORCE_SHOWN.get() {
        return forced;
    }
    if tint::liquid_forced() {
        return Shown::Live;
    }
    let epoch = crate::preferences_epoch();
    if let Some((seen, at, on)) = EFFECTS.get()
        && seen == epoch
        && at.elapsed() < Duration::from_secs(1)
    {
        return on;
    }
    let on = windows_allows();
    EFFECTS.set(Some((epoch, Instant::now(), on)));
    on
}
/// Windows shows glass now, live or as still pictures: inner cards thin with it.
pub fn effects_on() -> bool {
    glass_shown() != Shown::Solid
}
/// Plates are still pictures (Energy Saver).
pub(crate) fn still_mode() -> bool {
    !tint::solid() && glass_shown() == Shown::Still
}
/// The glass value as 0 frosted .. 1 liquid, for callers that thin their own inner fills
/// with it (0 where plates mount solid: "Reduce transparency", or Windows shows no glass).
pub fn optical_mix() -> f32 {
    if tint::solid() || !effects_on() {
        0.
    } else {
        f32::from(tint::look_of(tint::drawing())) / 100.
    }
}
#[test]
fn inner_fills_stay_whole_where_plates_mount_solid() {
    // Energy saver with no still glass, or Windows' transparency effects off.
    let windows = |on| {
        EFFECTS.set(Some((
            crate::preferences_epoch(),
            std::time::Instant::now(),
            on,
        )))
    };
    windows(Shown::Live);
    assert_eq!(optical_mix(), f32::from(tint::liquid()) / 100.);
    windows(Shown::Solid);
    assert_eq!(optical_mix(), 0.);
    // Still glass thins the inner cards as real glass does.
    windows(Shown::Still);
    assert_eq!(optical_mix(), f32::from(tint::liquid()) / 100.);
    // A changed preference is read again, not remembered.
    EFFECTS.set(Some((
        crate::preferences_epoch().wrapping_sub(1),
        std::time::Instant::now(),
        Shown::Solid,
    )));
    assert_eq!(effects_on(), windows_allows() != Shown::Solid);
    EFFECTS.set(None);
}
impl Tune {
    /// Glass that can carry a picture, live or still.
    fn glass(&self) -> bool {
        self.body.is_some() || self.still
    }
    fn apply(&self, t: f32) -> Result<()> {
        self.t.set(t);
        let g = ((1. - t) * 100.).round() as u8;
        let look = look(g);
        if !tint::lens_sample() {
            self.clear_sample();
        } else if let Some(picture) = self.sample.borrow().as_ref() {
            (picture.look).InsertScalar(h!("Blur.BlurAmount"), look.soft * self.scale)?;
        }
        if let Some(body) = &self.body {
            body.InsertScalar(h!("Blur.BlurAmount"), look.blur)?;
        }
        if let Some((brush, rgb)) = &self.wash {
            brush.SetColor(crate::native::rgba(
                (rgb & 0xffffff) | u32::from(look.wash) << 24,
            ))?;
        }
        let show = |v: &Option<Visual>, opacity: f32| -> Result<()> {
            if let Some(v) = v {
                v.SetOpacity(opacity)?;
                v.SetIsVisible(opacity > 0.)?;
            }
            Ok(())
        };
        // The blurred backdrop is whole at every glass value: any share less shows that much of
        // the window behind, sharp. Clearer glass is less blur, wash and tint.
        show(&self.body_visual, 1.)?;
        show(&self.light, look.light)?;
        show(&self.line, look.line)?;
        self.expose();
        self.tint_fill(false)?;
        match &self.root {
            Some(root) => self.resize(root.Size()?),
            None => Ok(()),
        }
    }
    /// Draw only the glass layers that can be seen: no live bands under a whole picture, and
    /// no backdrop where an opaque fill of this window lies between (Windows' backdrop would
    /// show what is behind the window, a pink pill on a black bar).
    fn expose(&self) {
        let bare = self.covered.get();
        // (A landed picture covers it all.)
        let on = !self.pictured();
        for v in [&self.body_visual, &self.stack].into_iter().flatten() {
            let _ = v.SetIsVisible(on && !bare);
        }
    }
    /// Only over a live backdrop: a solid or fallback plate keeps its whole colour. Without a
    /// picture to judge by, the colour is strong enough for its ink over anything. `blend`:
    /// what is known just changed, so a plate on screen crossfades (150 ms).
    fn tint_fill(&self, blend: bool) -> Result<()> {
        let Some(fill) = self.fill.as_ref().filter(|_| self.glass()) else {
            return Ok(());
        };
        let g = ((1. - self.t.get()) * 100.).round() as u8;
        let (glass, kind) = (fill_opacity(g, self.fill_kind.get()), self.fill_kind.get());
        let rgb = self.fill_rgb.get();
        // The front app's own glass goes a step past the slider, on the bar and the Dock.
        let step = tint::app_step(self.surface);
        let to = match self.behind() {
            // Energy Saver and no picture anywhere in the window: nothing to see through.
            None if self.still && !self.nested && self.sample.borrow().is_none() => 1.,
            // On an opaque fill of its own window: that is what the ink was picked on.
            _ if self.covered.get() => glass,
            // The Dock carries icons, no words: its plate follows the slider on the wallpaper.
            // With no picture it lies over a window, which must be as soft as under the bar.
            _ if self.surface == Some(tint::Surface::Dock) => {
                let wall = self.sample.borrow().is_some() && !self.over_windows();
                if step == tint::AppLook::Clear {
                    APP_CLEAR_DOCK
                } else if wall {
                    glass
                } else {
                    glass.max(DIM)
                }
            }
            // A state's colour does not tell which ink it carries, nor does a card without words.
            Some(_) if kind == Fill::Colour || (kind == Fill::Song && self.ink.get().is_none()) => {
                glass
            }
            behind => {
                // "Clearer" on the bar: no dim, and with no picture only the main and second
                // ink are kept readable over anything. (A picked colour keeps its rule.)
                let clear = step == tint::AppLook::Clear && kind != Fill::Colour;
                // (A wallpaper picture, a widget's or the bar's, has no words to dim.)
                glass
                    .max(readable_as(
                        // (Words vote on the song card only: a glass plate is judged by its colour.)
                        (kind == Fill::Song).then(|| self.ink.get()).flatten(),
                        rgb,
                        behind.or(clear.then_some([0., 1.])),
                    ))
                    .max(if !clear && self.over_windows() {
                        DIM
                    } else {
                        0.
                    })
            }
        };
        let to = if step == tint::AppLook::Solid && !self.covered.get() {
            to.max(APP_SOLID)
        } else {
            to
        };
        if self.filled.replace(Some(to)) == Some(to) {
            return Ok(());
        }
        let motion = crate::input::feel();
        if blend && !motion.instant && sample::on_screen(self.hwnd) {
            return sample::fade(fill, to, motion).map(drop);
        }
        fill.StopAnimation(h!("Opacity"))?;
        fill.SetOpacity(to)
    }
    /// The darkest and brightest parts of the picture this window's plates are judged by.
    fn behind(&self) -> Option<[f32; 2]> {
        let light = |t: &Tune| {
            let now = t.sample.borrow().as_ref().map(|p| p.range());
            now.or_else(|| t.want.borrow().as_ref()?.light)
        };
        light(self).or_else(|| {
            let mut all = plates().into_iter().filter(|t| t.hwnd == self.hwnd);
            all.find_map(|t| light(&t))
        })
    }
    /// A picture came or went: every plate of this window follows.
    fn judge(&self, blend: bool) {
        let _ = self.tint_fill(blend);
        for t in plates().iter().filter(|t| t.hwnd == self.hwnd) {
            let _ = t.tint_fill(blend);
        }
    }
    fn resize(&self, size: Vector2) -> Result<()> {
        let k = 1. - self.t.get();
        for plane in &self.lens {
            plane.resize(size, k)?;
        }
        Ok(())
    }
}
thread_local! {
    static PLATES: RefCell<Vec<Weak<Tune>>> = const { RefCell::new(Vec::new()) };
    static SEEN: Cell<u32> = const { Cell::new(0) };
    static APP_SEEN: Cell<tint::AppLook> = const { Cell::new(tint::AppLook::Same) };
}
/// Every mounted plate of this thread.
fn plates() -> Vec<Rc<Tune>> {
    PLATES.with_borrow(|p| p.iter().filter_map(Weak::upgrade).collect())
}
/// The glass value moved since this thread last looked: retune its live plates.
pub(crate) fn follow() {
    let now = tint::generation();
    if SEEN.replace(now) == now {
        return;
    }
    // The app in front changed its look: the tint crosses over (`apply` then finds the same
    // value and leaves the fade running). A slider drag stays unblended.
    let app = tint::app_step(Some(tint::Surface::Bar));
    let switched = APP_SEEN.replace(app) != app;
    for tune in plates() {
        if switched {
            tune.t.set(frost(tune.surface));
            let _ = tune.tint_fill(true);
        }
        let _ = tune.apply(frost(tune.surface));
    }
}
/// The surface this thread named (lens policy) and how frosted every plate is now.
fn strength() -> (Option<tint::Surface>, f32) {
    (tint::drawing(), frost(tint::drawing()))
}
/// How frosted a plate of `surface` is: the front app's own glass counts on the bar and the
/// Dock (`tint::look_of`), the slider's value everywhere else.
fn frost(surface: Option<tint::Surface>) -> f32 {
    f32::from(100 - tint::look_of(surface)) / 100.
}
/// One (liquid) rim geometry serves every value: the old `glass_material` no longer picks one.
fn geometry(style: Style) -> Style {
    Style {
        frosted: false,
        ..style
    }
}
/// Copies of the backdrop on a small plate's live rim. Windows hands the backdrop over already
/// blurred (seen on a real screen, 2026-12-24), so more copies cost and show nothing.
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
        let on = switch_on(&glass_sys::settings_text(), "highlights");
        cache.set(Some((Instant::now(), on)));
        on
    })
}
/// A switch that is on unless its line says 0, false or off.
fn switch_on(settings: &str, key: &str) -> bool {
    !settings
        .lines()
        .filter_map(|l| l.split_once('='))
        .any(|(k, v)| k.trim() == key && matches!(v.trim(), "0" | "false" | "off"))
}
#[test]
fn highlights_key() {
    let shine = |s| switch_on(s, "highlights");
    assert!(shine("") && shine("highlights=1\r\n") && shine("x_highlights=0"));
    assert!(!shine("a=1\r\nhighlights=0\r\n") && !shine("highlights = off"));
    assert!(!switch_on("press_light=0", "press_light"));
}
thread_local! {static PRESS:std::cell::Cell<Option<(std::time::Instant,bool)>>=const{std::cell::Cell::new(None)};}
/// Settings > Appearance "Light where you press" (`press_light`, on by default), read like
/// `highlights`; applies at the next click.
pub(crate) fn press_light_on() -> bool {
    use std::time::{Duration, Instant};
    PRESS.with(|cache| {
        if let Some((stamp, on)) = cache.get()
            && stamp.elapsed() < Duration::from_secs(2)
        {
            return on;
        }
        let on = switch_on(&glass_sys::settings_text(), "press_light");
        cache.set(Some((Instant::now(), on)));
        on
    })
}

// Scale about the plate center, `depth` px at the sides (x) and at the top and bottom (y).
// Limit depth on narrow pills so the shoulders cannot fold over one another during
// interrupted resizes.
fn refraction(size: Vector2, depth: Vector2) -> windows_numerics::Matrix3x2 {
    let most = size.X.min(size.Y) * 0.32;
    let (x, y) = (depth.X.min(most), depth.Y.min(most));
    windows_numerics::Matrix3x2 {
        M11: 1. + 2. * x / size.X.max(1.),
        M12: 0.,
        M21: 0.,
        M22: 1. + 2. * y / size.Y.max(1.),
        M31: -x,
        M32: -y,
    }
}
impl Lighting {
    pub(crate) fn resize(&self, size: Vector2) -> Result<()> {
        self.tune.as_ref().map_or(Ok(()), |tune| tune.resize(size))
    }
    /// `layer` starts to fade out (`on`) or comes (back) in: it matters to a plate inside it.
    pub(crate) fn leaving(&self, layer: &ContainerVisual, on: bool) {
        let Some(t) = &self.tune else {
            return;
        };
        let mut up = t.root.as_ref().and_then(|r| r.cast::<Visual>().ok());
        while let Some(v) = up {
            if layer.cast::<Visual>().is_ok_and(|l| l == v) {
                return t.leaving.set(on);
            }
            up = v.Parent().ok().and_then(|p| p.cast().ok());
        }
    }
    /// Whether an opaque fill of the same window lies right under the plate.
    pub(crate) fn cover(&self, covered: bool) {
        if let Some(t) = &self.tune
            && t.covered.replace(covered) != covered
        {
            t.expose();
            let _ = t.tint_fill(false);
        }
    }
    /// A retained plate changed what its colour means (a tile switched on): no remount.
    pub(crate) fn set_fill(&self, kind: Fill) -> Result<()> {
        self.tune.as_ref().map_or(Ok(()), |tune| {
            tune.fill_kind.set(kind);
            tune.tint_fill(false)
        })
    }
    /// The words on a plate just mounted, known before a picture judges it (`adopt`): set after,
    /// the plate would show thin and then fade to what it needs.
    pub(crate) fn set_ink(&self, ink: Option<crate::Tone>) -> Result<()> {
        self.tune.as_ref().map_or(Ok(()), |tune| {
            tune.ink.set(ink);
            tune.tint_fill(false)
        })
    }
    /// The plate glides to another colour of its own.
    pub(crate) fn set_colour(&self, argb: u32, ink: Option<crate::Tone>) -> Result<()> {
        self.tune.as_ref().map_or(Ok(()), |tune| {
            tune.fill_rgb.set(argb & 0xffffff);
            tune.ink.set(ink);
            tune.tint_fill(true)
        })
    }
    /// A click at `at` (px inside the plate): a soft light spreads through the glass from
    /// there and is gone in 450 ms. Under the tint and the words, cut to the plate's outline.
    /// Only on live glass (none in Energy Saver or on a solid plate). Returns whether it lit.
    pub(crate) fn press_at(&self, ui: &Ui, at: [f32; 2], motion: crate::Motion) -> Result<bool> {
        let Some(t) = &self.tune else {
            return Ok(false);
        };
        let (Some(group), Some(mask), Some(_)) = (&t.group, &t.mask, &t.body) else {
            return Ok(false);
        };
        if t.covered.get() || motion.instant {
            return Ok(false);
        }
        let c = &ui.c;
        let mut press = t.press.borrow_mut();
        let (lights, next) = &mut *press;
        let slot = &mut lights[*next % 2];
        if slot.is_none() {
            let source = c.CreateSurfaceBrushWithSurface(&ui.materials().dot(ui)?)?;
            source.SetStretch(CompositionStretch::None)?;
            source.SetHorizontalAlignmentRatio(0.)?;
            source.SetVerticalAlignmentRatio(0.)?;
            // On top of the group, so under the tint and the content.
            let sprite = layer(c, group, &source.cast()?, Some(mask), 0.)?;
            *slot = Some(Light { sprite, source });
        }
        let Some(light) = slot else {
            return Ok(false);
        };
        *next += 1;
        let words = t.ink.get().unwrap_or_else(|| ink_on(t.fill_rgb.get()));
        let peak = match words {
            crate::Tone::Dark => 0.16,
            crate::Tone::Light => 0.45,
        };
        // Reduce motion: no spreading, one light of 120 DIP.
        let (from, to) = if motion.fade {
            (120., 120.)
        } else {
            (20., 220.)
        };
        let time = crate::effects::time(450., motion);
        let scale = c.CreateVector2KeyFrameAnimation()?;
        let offset = c.CreateVector2KeyFrameAnimation()?;
        let ease = crate::Curve::Enter.easing(c)?;
        for (key, radius) in [(0., from), (1., to)] {
            // (The offset is a straight function of the size, so one curve keeps them true.)
            let k = radius * t.scale / (DOT / 2) as f32;
            let half = k * (DOT / 2) as f32;
            scale.InsertKeyFrameWithEasingFunction(key, Vector2::new(k, k), &ease)?;
            let corner = Vector2::new(at[0] - half, at[1] - half);
            offset.InsertKeyFrameWithEasingFunction(key, corner, &ease)?;
        }
        scale.SetDuration(time)?;
        offset.SetDuration(time)?;
        light.source.StartAnimation(h!("Scale"), &scale)?;
        light.source.StartAnimation(h!("Offset"), &offset)?;
        let glow = c.CreateScalarKeyFrameAnimation()?;
        let out = crate::Curve::Out.easing(c)?;
        glow.InsertKeyFrame(0., 0.)?;
        glow.InsertKeyFrameWithEasingFunction(100. / 450., peak, &out)?;
        glow.InsertKeyFrameWithEasingFunction(1., 0., &out)?;
        glow.SetDuration(time)?;
        light.sprite.StartAnimation(h!("Opacity"), &glow)?;
        Ok(true)
    }
    /// Start the key light a little bright and let it settle to where it rests, in one
    /// compositor animation. False on a plate without lit glass (plain or solid).
    pub(crate) fn catch_light(&self, motion: crate::Motion) -> Result<bool> {
        let Some((_, key)) = &self.lights else {
            return Ok(false);
        };
        if self.tune.as_ref().is_none_or(|t| t.body.is_none()) {
            return Ok(false);
        }
        let rest = key.Intensity()?;
        let c = key.Compositor()?;
        let animation = c.CreateScalarKeyFrameAnimation()?;
        animation.InsertKeyFrame(0., rest + 0.45)?;
        animation.InsertKeyFrameWithEasingFunction(1., rest, &crate::Curve::Out.easing(&c)?)?;
        animation.SetDuration(crate::effects::time(220., motion))?;
        key.StartAnimation(h!("Intensity"), &animation)?;
        Ok(true)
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
    /// How deep the curved live rim bends (px), as the still's lens does (`bend.rs`); 0: a big
    /// panel, which keeps its picture and the two cheap straight bands.
    reach: u32,
    /// Its largest pull along an edge (px), as the still's.
    along: u32,
}
#[derive(Clone)]
struct Maps {
    bands: Vec<(Edge, CompositionNineGridBrush, f32, f32)>,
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
}

/// The picture a plate's rim bends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Still {
    None,
    /// The screen behind it, read once while the surface is still hidden.
    Screen,
    /// The wallpaper, for a surface that is always up.
    Wall,
}
pub(crate) fn still(surface: Option<tint::Surface>, g: u8, game: bool) -> Still {
    use tint::Surface::{Bar, Dock, Menus};
    // (In Energy Saver the picture is the whole glass, so the slider's frosted end has one too.)
    let g = if still_mode() { g.max(1) } else { g };
    match surface {
        _ if game => Still::None,
        s if keeps_still(s) => Still::Screen,
        Some(Menus) if g > 0 => Still::Screen,
        Some(Bar | Dock) if g > 0 => Still::Wall,
        _ => Still::None,
    }
}
/// A big panel keeps its picture at every glass value, for as long as it is open.
pub(crate) fn keeps_still(surface: Option<tint::Surface>) -> bool {
    use tint::Surface::{Apps, Games};
    matches!(surface, Some(Apps | Games))
}
/// The plate's short side is over 96 DIP.
fn big(size: Vector2, scale: f32) -> bool {
    size.X.min(size.Y) > 96. * scale
}
/// Which live bands a plate gets. Small plates: `Pill`. Big ones: `Edges`, also under a still
/// picture, so the rim never goes empty when that fades. The menu bar and Dock keep theirs on
/// battery too (the owner's look; over the bare wallpaper a picture covers them, and they cost
/// nothing there).
/// In a game nothing new: a big plate has none, a small one only on mains.
fn policy(big: bool, mains: bool, game: bool) -> Lens {
    if (!mains && game) || (big && game) {
        Lens::Off
    } else if big {
        Lens::Edges
    } else {
        Lens::Pill
    }
}
pub(crate) fn live_lens(size: Vector2, scale: f32, style: Style) -> Lens {
    // (A still plate has no live glass at all, or it would mount again on every layout.)
    if geometry(style).frosted || still_mode() {
        return Lens::Off;
    }
    policy(big(size, scale), on_mains(), game_active())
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
            Self::Left => (0., 0., d, h),
            Self::Right => (w - d, 0., d, h),
        };
        (Vector2::new(x, y), Vector2::new(a, b))
    }
    /// The same strip, `d` px deep, tied to whatever size the plate has: (relative offset,
    /// offset, relative size, size). The compositor moves it with a resizing plate.
    fn anchor(self, d: f32) -> [Vector2; 4] {
        let v = Vector2::new;
        let (o, one) = (v(0., 0.), v(1., 1.));
        match self {
            Self::Whole => [o, o, one, o],
            Self::Top => [o, o, v(1., 0.), v(0., d)],
            Self::Bottom => [v(0., 1.), v(0., -d), v(1., 0.), v(0., d)],
            Self::Left => [o, o, v(0., 1.), v(d, 0.)],
            Self::Right => [v(1., 0.), v(-d, 0.), v(0., 1.), v(d, 0.)],
        }
    }
}
fn local_lens(size: Vector2, depth: Vector2, at: Vector2) -> windows_numerics::Matrix3x2 {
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
    /// This copy's shift (px): along the edge it lies at, and towards the inside.
    depth: f32,
    normal: f32,
}
impl Plane {
    fn resize(&self, size: Vector2, k: f32) -> Result<()> {
        let (at, extent) = self.edge.rect(size, self.width);
        if self.edge != Edge::Whole {
            let d = if matches!(self.edge, Edge::Top | Edge::Bottom) {
                extent.Y
            } else {
                extent.X
            };
            let [rel_at, offset, rel, add] = self.edge.anchor(d);
            self.visual
                .SetRelativeOffsetAdjustment(Vector3::new(rel_at.X, rel_at.Y, 0.))?;
            self.visual
                .SetOffset(Vector3::new(offset.X, offset.Y, 0.))?;
            self.visual.SetRelativeSizeAdjustment(rel)?;
            self.visual.SetSize(add)?;
        }
        // A short edge is pulled less (`bend.rs`). One copy of a small plate serves all four
        // edges, so it follows the long ones.
        // As far as the still rim bends (`bend.rs`): the whole backdrop is bent, none of it
        // lies unbent under a small plate's copy, so the clear end pulls a little less.
        let k = match self.edge {
            Edge::Whole => k * (1. - (CLEAR_END * k).powf(1.5)),
            _ => k,
        };
        let along = |side: f32| self.depth.min(bend::ALONG_EDGE * side) * k;
        let normal = self.normal * k;
        let tall = size.Y > size.X;
        let shift = match self.edge {
            Edge::Top | Edge::Bottom => Vector2::new(along(size.X), normal),
            Edge::Left | Edge::Right => Vector2::new(normal, along(size.Y)),
            Edge::Whole if tall => Vector2::new(normal, along(size.Y)),
            Edge::Whole => Vector2::new(along(size.X), normal),
        };
        self.props
            .InsertMatrix3x2(h!("Lens.TransformMatrix"), local_lens(size, shift, at))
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
        let refract = if style.frosted {
            Lens::Off
        } else {
            policy(big(size, scale), true, false)
        };
        let reach =
            if refract == Lens::Off || (refract == Lens::Edges && keeps_still(tint::drawing())) {
                0.
            } else {
                bend::REACH * (bend::band(limit * 2. / scale) * scale).min(limit)
            };
        Self {
            radius: radius.min(limit).round().clamp(0., 256.) as u32,
            rim: (scale * if style.frosted { 2. } else { 11. })
                .round()
                .clamp(1., (limit * 0.60).floor().clamp(1., 32.)) as u32,
            frosted: style.frosted,
            refract,
            reach: reach.round() as u32,
            // A scale pulls in a straight line where the still's push is a dome: a fifth more
            // meets it along the edge.
            along: (1.2 * bend::ALONG.0 * reach).min(11.5 * scale).round() as u32,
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
                // (A high power: the lit rim stays by the outline and dies away with no edge.)
                planes[2].extend([byte(0.8 * alpha * e.powi(4)); 4]);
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
                    let depth = if self.reach > 0 {
                        // The still's own lens profile, so the two bend alike.
                        lip(-d, self.reach) * 0.5 * count as f32
                    } else {
                        e * e * (3. - 2. * e) * count as f32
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
        }
    }
    /// The corner and the lip: what a nine-grid must not stretch.
    fn inset(self) -> u32 {
        self.radius.max(self.rim).max(self.reach)
    }
    fn side(self) -> u32 {
        2 * self.inset() + 3
    }
    fn strip_width(self) -> u32 {
        // Allow the transformed brush to read past the visible shoulder.
        self.radius.max(match self.reach {
            0 => (self.rim * 23).div_ceil(10) + 1,
            reach => reach + reach / 8 + 1,
        })
    }
    /// One edge's piece of a band's mask, `strip_width` deep and `side` long. In a corner the
    /// top strip takes over from the side one smoothly (they shift differently), as the still's
    /// lens turns there.
    fn strip(self, band: &[u8], edge: Edge) -> Vec<u8> {
        let (side, width, inset) = (self.side(), self.strip_width(), self.inset());
        let horizontal = matches!(edge, Edge::Top | Edge::Bottom);
        let (w, h) = if horizontal {
            (side, width)
        } else {
            (width, side)
        };
        let lip_at = |v: u32| lip(v as f32 + 0.5, self.reach.max(self.rim));
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                // In from this edge, and along it from the nearest end.
                let (d, run) = match edge {
                    Edge::Top => (y, x),
                    Edge::Bottom => (h - y - 1, x),
                    Edge::Left => (x, y),
                    _ => (w - x - 1, y),
                };
                if d >= inset {
                    continue;
                }
                let end = run.min(side - 1 - run);
                let (dx, dy) = if horizontal { (end, d) } else { (d, end) };
                let (bx, by) = (lip_at(dx).powi(2), lip_at(dy).powi(2));
                let top = if bx + by > 0. { by / (bx + by) } else { 1. };
                let (sx, sy) = if horizontal { (run, d) } else { (d, run) };
                let a = f32::from(band[((sy * side + sx) * 4 + 3) as usize]) / 255.;
                // Source-over: top over side must come to `a` again, each with its own share.
                let a = if horizontal {
                    a * top
                } else if a * top < 1. {
                    a * (1. - top) / (1. - a * top)
                } else {
                    0.
                };
                let dst = ((y * w + x) * 4) as usize;
                pixels[dst..dst + 4].fill((255. * a).round() as u8);
            }
        }
        pixels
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
            brush.SetInsets(p.inset() as f32)?;
            brush.SetIsCenterHollow(hollow)?;
            brush.SetSource(&source)?;
            Ok(brush)
        };
        // All planes share the same capsule radius. Only the relief
        // depth uses the narrow rim. The stretch band stays flat.
        let [normals, body, rim, line, bands @ ..] = self.pixels();
        let mut fields = Vec::new();
        for (i, band) in bands.into_iter().take(self.band_count()).enumerate() {
            let part = (i + 1) as f32 / self.band_count() as f32;
            let [along, normal] = if self.reach > 0 {
                [self.along as f32, bend::NORMAL * self.reach as f32].map(|v| v * part)
            } else {
                // Straight copies of a big panel, about as far as its still looks inward.
                [self.rim as f32 * 0.55 * part; 2]
            };
            if self.refract == Lens::Pill {
                fields.push((Edge::Whole, grid(self, band, true)?, along, normal));
                continue;
            }
            // Crop the cached contour, padding only the inner side with transparent pixels.
            // The top and bottom strips lie over the side ones in the corners.
            let side = self.side();
            let inset = self.inset();
            let width = self.strip_width();
            for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
                let horizontal = matches!(edge, Edge::Top | Edge::Bottom);
                let (w, h) = if horizontal {
                    (side, width)
                } else {
                    (width, side)
                };
                let pixels = self.strip(&band, edge);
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
                let inset = inset as f32;
                if horizontal {
                    mask.SetInsetsWithValues(inset, 0., inset, 0.)?;
                } else {
                    mask.SetInsetsWithValues(0., inset, 0., inset)?;
                }
                mask.SetSource(&source)?;
                fields.push((edge, mask, along, normal));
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

/// The lens profile of `bend.rs` at `depth` px in, times two: 2 at the outline, 0 with no
/// slope at `reach`.
fn lip(depth: f32, reach: u32) -> f32 {
    let c = (1. - depth / reach.max(1) as f32).clamp(0., 1.);
    c * c * (1. + c)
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
        reach: 0,
        along: 0,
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
/// One pixel of the shadow mask (`size` px: the plate grown by `reach` all round): nothing
/// inside the plate, else a squared falloff from the plate's outline moved `drop` px down.
fn shadow_alpha(
    (x, y): (u32, u32),
    (w, h): (u32, u32),
    radius: u32,
    continuous: bool,
    reach: u32,
    drop: u32,
) -> u8 {
    let shape = Profile {
        radius,
        rim: 1,
        frosted: false,
        continuous,
        refract: Lens::Off,
        reach: 0,
        along: 0,
    };
    let half = Vector2::new(w as f32 / 2. - reach as f32, h as f32 / 2. - reach as f32);
    let (u, v) = (
        x as f32 + 0.5 - w as f32 / 2.,
        y as f32 + 0.5 - h as f32 / 2.,
    );
    let outside = (shape.distance(u, v + drop as f32, half) + 0.5).clamp(0., 1.);
    let far = (shape.distance(u, v, half) / reach.max(1) as f32).clamp(0., 1.);
    (255. * outside * (1. - far) * (1. - far)).round() as u8
}
#[test]
fn a_shadow_is_clear_inside_and_falls_downwards() {
    // 16 px reach, 4 px drop, 8 px corners: a 49 x 53 mask; the plate spans y 12..33.
    let at = |x, y| shadow_alpha((x, y), (49, 53), 8, false, 16, 4);
    let mid = 24;
    assert_eq!(at(mid, 22), 0, "inside the plate");
    assert_eq!(at(mid, 12), 0, "the plate's top row");
    assert!(at(mid, 34) > 200, "just under the plate");
    assert!(at(mid, 34) > at(mid, 10), "heavier below than above");
    assert_eq!(
        (at(mid, 0), at(mid, 52), at(0, mid)),
        (0, 0, 0),
        "no hard edge"
    );
    for y in 34..52 {
        assert!(at(mid, y) >= at(mid, y + 1));
    }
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
#[test]
fn what_a_plate_may_be() {
    use EnergySaverStatus as S;
    let at = |advanced, chosen, saver, wanted| shown(advanced, chosen, Ok(saver), wanted);
    // On the charger.
    assert_eq!(at(true, true, S::Disabled, true), Shown::Live);
    assert_eq!(at(true, true, S::Off, false), Shown::Live);
    assert_eq!(at(false, true, S::Off, true), Shown::Solid);
    // The saver, whatever Windows says about effects meanwhile.
    for advanced in [true, false] {
        assert_eq!(at(advanced, true, S::On, true), Shown::Still);
        assert_eq!(at(advanced, true, S::On, false), Shown::Solid);
        assert_eq!(at(advanced, false, S::On, true), Shown::Solid);
    }
    assert_eq!(
        shown(true, true, Err(E_FAIL.into()), true),
        Shown::Solid,
        "a failed read"
    );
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
    /// Glass, live or still. False with "Reduce transparency": plates and panels mount solid.
    pub(crate) fn effects(&self) -> bool {
        !tint::solid() && effects_on()
    }
    /// Live glass: the only case that makes a host backdrop.
    pub(crate) fn live(&self) -> bool {
        !tint::solid() && glass_shown() == Shown::Live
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
        self.shadows.borrow_mut().clear();
        self.filters.borrow_mut().clear();
        self.lighting.borrow_mut().take();
        self.lens.borrow_mut().take();
        self.dot.borrow_mut().take();
    }
    fn dot(&self, ui: &Ui) -> Result<CompositionDrawingSurface> {
        if let Some(dot) = self.dot.borrow().clone() {
            return Ok(dot);
        }
        let half = DOT as f32 / 2.;
        let pixels: Vec<u8> = (0..DOT * DOT)
            .flat_map(|i| {
                let [x, y] = [i % DOT, i / DOT].map(|v| (v as f32 + 0.5 - half) / half);
                let a = (1. - (x * x + y * y)).max(0.);
                [(255. * a * a).round() as u8; 4]
            })
            .collect();
        let n = Node::leaf(
            DOT,
            DOT,
            Paint::Image {
                width: DOT,
                height: DOT,
                bgra: pixels.into(),
            },
        )?;
        let dot = ui.raster(&n, 1.)?;
        self.dot.replace(Some(dot.clone()));
        self.created.set(self.created.get() + 1);
        Ok(dot)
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
    /// The nine-grid shadow mask for a plate of corner `radius` px: `reach` px out, `drop`
    /// px down, hollow where the plate is.
    pub(crate) fn shadow_mask(
        &self,
        ui: &Ui,
        c: &Compositor,
        radius: u32,
        continuous: bool,
        (reach, drop): (u32, u32),
    ) -> Result<CompositionNineGridBrush> {
        let inset = reach + radius;
        let key = (radius, continuous, reach);
        let cached = self.shadows.borrow().get(&key).cloned();
        let source = match cached {
            Some(source) => source,
            None => {
                let (w, h) = (2 * inset + 1, 2 * inset + drop + 1);
                let pixels: Vec<u8> = (0..h)
                    .flat_map(|y| (0..w).map(move |x| (x, y)))
                    .flat_map(|(x, y)| {
                        [shadow_alpha((x, y), (w, h), radius, continuous, reach, drop); 4]
                    })
                    .collect();
                let n = Node::leaf(
                    w,
                    h,
                    Paint::Image {
                        width: w,
                        height: h,
                        bgra: pixels.into(),
                    },
                )?;
                let source = c.CreateSurfaceBrushWithSurface(&ui.raster(&n, 1.)?)?;
                source.SetStretch(CompositionStretch::Fill)?;
                let mut cache = self.shadows.borrow_mut();
                crate::make_room(&mut cache, 16);
                cache.insert(key, source.clone());
                self.created.set(self.created.get() + 1);
                source
            }
        };
        let mask = c.CreateNineGridBrush()?;
        let side = inset as f32;
        mask.SetInsetsWithValues(side, side, side, (inset + drop) as f32)?;
        mask.SetIsCenterHollow(true)?;
        mask.SetSource(&source)?;
        Ok(mask)
    }
    pub(crate) fn backdrop(
        &self,
        c: &Compositor,
        source: &CompositionBrush,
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
            *factory = Some(c.CreateEffectFactory(&blur::shine(&effect.cast()?)?)?);
            self.created.set(self.created.get() + 1);
        }
        let brush = factory.as_ref().ok_or(E_FAIL)?.CreateBrush()?;
        brush.SetSourceParameter(h!("Normals"), &maps.normals)?;
        let ambient = c.CreateAmbientLight()?;
        ambient.SetIntensity(0.38)?;
        let key = c.CreateDistantLight()?;
        // Without a space of its own a distant light lights nothing: the rim was a dark band.
        key.SetCoordinateSpace(root)?;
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
        fill: Option<(Visual, Fill, u32)>,
        nested: bool,
    ) -> Result<Lighting> {
        let size = root.Size()?;
        let mut profile = Profile::new(size, radius_px, scale, style);
        let (surface, t) = strength();
        profile.refract = live_lens(size, scale, style);
        if !self.proof
            && still(surface, tint::liquid(), false) == Still::Screen
            && !sample::on_screen(hwnd)
        {
            // The reveal follows: have the privacy watch current by then. (An open panel's
            // picture is not taken again.)
            sample::demand();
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
        let mut tune = Tune {
            surface,
            hwnd,
            root: Some(root.clone()),
            group: Some(group.clone()),
            mask: Some(maps.body.clone()),
            corner: (profile.radius, profile.continuous),
            scale,
            ..Default::default()
        };
        // Every level's layers are built once; the level only sets their opacities and the
        // blur radius (`Tune::apply`). Hidden layers (opacity 0) cost DWM nothing.
        let live = |tune: &mut Tune| -> Result<()> {
            let source: CompositionBrush = if self.proof {
                c.CreateBackdropBrush()?.cast()?
            } else {
                blur::enable(hwnd)?;
                c.CreateHostBackdropBrush()?.cast()?
            };
            let body = self.backdrop(c, &source, 0, style.wash)?;
            let effect = body.cast::<CompositionEffectBrush>()?;
            tune.body = Some(effect.Properties()?);
            if style.wash != 0 {
                tune.wash = Some((effect.GetSourceParameter(h!("Tint"))?.cast()?, style.wash));
            }
            // The body and its bent bands are one layer at the body's opacity: laid over each
            // other they would let less through at the rim, a frame round the plate.
            let glass = c.CreateLayerVisual()?;
            glass.SetRelativeSizeAdjustment(Vector2::new(1., 1.))?;
            group.Children()?.InsertAtTop(&glass)?;
            let glass_in: ContainerVisual = glass.cast()?;
            layer(c, &glass_in, &body, Some(&maps.body), 1.)?;
            tune.body_visual = Some(glass.cast()?);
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
                for (edge, mask, depth, normal) in &maps.bands {
                    let fx = factory.as_ref().ok_or(E_FAIL)?.CreateBrush()?;
                    fx.SetSourceParameter(h!("Field"), mask)?;
                    let props = fx.Properties()?;
                    let plane = c.CreateLayerVisual()?;
                    if *edge == Edge::Whole {
                        plane.SetRelativeSizeAdjustment(Vector2::new(1., 1.))?;
                    }
                    plane.SetEffect(&fx)?;
                    // A pop-up's wide strips take the body's stronger colour like the small
                    // plates' copies: without it they were a grey frame. A big panel's two
                    // narrow bands skip that second blur pass.
                    if strip && profile.reach == 0 {
                        layer(c, &plane.cast()?, &source, None, 1.)?;
                    } else {
                        layer(c, &plane.cast()?, &body, None, 1.)?;
                    }
                    stack.Children()?.InsertAtTop(&plane)?;
                    lens.push(Plane {
                        visual: plane,
                        props,
                        edge: *edge,
                        width: profile.strip_width() as f32,
                        depth: *depth,
                        normal: *normal,
                    });
                }
                glass_in.Children()?.InsertAtTop(&stack)?;
                Ok(stack)
            };
            if profile.refract != Lens::Off {
                match build(&mut tune.lens) {
                    Ok(stack) => tune.stack = Some(stack.cast()?),
                    Err(_) => tune.lens.clear(),
                }
            }
            Ok(())
        };
        // One opaque layer: a solid plate, and what lies under a still plate's picture.
        let solid = || -> Result<()> {
            let light = self.light_theme();
            layer(
                c,
                &group,
                &color(c, if light { 0xf6f9fe } else { 0x171e2b }, 255)?,
                Some(&maps.body),
                1.,
            )
            .map(drop)
        };
        if still_mode() {
            (tune.still, tune.nested) = (true, nested);
            if !nested {
                solid()?;
            }
        } else if self.proof && !tint::solid() {
            live(&mut tune)?
        } else if !effects || live(&mut tune).is_err() {
            tune = Tune {
                surface,
                hwnd,
                ..Default::default()
            };
            group.Children()?.RemoveAll()?;
            solid()?;
        }
        let mut lights = Lighting::default();
        if highlights()
            && let Ok((lit, glow)) = self.light(c, &group, &maps, style)
        {
            lights = lit;
            tune.light = Some(glow);
        }
        lights.refract = profile.refract;
        if let Some((sprite, kind, argb)) = fill {
            tune.fill = Some(sprite);
            tune.fill_rgb.set(argb & 0xffffff);
            tune.fill_kind.set(kind);
        }
        // The tint is a sibling, not part of the backdrop. A reflection
        // behind it loses up to 90% of its brightness on text-heavy plates.
        let face = if tune.glass() { root } else { &group };
        tune.line = Some(layer(c, face, &maps.line.cast()?, None, 1.)?.cast()?);
        tune.apply(t)?;
        root.Children()?.InsertAtBottom(&group)?;
        let tune = Rc::new(tune);
        PLATES.with_borrow_mut(|plates| {
            plates.retain(|p| p.strong_count() > 0);
            plates.push(Rc::downgrade(&tune));
        });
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
    fn moving_the_value_mounts_no_plate() -> Result<()> {
        let ui = Ui::new_proof()?;
        let node = || -> Result<Node> {
            Ok(Node::leaf(
                336,
                204,
                Paint::Rect {
                    argb: 0x40172648,
                    radius: 28.,
                    border: None,
                },
            )?
            .keyed(2)
            .material(Style::default())
            .transparent())
        };
        tint::set_liquid(100);
        PLATES.with_borrow_mut(Vec::clear);
        // No picture: solid enough for its ink at every value.
        let blind = readable(0x172648, None);
        let mut host = ui.host(crate::Kind::Bar, &node()?, 100, false)?;
        let plates =
            || PLATES.with_borrow(|p| p.iter().filter_map(Weak::upgrade).collect::<Vec<_>>());
        let t = plates().pop().expect("the plate");
        let shows = |want: f32| {
            let got = t.fill.as_ref().expect("tint").Opacity().expect("opacity");
            assert!((got - want).abs() < 0.001, "{got} {want}");
        };
        shows(blind);
        for g in [50, 0, 100] {
            tint::set_liquid(g);
            follow();
            shows(blind);
            host.set_tree(node()?)?;
            shows(blind);
            let now = plates();
            assert!(
                now.len() == 1 && Rc::ptr_eq(&now[0], &t),
                "remounted at {g}"
            );
        }
        // What the colour means changes in place too.
        t.covered.set(true);
        host.set_tree(node()?.colour_fill())?;
        shows(0.35);
        host.set_tree(node()?.song_fill())?;
        shows(0.240);
        assert!(Rc::ptr_eq(&plates()[0], &t));
        Ok(())
    }
    #[test]
    fn the_dock_over_a_window_is_dimmed_like_the_bar() -> Result<()> {
        let ui = Ui::new_proof()?;
        tint::force_liquid(Some(100));
        for (surface, want) in [
            (tint::Surface::Dock, DIM),
            (tint::Surface::Menus, readable(0x172648, None)),
        ] {
            tint::draw_as(Some(surface));
            PLATES.with_borrow_mut(Vec::clear);
            let paint = Paint::Rect {
                argb: 0x4017_2648,
                radius: 20.,
                border: None,
            };
            let node = Node::leaf(200, 60, paint)?
                .keyed(2)
                .material(Style::default());
            let _host = ui.host(crate::Kind::Bar, &node, 100, false)?;
            let t = plates().pop().expect("the plate");
            assert_eq!(t.filled.get(), Some(want), "{surface:?}");
        }
        tint::force_liquid(None);
        tint::draw_as(None);
        Ok(())
    }
    /// The pixels (packed BGRA) of a hidden proof host once its scene settled.
    pub(super) fn shot(host: &crate::Host) -> Result<Vec<u8>> {
        use crate::{Input, diagnostics};
        use std::time::{Duration, Instant};
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(250) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(12))?;
        }
        let mut observer = diagnostics::Observer::proof(host)?;
        let mut out = Vec::new();
        while out.is_empty() {
            assert!(start.elapsed() < Duration::from_secs(5), "no frame");
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(12))?;
            observer.inspect_fixture(None, |_, _, px| out = px.to_vec())?;
        }
        Ok(out)
    }
    /// A 240 x 160 DIP picture (one colour per DIP) with a 192 x 112 plate 24 DIP in.
    pub(super) fn over(
        ui: &Ui,
        plate: u32,
        radius: f32,
        at: impl Fn(u32, u32) -> u32,
    ) -> Result<(crate::Host<'_>, Rc<Tune>, Vec<u8>)> {
        let wall: Vec<u8> = (0..160)
            .flat_map(|y| (0..240).map(move |x| (x, y)))
            .flat_map(|(x, y)| at(x, y).to_le_bytes())
            .collect();
        let back = Node::leaf(
            240,
            160,
            Paint::Image {
                width: 240,
                height: 160,
                bgra: wall.clone().into(),
            },
        )?
        .keyed(3);
        let plate = Node::leaf(
            192,
            112,
            Paint::Rect {
                argb: plate,
                radius,
                border: None,
            },
        )?
        .keyed(2)
        .material(Style::default());
        let scene = Node::leaf(240, 160, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(0, 0, back), (24, 24, plate)])?;
        let host = ui.host(crate::Kind::Bar, &scene, 100, false)?;
        let t = PLATES
            .with_borrow(|p| p.iter().rev().find_map(Weak::upgrade))
            .ok_or(E_FAIL)?;
        Ok((host, t, wall))
    }
    /// From the outline to the middle nothing steps: across the top edge, the left edge and in
    /// along a corner's diagonal, over stripes running with the walk and over black, the mean
    /// and the contrast of a small window change little from one pixel to the next. The bend
    /// still moves a line that can still be seen. A small card at 100 % and a panel at 200 %.
    #[test]
    fn a_plate_has_no_seam_between_its_rim_and_its_middle() -> Result<()> {
        let ui = Ui::new_proof()?;
        tint::draw_as(Some(tint::Surface::Menus));
        tint::force_lens(Some((75, true)));
        // What `at` paints (its pixels are the screen's), and a plate 24 DIP in, with its
        // picture. All in DIPs but the pixels read back.
        let plate = |[w, h, scale]: [u32; 3], argb: u32, at: &dyn Fn(u32, u32) -> u32| {
            let [sw, sh] = [w, h].map(|v| v * scale / 100);
            let wall: Vec<u8> = (0..sh)
                .flat_map(|y| (0..sw).map(move |x| (x, y)))
                .flat_map(|(x, y)| at(x, y).to_le_bytes())
                .collect();
            let back = Paint::Image {
                width: sw,
                height: sh,
                bgra: wall.clone().into(),
            };
            let plate = Node::leaf(
                w - 48,
                h - 48,
                Paint::Rect {
                    argb,
                    radius: 28.,
                    border: None,
                },
            )?
            .keyed(2)
            .material(Style {
                squircle: true,
                wash: argb & 0xffffff,
                ..Default::default()
            });
            let scene = Node::leaf(w, h, Paint::Empty)?
                .keyed(1)
                .transparent()
                .with_children(vec![
                    (0, 0, Node::leaf(w, h, back)?.keyed(3)),
                    (24, 24, plate),
                ])?;
            let host = ui.host(crate::Kind::Bar, &scene, scale, false)?;
            host.proof_lens(&wall, [sw, sh])?;
            shot(&host)
        };
        // Mean and contrast (green) of the 8 x 8 window whose corner is `x`, `y`.
        let window = |px: &[u8], wide: u32, x: u32, y: u32| -> (f32, f32) {
            let v: Vec<f32> = (y..y + 8)
                .flat_map(|y| (x..x + 8).map(move |x| (x, y)))
                .map(|(x, y)| f32::from(px[((y * wide + x) * 4 + 1) as usize]))
                .collect();
            let lo = v.iter().copied().fold(255., f32::min);
            let hi = v.iter().copied().fold(0., f32::max);
            (v.iter().sum::<f32>() / 64., hi - lo)
        };
        let stripe = |v: u32| {
            if (v / 4).is_multiple_of(2) {
                0xffffffff
            } else {
                0xff000000
            }
        };
        // The largest step between neighbours, and the largest distance from the walk's end in
        // the middle: (mean, contrast) of each, and where.
        let mut worst: [(f32, String); 4] = Default::default();
        type At = fn(u32, [u32; 2]) -> [u32; 2];
        let walks: [(&str, At); 3] = [
            ("top", |d, [w, _]| [w / 2, 24 + d]),
            ("left", |d, [_, h]| [24 + d, h / 2]),
            ("corner", |d, _| [24 + d, 24 + d]),
        ];
        for (surface, size) in [
            (tint::Surface::Menus, [320, 240, 100]),
            (tint::Surface::PANEL, [420, 560, 200]),
        ] {
            tint::draw_as(Some(surface));
            let wide = size[0] * size[2] / 100;
            // (In pixels, at this scale.)
            let px = |dip: u32| dip * size[2] / 100;
            for g in [100, 50, 0] {
                tint::force_liquid(Some(g));
                for argb in [0x40f6f9feu32, 0x40171e2b] {
                    // (Stripes upright, stripes lying, and black: one picture each.)
                    let under: [&dyn Fn(u32, u32) -> u32; 3] =
                        [&|x, _| stripe(x), &|_, y| stripe(y), &|_, _| 0xff202020];
                    for (kind, under) in under.into_iter().enumerate() {
                        let shot = plate(size, argb, under)?;
                        // (Stripes running with the walk; the corner crosses upright ones.)
                        for (name, walk) in walks {
                            if (kind == 0 && name == "left") || (kind == 1 && name != "left") {
                                continue;
                            }
                            // (From inside the 1 px lit line; the corner's arc ends some 8 DIP
                            // in.)
                            let from = if name == "corner" { 10 } else { 3 };
                            let [x, y] = walk(0, [size[0], size[1]]).map(px);
                            let seen: Vec<_> = (px(from)..px(64))
                                .map(|d| {
                                    let across = if name == "top" { 0 } else { d };
                                    let down = if name == "left" { 0 } else { d };
                                    window(&shot, wide, x + across, y + down)
                                })
                                .collect();
                            let middle = seen[seen.len() - 1];
                            for (i, s) in seen.windows(2).enumerate() {
                                let found = [
                                    (s[0].0 - s[1].0).abs(),
                                    (s[0].1 - s[1].1).abs(),
                                    (s[0].0 - middle.0).abs(),
                                    (s[0].1 - middle.1).abs(),
                                ];
                                for (w, v) in worst.iter_mut().zip(found) {
                                    if v > w.0 {
                                        let d = i as u32 + px(from);
                                        let at = format!("{size:?} {g} {argb:x} {name} {kind}");
                                        *w = (v, format!("{at} {d} px in"));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        eprintln!("step, step, off, off (mean, contrast): {worst:?}");
        // Levels of 255. A step a pixel: 3 of mean, 8 of contrast (the lit rim's own falloff is
        // about 2). Off the middle anywhere: 16, a sixteenth of the range, the most it adds.
        for ((v, at), most) in worst.iter().zip([3., 8., 16., 16.]) {
            assert!(*v <= most, "a seam: {v:.1} over {most} at {at}: {worst:?}");
        }
        // The bend: a black bar across the top edge sits elsewhere in the rim than below it,
        // and stands out there: 60 levels of 255 at 100, 20 at 50.
        tint::draw_as(Some(tint::Surface::Menus));
        for (g, least) in [(100, 60.), (50, 20.)] {
            tint::force_liquid(Some(g));
            let bar = plate([320, 240, 100], 0x40f6f9fe, &|x, _| {
                if (60..68).contains(&x) {
                    0xff000000
                } else {
                    0xffffffff
                }
            })?;
            // Where the bar is seen on row `y`, and how dark it is against the row's white.
            let seen = |y: u32| {
                let green = |x: u32| f32::from(bar[((y * 320 + x) * 4 + 1) as usize]);
                let dark = |x: u32| (green(110) - green(x) - 8.).max(0.);
                let (sum, at) =
                    (36..100).fold((0., 0.), |(s, a), x| (s + dark(x), a + dark(x) * x as f32));
                let most = (36..100).map(|x| green(110) - green(x)).fold(0., f32::max);
                (at / sum, most)
            };
            let (rim, below) = (seen(27), seen(90));
            let moved = (rim.0 - below.0).abs();
            eprintln!("{g}: bend {moved:.1} px, line {:.0} levels", rim.1);
            assert!(moved >= 3., "{g}: the bend: {moved}");
            assert!(rim.1 >= least, "{g}: the bent line shows: {}", rim.1);
        }
        tint::force_liquid(None);
        tint::force_lens(None);
        tint::draw_as(None);
        Ok(())
    }

    /// Proof pictures to look at, of made-up content only, into `SEAM_OUT`.
    #[test]
    #[ignore = "writes pictures: SEAM_OUT"]
    fn seam_pictures() -> Result<()> {
        let out = std::path::PathBuf::from(std::env::var_os("SEAM_OUT").ok_or(E_FAIL)?);
        let ui = Ui::new_proof()?;
        tint::force_lens(Some((75, true)));
        const M: u32 = 24;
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
        for (name, surface, w, h, radius) in [
            ("card", tint::Surface::Menus, 340, 200, 28.),
            ("menu", tint::Surface::Menus, 240, 280, 16.),
            ("panel", tint::Surface::PANEL, 420, 520, 28.),
            ("pill", tint::Surface::Menus, 260, 40, 20.),
        ] {
            let (sw, sh) = (w + 2 * M, h + 2 * M);
            for (bg, dark) in [
                ("black-on-white", false),
                ("white-on-dark", true),
                ("half-light", false),
                ("half-dark", true),
                ("colours", false),
            ] {
                let (paper, ink): (u32, u32) = match bg {
                    "white-on-dark" => (0xff14181f, 0xfff2f2f2),
                    _ => (0xffffffff, 0xff101010),
                };
                let mut parts = vec![(0, 0, rect(sw, sh, paper, 0.)?)];
                if bg.starts_with("half") {
                    parts.push((sw / 2, 0, rect(sw - sw / 2, sh, 0xff000000, 0.)?));
                }
                if bg == "colours" {
                    let grade: Vec<u8> = (0..sh)
                        .flat_map(|y| (0..sw).map(move |x| (x, y)))
                        .flat_map(|(x, y)| {
                            [
                                (255 - x * 200 / sw) as u8,
                                (80 + y * 150 / sh) as u8,
                                (x * 255 / sw) as u8,
                                255,
                            ]
                        })
                        .collect();
                    let grade = Paint::Image {
                        width: sw,
                        height: sh,
                        bgra: grade.into(),
                    };
                    parts.push((0, 0, Node::leaf(sw, sh, grade)?));
                    parts.push((8, sh / 3, rect(sw - 16, 4, 0xff000000, 0.)?));
                    parts.push((M - 10, 8, rect(5, sh - 16, 0xffffffff, 0.)?));
                    parts.push((sw - M - 30, sh - M - 30, rect(48, 48, 0xffffd000, 24.)?));
                    parts.push((sw / 3, 4, rect(30, 30, 0xff101010, 4.)?));
                } else {
                    for y in (4..sh - 18).step_by(22) {
                        let words =
                            "row 0123456789 the quick brown fox jumps over the lazy dog again";
                        parts.push((4, y, ui.label(words, 13., 400, sw - 8, false, ink)?));
                    }
                    parts.push((8, sh / 2, rect(sw - 16, 3, 0xffd0342c, 0.)?));
                }
                let back = Node::leaf(sw, sh, Paint::Empty)?.with_children(parts)?;
                tint::draw_as(None);
                let wall = ui.host(crate::Kind::Bar, &back, 200, false)?.pixels()?;
                for g in [100, 50, 0] {
                    tint::force_liquid(Some(g));
                    tint::draw_as(Some(surface));
                    let (fill, own) = if dark {
                        (0x40171e2bu32, 0xffffffff)
                    } else {
                        (0x40f6f9fe, 0xff0c1016)
                    };
                    let plate = rect(w, h, fill, radius)?.keyed(2).material(Style {
                        squircle: true,
                        wash: fill & 0xffffff,
                        ..Default::default()
                    });
                    let picture = Paint::Image {
                        width: sw * 2,
                        height: sh * 2,
                        bgra: wall.clone().into(),
                    };
                    let title = ui.label("Under the Stars", 15., 600, w - 40, false, own)?;
                    let scene = Node::leaf(sw, sh, Paint::Empty)?
                        .keyed(1)
                        .transparent()
                        .with_children(vec![
                            (0, 0, Node::leaf(sw, sh, picture)?.keyed(3)),
                            (M, M, plate),
                            (M + 20, M + (h.min(60) - 20) / 2, title),
                        ])?;
                    let host = ui.host(crate::Kind::Bar, &scene, 200, false)?;
                    host.proof_lens(&wall, [sw * 2, sh * 2])?;
                    let px = shot(&host)?;
                    let at = out.join(format!("{name}-{g}-{bg}.png"));
                    crate::diagnostics::png(&at, sw * 2, sh * 2, px)?;
                }
            }
        }
        tint::force_liquid(None);
        tint::force_lens(None);
        tint::draw_as(None);
        Ok(())
    }
    /// A plate mounted again with or without a colour of its own keeps its picture, drawn
    /// with the new mount's colour.
    #[test]
    fn a_picture_takes_the_new_mounts_colour() -> Result<()> {
        let ui = Ui::new_proof()?;
        tint::draw_as(Some(tint::Surface::PANEL));
        tint::force_lens(Some((75, true)));
        tint::force_liquid(Some(100));
        let wall = vec![128u8; 240 * 160 * 4];
        let tree = |wash| -> Result<Node> {
            let plate = Node::leaf(
                200,
                120,
                Paint::Rect {
                    argb: 0x40808080,
                    radius: 20.,
                    border: None,
                },
            )?
            .keyed(2)
            .material(Style {
                wash,
                ..Default::default()
            });
            Node::leaf(240, 160, Paint::Empty)?
                .keyed(1)
                .transparent()
                .with_children(vec![(20, 20, plate)])
        };
        let mut host = ui.host(crate::Kind::Bar, &tree(0)?, 100, false)?;
        host.proof_lens(&wall, [240, 160])?;
        // Red over blue in the middle (BGRA).
        let warm = |px: &[u8]| {
            let i = (80 * 240 + 120) * 4;
            i32::from(px[i + 2]) - i32::from(px[i])
        };
        // (The grey wall is seen only through the picture: nothing lies behind the window.)
        let held = |px: &[u8]| px[(80 * 240 + 120) * 4 + 1] > 60;
        let plain = warm(&shot(&host)?);
        host.set_tree(tree(0xe08020)?)?;
        let px = shot(&host)?;
        assert!(held(&px), "the picture stayed");
        let washed = warm(&px);
        assert!(washed > plain + 8, "coloured: {plain} {washed}");
        host.set_tree(tree(0)?)?;
        let again = warm(&shot(&host)?);
        assert!((again - plain).abs() < 4, "no colour left: {plain} {again}");
        tint::force_liquid(None);
        tint::force_lens(None);
        tint::draw_as(None);
        Ok(())
    }
    /// The lit rim only ever adds light: on white it leaves no grey band, on black it shows.
    #[test]
    fn the_rim_is_lit_never_greyed() -> Result<()> {
        let ui = Ui::new_proof()?;
        tint::draw_as(Some(tint::Surface::Menus));
        tint::force_liquid(Some(100));
        SHINE.set(Some((std::time::Instant::now(), true)));
        for back in [0xffffffffu32, 0xff000000] {
            let (host, t, _) = over(&ui, 0, 20., |_, _| back)?;
            let light = t.light.clone().expect("the lit rim");
            let lit = shot(&host)?;
            light.SetIsVisible(false)?;
            let plain = shot(&host)?;
            let gain: Vec<i32> = lit
                .iter()
                .zip(&plain)
                .map(|(a, b)| i32::from(*a) - i32::from(*b))
                .collect();
            assert!(
                gain.iter().all(|g| *g >= -2),
                "{back:x}: {:?}",
                gain.iter().min()
            );
            if back == 0xff000000 {
                assert!(gain.iter().any(|g| *g > 24), "{:?}", gain.iter().max());
                let middle = ((80 * 240 + 120) * 4) as usize;
                assert!(gain[middle] <= 2, "the centre stays as it is");
            }
        }
        SHINE.set(None);
        tint::force_liquid(None);
        tint::draw_as(None);
        Ok(())
    }
    /// The rim is the middle's own material: over stripes a row in the rim has the middle's
    /// brightness and contrast at every value, at 100 it is bent, and nothing live shows through.
    #[test]
    fn the_rim_bends_the_bodys_picture_under_an_even_dim() -> Result<()> {
        let ui = Ui::new_proof()?;
        tint::draw_as(Some(tint::Surface::PANEL));
        tint::force_lens(Some((75, true)));
        SHINE.set(Some((std::time::Instant::now(), false)));
        // 6 DIP stripes down the picture; a dark dim.
        let stripes = |x: u32, _: u32| {
            if (x / 6).is_multiple_of(2) {
                0xffffffff
            } else {
                0xff000000
            }
        };
        let row = |px: &[u8], y: usize| -> Vec<i32> {
            (60..180)
                .map(|x| i32::from(px[(y * 240 + x) * 4]))
                .collect()
        };
        let contrast = |v: &[i32]| v.iter().max().unwrap_or(&0) - v.iter().min().unwrap_or(&0);
        let mean = |v: &[i32]| v.iter().sum::<i32>() / v.len() as i32;
        let mut last = 0;
        for g in [0, 50, 100] {
            tint::force_liquid(Some(g));
            let (host, t, wall) = over(&ui, 0xff0c1016, 20., stripes)?;
            t.line.as_ref().expect("line").SetIsVisible(false)?;
            host.proof_lens(&wall, [240, 160])?;
            assert!(t.pictured());
            let px = shot(&host)?;
            // 6 DIP into the top rim, where the picture is solid, and the middle.
            let (rim, mid) = (row(&px, 30), row(&px, 80));
            assert!(
                (contrast(&rim) - contrast(&mid)).abs() < 14 && (mean(&rim) - mean(&mid)).abs() < 6,
                "{g}: rim {} {}, middle {} {}",
                contrast(&rim),
                mean(&rim),
                contrast(&mid),
                mean(&mid)
            );
            assert!(contrast(&rim) >= last, "clearer with the value");
            last = contrast(&rim);
            if g == 100 {
                assert!(contrast(&rim) > 30, "the stripes show: {}", contrast(&rim));
                // Beside the left edge the stripes lie elsewhere than in the middle.
                let side = |y: usize| -> Vec<bool> {
                    let v: Vec<i32> = (26..36).map(|x| i32::from(px[(y * 240 + x) * 4])).collect();
                    let half = mean(&v);
                    v.iter().map(|p| *p > half).collect()
                };
                let plain: Vec<bool> = (26..36).map(|x| wall[(80 * 240 + x) * 4] > 127).collect();
                assert_ne!(side(80), plain, "bent");
                // All of it is the picture: what is live under the plate shows nowhere.
                let mut negative = wall.clone();
                (negative.as_chunks_mut::<4>().0.iter_mut())
                    .for_each(|p| p[..3].iter_mut().for_each(|v| *v = !*v));
                host.proof_lens(&negative, [240, 160])?;
                let was = row(&px, 80);
                host.proof_lens(&wall, [240, 160])?;
                assert_eq!(row(&shot(&host)?, 80), was);
            }
        }
        SHINE.set(None);
        tint::force_liquid(None);
        tint::force_lens(None);
        tint::draw_as(None);
        Ok(())
    }
    fn contrast(a: u32, b: u32) -> f64 {
        let l = [a, b].map(|c| {
            let part = |n: u32| {
                let v = f64::from((c >> n) & 255) / 255.;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0) + 0.05
        });
        l[0].max(l[1]) / l[0].min(l[1])
    }
    /// A call uses the microphone, a game runs: no picture, so no tone that fits. The ink
    /// (without its shadow) reads at 4.5:1 over white, black and grey all the same, and with a
    /// picture over whatever its tone is chosen for. Real pixels, both tones.
    #[test]
    fn ink_reads_with_and_without_a_picture() -> Result<()> {
        use crate::{Behind, Tone, tone};
        let ui = Ui::new_proof()?;
        tint::draw_as(Some(tint::Surface::PANEL));
        tint::force_lens(Some((75, true)));
        for g in [0, 50, 100] {
            tint::force_liquid(Some(g));
            for (t, plate, faint) in [
                (Tone::Dark, 0xff0c1016, 0xd0d0da),
                (Tone::Light, 0xffffffff, 0x535864),
            ] {
                for back in [0xffffffffu32, 0xff808080, 0xff000000] {
                    // (a bright strip beside the plate: the capture waits for one)
                    let at = |x, _| if x < 8 { 0xffffffff } else { back };
                    let (host, _, wall) = over(&ui, plate, 20., at)?;
                    // The place its ink reads worst: the middle, and 10 DIP in from the lit rim.
                    let worst = |host: &crate::Host| -> Result<u32> {
                        let px = shot(host)?;
                        let at = [(120, 80), (120, 34), (120, 125), (34, 80), (205, 80)];
                        let seen = at.map(|(x, y)| {
                            let i = (y * 240 + x) * 4;
                            u32::from_le_bytes([px[i], px[i + 1], px[i + 2], 0])
                        });
                        let side = |c: &u32| (contrast(t.ink() & 0xffffff, *c) * 1000.) as u32;
                        Ok(seen.into_iter().min_by_key(side).unwrap_or(0))
                    };
                    let bare = worst(&host)?;
                    for ink in [t.ink() & 0xffffff, faint] {
                        let seen = contrast(ink, bare);
                        assert!(
                            seen >= 4.45,
                            "{t:?} {g} no picture, {ink:x} on {bare:x} over {back:x}: {seen:.2}"
                        );
                    }
                    let light = (back & 255) as f32 / 255.;
                    if tone(Behind::Picture(light), t) != t {
                        continue;
                    }
                    host.proof_lens(&wall, [240, 160])?;
                    let clear = worst(&host)?;
                    let seen = contrast(t.ink() & 0xffffff, clear);
                    assert!(seen >= 4.45, "{t:?} {g} picture, on {clear:x}: {seen:.2}");
                }
            }
        }
        tint::force_liquid(None);
        tint::force_lens(None);
        tint::draw_as(None);
        Ok(())
    }
    #[test]
    fn a_plate_is_as_solid_as_its_ink_needs() {
        for (rgb, least) in [(0x0c1016, 0.65), (0xffffff, 0.75), (0x2c2f36, 0.7)] {
            let blind = readable(rgb, None);
            assert!((least..0.95).contains(&blind), "{rgb:x}: {blind}");
        }
        // A picture its tone was chosen for changes nothing, one of the other side does.
        for (rgb, fits, wrong) in [(0x0c1016, 0.5, 1.), (0xffffff, 0.45, 0.)] {
            assert!(readable(rgb, Some([fits; 2])) <= look(100).fill, "{rgb:x}");
            assert!(readable(rgb, Some([wrong; 2])) > 0.45, "{rgb:x}");
        }
        // No ink reads on this one: whole while nobody may look, as it was otherwise.
        assert_eq!(readable(0x808080, None), 1.);
    }
    /// A widget on the bare desktop shows only the wallpaper: no words behind it to dim.
    #[test]
    fn a_wallpaper_picture_is_not_dimmed_as_a_window_is() -> Result<()> {
        let ui = Ui::new_proof()?;
        tint::draw_as(Some(tint::Surface::PANEL));
        tint::force_lens(Some((75, true)));
        tint::force_liquid(Some(100));
        let (host, t, _) = over(&ui, 0xff0c1016, 20., |_, _| 0xff000000)?;
        let cut = sample::Cut::wall([0, 0, 240, 160], host.hwnd(), 1, None);
        sample::upload(&ui, &t, vec![0; 120 * 80 * 4], [120, 80], 1., cut)?;
        assert!(t.pictured() && !t.over_windows());
        assert!(t.filled.get() < Some(DIM), "{:?}", t.filled.get());
        tint::force_liquid(None);
        tint::force_lens(None);
        tint::draw_as(None);
        Ok(())
    }
    /// The plate gets solid when its picture goes and clear when one comes, with the picture's
    /// own crossfade; plates inside it follow, and one on the black bar never changes.
    #[test]
    fn a_plate_crossfades_between_clear_and_solid() -> Result<()> {
        let ui = Ui::new_proof()?;
        tint::draw_as(Some(tint::Surface::PANEL));
        tint::force_lens(Some((75, true)));
        tint::force_liquid(Some(100));
        crate::input::hold_feel(crate::Motion {
            preset: crate::Preset::Default,
            fade: false,
            live: true,
            instant: false,
            speed: 1.,
        });
        let (mut host, t, wall) = over(&ui, 0xff0c1016, 20., |_, _| 0xff000000)?;
        let (clear, solid) = (Some(DIM), Some(readable(0x0c1016, None)));
        let fill = t.fill.clone().expect("tint");
        let moving = || fill.TryGetAnimationController(h!("Opacity")).is_ok();
        assert_eq!((t.filled.get(), moving()), (solid, false), "nothing known");
        // Far off every screen, but shown to Windows.
        host.place([-32000, -32000], 0., 0)?;
        host.proof_lens(&wall, [240, 160])?;
        assert_eq!((t.filled.get(), moving()), (clear, false), "still hidden");
        // SAFETY: only this test's own window, without focus.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::*;
            let how = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(host.hwnd(), None, 0, 0, 0, 0, how)?;
        }
        t.fade_sample(crate::input::feel());
        assert_eq!((t.filled.get(), moving()), (solid, true), "glides");
        t.covered.set(true);
        t.tint_fill(false)?;
        let bare = Some(look(100).fill);
        assert_eq!((t.filled.get(), moving()), (bare, false), "on black");
        crate::input::forget_feel();
        tint::force_liquid(None);
        tint::force_lens(None);
        tint::draw_as(None);
        Ok(())
    }
    /// A yellow cover's card carries white ink on a colour that dark ink reads better on: over
    /// a dark picture its strength stays the chosen one, more yellow would drown the words.
    #[test]
    fn a_song_card_keeps_its_clear_colour_over_its_picture() -> Result<()> {
        let ui = Ui::new_proof()?;
        tint::draw_as(Some(tint::Surface::PANEL));
        tint::force_lens(Some((75, true)));
        tint::force_liquid(Some(100));
        let (host, t, wall) = over(&ui, 0xff9d8d07, 20., |_, _| 0xff202020)?;
        t.fill_kind.set(Fill::Song);
        host.proof_lens(&wall, [240, 160])?;
        assert_eq!(t.filled.get(), Some(fill_opacity(100, Fill::Song)));
        tint::force_liquid(None);
        tint::force_lens(None);
        tint::draw_as(None);
        Ok(())
    }
    /// A card as the surfaces build one (shadow under a material plate), at 200 %, its
    /// page changed to another height first when `from` says so: (scene width, scene height, pixels). The plate lies `M` DIP in.
    fn card(
        ui: &Ui,
        squircle: bool,
        fill: u32,
        back: u32,
        from: Option<u32>,
    ) -> Result<(u32, u32, Vec<u8>)> {
        const M: u32 = 30;
        let (w, h, radius) = (260u32, 200u32, 22.);
        let (sw, sh) = (w + 2 * M, h + 2 * M);
        let tree = |h: u32| -> Result<Node> {
            let flat = Node::leaf(
                sw,
                sh,
                Paint::Rect {
                    argb: back,
                    radius: 0.,
                    border: None,
                },
            )?
            .keyed(3);
            let shadow = Node::shadow(w, h, radius)?.continuous(squircle).keyed(4);
            let plate = Node::leaf(
                w,
                h,
                Paint::Rect {
                    argb: fill,
                    radius,
                    border: None,
                },
            )?
            .keyed(2)
            .material(Style {
                squircle,
                ..Default::default()
            });
            let reach = crate::SHADOW_REACH;
            let scene = Node::leaf(sw, sh, Paint::Empty)?
                .keyed(1)
                .transparent()
                .with_children(vec![
                    (0, 0, flat),
                    (M - reach, M - reach + crate::SHADOW_DROP, shadow),
                    (M, M, plate),
                ])?;
            Ok(scene)
        };
        let mut host = ui.host(crate::Kind::Bar, &tree(from.unwrap_or(h))?, 200, false)?;
        if from.is_some() {
            host.animate_tree(tree(h)?, crate::input::feel())?;
        }
        if tint::lens_sample() {
            let pixel = back.to_le_bytes();
            let wall = pixel.repeat((sw * sh * 4) as usize);
            host.proof_lens(&wall, [sw * 2, sh * 2])?;
        }
        let px = shot(&host)?;
        if let Some(dir) = std::env::var_os("GLASS_BEND_PNG") {
            let name = format!("card-{squircle}-{back:x}.png");
            crate::diagnostics::png(
                &std::path::Path::new(&dir).join(name),
                sw * 2,
                sh * 2,
                px.clone(),
            )?;
        }
        Ok((sw * 2, sh * 2, px))
    }
    /// Fill and shadow share one corner, also after a page change: no bare backdrop between.
    #[test]
    fn a_shadow_meets_its_plate_round_the_corners() -> Result<()> {
        let ui = Ui::new_proof()?;
        tint::draw_as(Some(tint::Surface::Menus));
        tint::force_liquid(Some(0));
        SHINE.set(Some((std::time::Instant::now(), false)));
        for squircle in [false, true] {
            let (w, _, px) = card(&ui, squircle, 0xff101418, 0xffffffff, Some(170))?;
            let at = |x: u32, y: u32| i32::from(px[((y * w + x) * 4 + 1) as usize]);
            // Each row of the corner: just outside the plate is shadow, not bare backdrop.
            for y in 66..100 {
                let edge = (40..w / 2).find(|&x| at(x, y) < 140).expect("the plate");
                assert!(
                    at(edge - 2, y) < 238,
                    "{squircle} row {y}: {}",
                    at(edge - 2, y)
                );
            }
        }
        SHINE.set(None);
        tint::force_liquid(None);
        tint::draw_as(None);
        Ok(())
    }
    /// One even rim: along the top and down the left side the lit rim has no step where the
    /// corner ends.
    #[test]
    fn the_rim_has_no_step_where_its_corner_ends() -> Result<()> {
        let ui = Ui::new_proof()?;
        tint::draw_as(Some(tint::Surface::Menus));
        tint::force_liquid(Some(100));
        tint::force_lens(Some((75, true)));
        SHINE.set(Some((std::time::Instant::now(), true)));
        for squircle in [false, true] {
            let (w, _, px) = card(&ui, squircle, 0x00ffffff, 0xff969696, None)?;
            let at = |x: u32, y: u32| i32::from(px[((y * w + x) * 4 + 1) as usize]);
            let mut worst = (0, 0, 0, "top");
            // Around where the corner ends (the nine-grid seam), on rows / columns inside the rim.
            for d in 3..40 {
                for run in 52..140 {
                    let (x, y) = (60 + run, 60 + d);
                    let top = (at(x + 1, y) - at(x, y)).abs();
                    let left = (at(y, x + 1) - at(y, x)).abs();
                    if top > worst.0 {
                        worst = (top, run, d, "top");
                    }
                    if left > worst.0 {
                        worst = (left, run, d, "left");
                    }
                }
            }
            assert!(worst.0 <= 2, "{squircle}: {worst:?}");
            // Nor a frame: over one flat colour, past the lit edge beside a corner (inside the
            // picture's band) is as bright as the middle.
            let (beside, middle) = (at(90, 105), at(320, 260));
            assert!(
                (beside - middle).abs() <= 8,
                "{squircle}: {beside} {middle}"
            );
        }
        SHINE.set(None);
        tint::force_lens(None);
        tint::force_liquid(None);
        tint::draw_as(None);
        Ok(())
    }
    /// What the owner asked to see at 100, measured on whole plates at 200 %: stripes and
    /// lines of text behind the plate cross its rim visibly moved, still sharp.
    #[test]
    fn stripes_and_text_bend_at_the_rim_of_every_size() -> Result<()> {
        const M: u32 = 40;
        let ui = Ui::new_proof()?;
        let mut seen = Vec::new();
        tint::force_liquid(Some(100));
        tint::force_lens(Some((75, true)));
        let rect = |w, h, argb, radius| {
            let paint = Paint::Rect {
                argb,
                radius,
                border: None,
            };
            Node::leaf(w, h, paint)
        };
        for (name, surface, w, h, radius) in [
            ("label", tint::Surface::Menus, 150, 36, 12.),
            ("card", tint::Surface::Menus, 340, 172, 24.),
            ("pill", tint::Surface::Menus, 220, 52, 26.),
            ("menu", tint::Surface::Menus, 260, 300, 14.),
            ("panel", tint::Surface::PANEL, 336, 560, 28.),
        ] {
            tint::draw_as(Some(surface));
            let (sw, sh) = (w + 2 * M, h + 2 * M);
            // Orange stripes 6 DIP wide, 40 DIP apart, over lines of text on white.
            let mut parts = vec![(0, 0, rect(sw, sh, 0xffffffff, 0.)?)];
            for y in (6..sh - 16).step_by(24) {
                let words = "0123456789 row the quick brown fox 0123456789 row the quick";
                let line = ui.label(words, 12., 400, sw - 8, false, 0xff606060)?;
                parts.push((4, y, line));
            }
            for x in (17..sw - 6).step_by(40) {
                parts.push((x, 0, rect(6, sh, 0xffff4500, 0.)?));
            }
            let back = Node::leaf(sw, sh, Paint::Empty)?.with_children(parts)?;
            let wall = ui.host(crate::Kind::Bar, &back, 200, false)?.pixels()?;
            let picture = Paint::Image {
                width: sw * 2,
                height: sh * 2,
                bgra: wall.clone().into(),
            };
            let plate = rect(w, h, 0xffffffff, radius)?.keyed(2).material(Style {
                squircle: true,
                ..Default::default()
            });
            let scene = Node::leaf(sw, sh, Paint::Empty)?
                .keyed(1)
                .transparent()
                .with_children({
                    let mut parts =
                        vec![(0, 0, Node::leaf(sw, sh, picture)?.keyed(3)), (M, M, plate)];
                    // The pictures to look at have words on the plate, where a surface puts its.
                    if std::env::var_os("GLASS_BEND_PNG").is_some() {
                        let ink = ui.label("Timer  9:48", 14., 600, w - 24, false, 0xff101418)?;
                        parts.push((M + 14, M + (h.min(60) - 18) / 2, ink));
                    }
                    parts
                })?;
            let host = ui.host(crate::Kind::Bar, &scene, 200, false)?;
            host.proof_lens(&wall, [sw * 2, sh * 2])?;
            let px = shot(&host)?;
            if let Some(dir) = std::env::var_os("GLASS_BEND_PNG") {
                let at = std::path::Path::new(&dir).join(format!("{name}.png"));
                crate::diagnostics::png(&at, sw * 2, sh * 2, px.clone())?;
            }
            // How orange a pixel is, whatever the dim: red over blue.
            let orange = |px: &[u8], x: u32, y: u32| {
                let i = ((y * sw * 2 + x) * 4) as usize;
                i32::from(px[i + 2]) - i32::from(px[i])
            };
            // The stripe nearest `near` in a row: its middle, and its steepest side.
            let stripe = |px: &[u8], y: u32, near: u32| -> (f32, i32) {
                let span = near - 34..near + 34;
                let (mut sum, mut at) = (0, 0);
                for x in span.clone() {
                    let v = (orange(px, x, y) - 60).max(0);
                    (sum, at) = (sum + v, at + v * x as i32);
                }
                let step = (span.map(|x| (orange(px, x + 1, y) - orange(px, x, y)).abs())).max();
                (at as f32 / sum.max(1) as f32, step.unwrap_or(0))
            };
            // The second stripe inside the plate from each side, 3 DIP into the bottom rim.
            let y = (M + h - 3) * 2;
            let xs: Vec<u32> = (17..sw - 6).step_by(40).map(|x| 2 * x + 6).collect();
            // (The label and the card are for the pictures.)
            if name == "label" || name == "card" {
                continue;
            }
            for x in [xs[2], xs[xs.len() - 3]] {
                let (was, now) = (stripe(&wall, y, x), stripe(&px, y, x));
                let moved = (now.0 - was.0) / 2.;
                seen.push((name, moved, now.1));
            }
        }
        // (surface, DIP moved, steepest step across the stripe's side)
        eprintln!("{seen:?}");
        // A small plate's narrow rim turns a line less (its words are near); the pill's
        // right-hand stripe is near the middle of its edge, where a lens hardly turns one. The
        // picture is blurred (3 DIP at 100) under a dim, so a stripe's side climbs some 10 levels
        // a pixel where the plain one jumped: never under 7, the line stays a line.
        assert!(
            (seen.iter()).all(|s| {
                let least = if s.0 == "pill" { 1.2 } else { 4. };
                s.1.abs() >= least && s.2 > 7
            }),
            "{seen:?}"
        );
        tint::force_liquid(None);
        tint::force_lens(None);
        tint::draw_as(None);
        Ok(())
    }
    /// The live rim on a plate over 96 DIP, on the proof host: a checkerboard behind it, one
    /// capture with the bands and one without. The bands bend the rim and nothing else, at
    /// every scale, and stay attached when the plate's size moves without a remount.
    #[test]
    fn live_edges_bend_the_rim_and_follow_the_plate() -> Result<()> {
        use crate::{Input, Kind, diagnostics};
        use std::time::{Duration, Instant};
        const W: u32 = 360;
        const H: u32 = 248;
        let ui = Ui::new_proof()?;
        for percent in [100u32, 150, 200] {
            let s = percent as f32 / 100.;
            tint::draw_as(Some(tint::Surface::Menus));
            tint::force_liquid(Some(50));
            SHINE.set(Some((Instant::now(), false)));
            SUPPLY.set(Some((Instant::now(), true)));
            PLATES.with_borrow_mut(Vec::clear);
            let (pw, ph) = ((W as f32 * s) as u32, (H as f32 * s) as u32);
            let cell = (7. * s) as u32;
            let wall: Vec<u8> = (0..pw * ph)
                .flat_map(|i| {
                    if (i % pw / cell + i / pw / cell).is_multiple_of(2) {
                        [255, 255, 255, 255]
                    } else {
                        [200, 40, 20, 255]
                    }
                })
                .collect();
            // A LayerVisual cuts an in-tree backdrop off from what is behind it (a real
            // window's host backdrop it does not), so each band gets the same picture, in
            // place, as its stand-in.
            let picture = Node::leaf(
                pw,
                ph,
                Paint::Image {
                    width: pw,
                    height: ph,
                    bgra: wall.clone().into(),
                },
            )?;
            let back = Node::leaf(
                W,
                H,
                Paint::Image {
                    width: pw,
                    height: ph,
                    bgra: wall.into(),
                },
            )?
            .keyed(3);
            let plate = Node::leaf(
                312,
                200,
                Paint::Rect {
                    argb: 0x00ffffff,
                    radius: 28.,
                    border: None,
                },
            )?
            .keyed(2)
            .material(Style::default());
            let scene = Node::leaf(W, H, Paint::Empty)?
                .keyed(1)
                .transparent()
                .with_children(vec![(0, 0, back), (24, 24, plate)])?;
            let host = ui.host(Kind::Bar, &scene, percent, false)?;
            let t = PLATES
                .with_borrow(|p| p.iter().rev().find_map(Weak::upgrade))
                .ok_or(E_FAIL)?;
            let stack = t.stack.clone().expect("live bands on a big plate");
            let brush =
                ui.c.CreateSurfaceBrushWithSurface(&ui.raster(&picture, 1.)?)?;
            let stand_ins = t
                .lens
                .iter()
                .map(|plane| {
                    let sprite = ui.c.CreateSpriteVisual()?;
                    sprite.SetBrush(&brush)?;
                    sprite.SetSize(Vector2::new(pw as f32, ph as f32))?;
                    plane.visual.Children()?.InsertAtTop(&sprite)?;
                    Ok(sprite)
                })
                .collect::<Result<Vec<_>>>()?;
            let shot = |bands: bool| -> Result<Vec<u8>> {
                stack.SetIsVisible(bands)?;
                if let Some(line) = &t.line {
                    line.SetIsVisible(false)?;
                }
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(250) {
                    Input::pump(&mut [])?;
                    Input::wait(&host, Duration::from_millis(12))?;
                }
                let mut observer = diagnostics::Observer::proof(&host)?;
                let mut out = Vec::new();
                while out.is_empty() {
                    assert!(start.elapsed() < Duration::from_secs(5), "no frame");
                    Input::pump(&mut [])?;
                    Input::wait(&host, Duration::from_millis(12))?;
                    observer.inspect_fixture(None, |w, h, px| {
                        assert_eq!((w, h), (pw, ph));
                        out = px.to_vec();
                    })?;
                }
                if let Some(dir) = std::env::var_os("GLASS_BEND_PNG") {
                    let name = format!("bend-{percent}-{}.png", u8::from(bands));
                    diagnostics::png(&std::path::Path::new(&dir).join(name), pw, ph, out.clone())?;
                }
                Ok(out)
            };
            // How many pixels the bands change in a DIP rectangle of the scene.
            let changed = |a: &[u8], b: &[u8], [x, y, w, h]: [u32; 4]| {
                let px = |v: u32| (v as f32 * s) as u32;
                (px(y)..px(y + h))
                    .flat_map(|y| (px(x)..px(x + w)).map(move |x| ((y * pw + x) * 4) as usize))
                    .filter(|&i| (0..3).any(|c| a[i + c].abs_diff(b[i + c]) > 12))
                    .count()
            };
            let rims = |w: u32, h: u32| {
                [
                    [24 + 60, 24 + 1, w - 120, 7],
                    [24 + 60, 24 + h - 8, w - 120, 7],
                    [24 + 1, 24 + 60, 7, h - 120],
                    [24 + w - 8, 24 + 60, 7, h - 120],
                ]
            };
            for (w, h) in [(312, 200), (280, 164)] {
                let size = Vector2::new(w as f32 * s, h as f32 * s);
                // As the height spring does: only the plate layer's size moves.
                host.layer(2)?.SetSize(size)?;
                for (plane, sprite) in t.lens.iter().zip(&stand_ins) {
                    let at = plane.edge.rect(size, plane.width).0;
                    let edge = 24. * s;
                    sprite.SetOffset(Vector3::new(-edge - at.X, -edge - at.Y, 0.))?;
                }
                let (on, off) = (shot(true)?, shot(false)?);
                for (side, rim) in ["top", "bottom", "left", "right"].iter().zip(rims(w, h)) {
                    let n = changed(&on, &off, rim);
                    assert!(n > 20, "{percent}% {w}x{h} {side}: {n} pixels bent");
                }
                let middle = [24 + 60, 24 + 60, w - 120, h - 120];
                assert_eq!(changed(&on, &off, middle), 0, "{percent}% {w}x{h} centre");
            }
        }
        SHINE.set(None);
        SUPPLY.set(None);
        tint::force_liquid(None);
        tint::draw_as(None);
        Ok(())
    }
    /// A straight line crossing the top edge of each small plate and a menu, measured in real
    /// pixels on the live rim and on the still rim: the live one travels about as far, without a
    /// break. The made-up backdrop is sharp; Windows' own is blurred, so on a real screen a thin
    /// line fades out in the live rim and only the still shows it bent.
    #[test]
    fn the_live_rim_curves_like_the_still() -> Result<()> {
        const M: u32 = 24;
        let ui = Ui::new_proof()?;
        tint::force_liquid(Some(100));
        tint::force_lens(Some((75, true)));
        let mut report = Vec::new();
        for (name, surface, w, h, radius, copies) in [
            ("pill", tint::Surface::Menus, 240, 32, 16., 4),
            ("bar", tint::Surface::Bar, 360, 28, 8., 4),
            ("dock", tint::Surface::Dock, 360, 66, 22., 4),
            ("menu", tint::Surface::Menus, 240, 320, 14., 8),
            ("banner", tint::Surface::Menus, 360, 90, 20., 4),
        ] {
            tint::draw_as(Some(surface));
            SHINE.set(Some((std::time::Instant::now(), false)));
            SUPPLY.set(Some((std::time::Instant::now(), true)));
            PLATES.with_borrow_mut(Vec::clear);
            let (sw, sh) = ((w + 2 * M) * 2, (h + 2 * M) * 2);
            // Orange lines 6 DIP wide, 40 DIP apart, the first an eighth along the plate.
            let first = (M + w / 8) * 2;
            let wall: Vec<u8> = (0..sw * sh)
                .flat_map(|i| {
                    let x = i % sw;
                    if (x + 6 + 80 - first % 80) % 80 < 12 {
                        [0, 90, 255, 255]
                    } else {
                        [255, 255, 255, 255]
                    }
                })
                .collect();
            let image = |bgra: Vec<u8>| Paint::Image {
                width: sw,
                height: sh,
                bgra: bgra.into(),
            };
            let picture = Node::leaf(sw, sh, image(wall.clone()))?;
            let back = Node::leaf(sw / 2, sh / 2, image(wall.clone()))?.keyed(3);
            let plate = Node::leaf(
                w,
                h,
                Paint::Rect {
                    argb: 0x00ffffff,
                    radius,
                    border: None,
                },
            )?
            .keyed(2)
            .material(Style {
                squircle: true,
                ..Default::default()
            });
            let scene = Node::leaf(sw / 2, sh / 2, Paint::Empty)?
                .keyed(1)
                .transparent()
                .with_children(vec![(0, 0, back), (M, M, plate)])?;
            let host = ui.host(crate::Kind::Bar, &scene, 200, false)?;
            let t = PLATES
                .with_borrow(|p| p.iter().rev().find_map(Weak::upgrade))
                .ok_or(E_FAIL)?;
            t.line.as_ref().expect("line").SetIsVisible(false)?;
            let brush =
                ui.c.CreateSurfaceBrushWithSurface(&ui.raster(&picture, 1.)?)?;
            let size = Vector2::new(w as f32 * 2., h as f32 * 2.);
            for plane in &t.lens {
                let sprite = ui.c.CreateSpriteVisual()?;
                sprite.SetBrush(&brush)?;
                sprite.SetSize(Vector2::new(sw as f32, sh as f32))?;
                let at = plane.edge.rect(size, plane.width).0;
                let edge = 2. * M as f32;
                sprite.SetOffset(Vector3::new(-edge - at.X, -edge - at.Y, 0.))?;
                plane.visual.Children()?.InsertAtTop(&sprite)?;
            }
            let save = |kind: &str, px: &[u8]| -> Result<()> {
                if let Some(dir) = std::env::var_os("GLASS_BEND_PNG") {
                    let at = std::path::Path::new(&dir).join(format!("{name}-{kind}.png"));
                    crate::diagnostics::png(&at, sw, sh, px.to_vec())?;
                }
                Ok(())
            };
            let live = shot(&host)?;
            save("live", &live)?;
            host.proof_lens(&wall, [sw, sh])?;
            let still = shot(&host)?;
            save("still", &still)?;
            // How far (DIP) the first line is seen from where it is, `d` DIP under the top edge.
            let travel = |px: &[u8], d: f32| -> f32 {
                let y = ((M as f32 + d) * 2.) as u32;
                let row: Vec<(u32, f32)> = (first - 36..first + 24)
                    .map(|x| {
                        let i = ((y * sw + x) * 4) as usize;
                        (x, (f32::from(px[i + 2]) - f32::from(px[i])).max(0.))
                    })
                    .collect();
                let half = row.iter().fold(0f32, |m, v| m.max(v.1)) * 0.5;
                let (sum, at) = row.iter().fold((0., 0.), |(sum, at), &(x, v)| {
                    let v = (v - half).max(0.);
                    (sum + v, at + v * (x as f32 + 0.5))
                });
                (first as f32 - at / sum.max(1.)) * 0.5
            };
            let reach = 0.875 * 28f32.min(h as f32 / 2.);
            let lip: Vec<f32> = (0..)
                .map(|i| 1.5 + i as f32 * 0.5)
                .take_while(|d| *d <= reach)
                .collect();
            let seen: Vec<f32> = lip.iter().map(|&d| travel(&live, d)).collect();
            let (outer, was) = (seen[0], travel(&still, lip[0]));
            // How far apart the two rims bend, over the whole lip.
            let apart = (lip.iter().zip(&seen))
                .map(|(&d, v)| (v - travel(&still, d)).abs())
                .sum::<f32>()
                / lip.len() as f32;
            let mut depths: Vec<f32> = t.lens.iter().map(|p| p.depth * 0.5).collect();
            depths.sort_by(f32::total_cmp);
            depths.dedup();
            let step = depths
                .windows(2)
                .map(|d| d[1] - d[0])
                .fold(depths[0], f32::max);
            let jump = seen
                .windows(2)
                .map(|v| (v[1] - v[0]).abs())
                .fold(0., f32::max);
            eprintln!(
                "{name}: {} copies, {} steps, step {step:.2}, jump {jump:.2}, outer live {outer:.2} still {was:.2}, apart {apart:.2}, {seen:.1?}",
                t.lens.len(),
                depths.len()
            );
            report.push((
                name,
                t.lens.len() == copies,
                jump < 2. && seen.windows(2).all(|v| v[1] < v[0] + 0.3),
                (outer - was).abs() <= 0.25 * was.abs() && apart < 1.,
            ));
        }
        SHINE.set(None);
        SUPPLY.set(None);
        tint::force_liquid(None);
        tint::force_lens(None);
        tint::draw_as(None);
        assert!(report.iter().all(|r| r.1 && r.2 && r.3), "{report:?}");
        Ok(())
    }
    #[test]
    fn lens_is_centered_through_reversal_and_dpi_changes() {
        for width in [320., 160., 26., 160., 320.] {
            for scale in [1., 1.5, 2.] {
                let size = Vector2::new(width * scale, 60. * scale);
                let mut prev = 0.;
                for i in 1..=BANDS {
                    let m = refraction(size, Vector2::new(3., 3.) * (i as f32 * scale));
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
            let p = Profile::new(
                Vector2::new(480., 120.),
                28.,
                2.,
                Style {
                    squircle,
                    ..Default::default()
                },
            );
            let [_, body, _, _, bands @ ..] = p.pixels();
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
    #[test]
    fn still_sample_budget() {
        // The colour picker's loupe: a round plate 168 DIP across the middle, at 200 %.
        let loupe = Profile::new(Vector2::new(672., 672.), 336., 2., Style::default());
        assert_eq!(loupe.radius, 256);
        let round = Profile::new(Vector2::new(336., 336.), 168., 2., Style::default());
        assert_eq!(round.radius, 168);
        assert!(!plate_fits(Vector2::new(4096., 2160.), 2.));
        assert!(!plate_fits(Vector2::new(400., 38.), 2.), "a 19 DIP mark");
        for (w, h) in [
            (40., 40.),
            (1460., 128.),
            (720., 1420.),
            (820., 640.),
            (1840., 1300.),
        ] {
            assert!(plate_fits(Vector2::new(w, h), 2.));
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
        tint::force_liquid(Some(100));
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
            t.apply(0.)?;
            sample::upload(&ui, &t, pixels, [168, 102], 0.5, sample::Cut::proof([0; 4]))?;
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
        tint::draw_as(Some(tint::Surface::Menus));
        tint::force_liquid(Some(50));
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
            proof: true,
            ..Default::default()
        };
        let root = c.CreateContainerVisual()?;
        for width in [800., 1160.] {
            root.SetSize(Vector2::new(width, 1320.))?;
            let light = mats.mount(
                &ui,
                c,
                HWND::default(),
                &root,
                44.,
                2.,
                Style::default(),
                None,
                false,
            )?;
            assert_eq!(light.refract, Lens::Edges);
            let t = light.tune.as_ref().expect("tuning");
            assert!(t.line.as_ref().expect("reflection").Parent()? == root);
            assert_eq!(t.lens.len(), 8);
            assert_eq!(mats.maps.borrow().len(), 1);
            // Anchored to the plate, not sized once: the strips follow it.
            assert_eq!(t.lens[2].visual.RelativeSizeAdjustment()?.X, 1.);
            assert_eq!(t.lens[3].visual.RelativeOffsetAdjustment()?.Y, 1.);
            // The lens bends the blurred body, which is at every value.
            t.apply(0.)?;
            assert!(t.stack.as_ref().expect("stack").IsVisible()?);
            t.apply(1.)?;
            assert!(t.stack.as_ref().expect("stack").IsVisible()?);
        }
        Ok(())
    }
    #[test]
    fn live_for_small_still_for_big() {
        // Small plates bend the live backdrop on every surface, on battery too; big ones keep
        // two bands at their edges, also under a picture, so a fade never leaves them empty.
        for mains in [true, false] {
            assert_eq!(policy(false, mains, false), Lens::Pill);
            assert_eq!(policy(true, mains, false), Lens::Edges);
        }
        // In a game, as before.
        assert_eq!(policy(true, true, true), Lens::Off);
        assert_eq!(policy(false, true, true), Lens::Pill);
        assert_eq!(policy(false, false, true), Lens::Off);
    }
    #[test]
    fn which_picture_a_rim_bends() {
        use tint::Surface::*;
        for g in [0, 1, 100] {
            for s in [Some(Apps), Some(Games), Some(tint::Surface::PANEL)] {
                assert_eq!(still(s, g, false), Still::Screen);
            }
            let small = |kind| if g > 0 { kind } else { Still::None };
            assert_eq!(still(Some(Menus), g, false), small(Still::Screen));
            assert_eq!(still(Some(Bar), g, false), small(Still::Wall));
            assert_eq!(still(Some(Dock), g, false), small(Still::Wall));
            assert_eq!(still(None, g, false), Still::None);
            for s in [None, Some(Apps), Some(Menus), Some(Bar), Some(Dock)] {
                assert_eq!(still(s, g, true), Still::None, "in a game");
            }
        }
    }
    #[test]
    fn edge_strips_stay_on_their_edge_at_any_size() {
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            let [rel_at, at, rel, add] = edge.anchor(24.);
            for size in [Vector2::new(800., 600.), Vector2::new(300., 1320.)] {
                let got = (
                    Vector2::new(rel_at.X * size.X + at.X, rel_at.Y * size.Y + at.Y),
                    Vector2::new(rel.X * size.X + add.X, rel.Y * size.Y + add.Y),
                );
                assert_eq!(got, edge.rect(size, 24.), "{edge:?}");
            }
        }
    }
    #[test]
    fn edge_transform() {
        for scale in [1., 1.5, 2.] {
            let s = Vector2::new(1400. * scale, 900. * scale);
            let d = 24. * scale;
            let mut area = 0.;
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                let (at, size) = edge.rect(s, d);
                area += size.X * size.Y;
                let local = local_lens(s, Vector2::new(10., 6.), at);
                let full = refraction(s, Vector2::new(10., 6.));
                assert!((local.M31 + at.X - at.X * full.M11 - full.M31).abs() < 0.001);
                assert!((local.M32 + at.Y - at.Y * full.M22 - full.M32).abs() < 0.001);
            }
            // The rim, and the four corner squares twice (the strips cross-fade there).
            let rim = s.X * s.Y - (s.X - 2. * d) * (s.Y - 2. * d);
            assert_eq!(area, rim + 4. * d * d);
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
                assert_eq!(p.refract, if h <= 96. { Lens::Pill } else { Lens::Edges });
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
                let _brush = materials.backdrop(c, &source.cast()?, sigma, wash)?;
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
                None,
                false,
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

/// The front app's glass retunes the bar's plate and no other on the same thread; the slider's
/// own value is not touched.
#[test]
fn an_apps_glass_reaches_the_bar_plate_only() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let node = |key| -> Result<Node> {
        Ok(Node::leaf(
            120,
            40,
            Paint::Rect {
                argb: 0x40172648,
                radius: 12.,
                border: None,
            },
        )?
        .keyed(key)
        .material(Style::default())
        .transparent())
    };
    tint::set_liquid(40);
    PLATES.with_borrow_mut(Vec::clear);
    tint::draw_as(Some(tint::Surface::Bar));
    let _bar = ui.host(crate::Kind::Bar, &node(2)?, 100, false)?;
    tint::draw_as(Some(tint::Surface::Menus));
    let _menu = ui.host(crate::Kind::Bar, &node(2)?, 100, false)?;
    let frosted = || {
        plates()
            .iter()
            .map(|t| (t.surface, (t.t.get() * 100.).round() as u8))
            .collect::<Vec<_>>()
    };
    let want = |bar| {
        vec![
            (Some(tint::Surface::Bar), bar),
            (Some(tint::Surface::Menus), 60),
        ]
    };
    follow();
    assert_eq!(frosted(), want(60));
    tint::set_app_look(tint::AppLook::Clear);
    follow();
    assert_eq!(frosted(), want(0));
    assert_eq!(
        tint::liquid(),
        40,
        "the slider and the file keep the real value"
    );
    tint::set_app_look(tint::AppLook::Solid);
    follow();
    assert_eq!(frosted(), want(100));
    tint::set_app_look(tint::AppLook::Same);
    follow();
    assert_eq!(frosted(), want(60));

    // B101: at the slider's clear end both choices still show, on the bar and the Dock.
    tint::set_liquid(100);
    PLATES.with_borrow_mut(Vec::clear);
    let mut hosts = Vec::new();
    for surface in [
        tint::Surface::Bar,
        tint::Surface::Dock,
        tint::Surface::Menus,
    ] {
        tint::draw_as(Some(surface));
        hosts.push(ui.host(crate::Kind::Bar, &node(2)?, 100, false)?);
    }
    let filled = |look| {
        tint::set_app_look(look);
        follow();
        let all = plates();
        assert_eq!(all.len(), 3);
        all.iter()
            .map(|t| t.filled.get().expect("a tinted plate"))
            .collect::<Vec<_>>()
    };
    let same = filled(tint::AppLook::Same);
    let clear = filled(tint::AppLook::Clear);
    let solid = filled(tint::AppLook::Solid);
    for i in [0, 1] {
        assert!(clear[i] < same[i], "clearer: {clear:?} {same:?}");
        assert!(solid[i] >= same[i] + 0.15, "more solid: {solid:?} {same:?}");
    }
    assert_eq!([clear[2], solid[2]], [same[2]; 2], "menus do not follow");
    assert!(
        clear[0] >= readable(0x172648, Some([0., 1.])),
        "the main ink over white and black"
    );
    tint::set_app_look(tint::AppLook::Same);
    follow();
    tint::draw_as(None);
    Ok(())
}
