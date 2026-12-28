//! Whether a glass plate is dark with white ink or light with dark ink. One decision for every
//! surface, from what lies behind the plate, made before its tree is built.
use windows::core::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// A dark dim and white ink.
    Dark,
    /// A light dim and dark ink.
    Light,
}
/// What lies behind a plate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Behind {
    /// Mean brightness of its picture (0..1): the screen or the wallpaper under it.
    Picture(f32),
    /// The solid black menu bar.
    Black,
    /// No picture: a guard, a game, "Reduce transparency", a window in front of the wallpaper.
    Unknown,
}
/// Between these the picture suits either tone and the plate goes with Windows' own look.
const DARK: f32 = 0.45;
const LIGHT: f32 = 0.55;
/// The one tone decision. A plate keeps its answer while it is open, unless its caller asks
/// again after a new read of what lies behind ([`crate::Host::tone_behind`]).
pub fn tone(behind: Behind, windows: Tone) -> Tone {
    match behind {
        Behind::Black => Tone::Dark,
        Behind::Picture(v) if v < DARK => Tone::Dark,
        Behind::Picture(v) if v > LIGHT => Tone::Light,
        _ => windows,
    }
}
impl Tone {
    /// Windows' own light or dark app look.
    pub fn windows() -> Self {
        if glass_sys::theme::apps_light() {
            Self::Light
        } else {
            Self::Dark
        }
    }
    /// A colour that stands for what is behind, for a picker that derives its look from the
    /// wallpaper colour (`glass_fill`, `luminance(tone) > 0.32`).
    pub fn ground(self) -> u32 {
        match self {
            Self::Dark => 0x182233,
            Self::Light => 0xcccccc,
        }
    }
    /// Primary ink: solid, so words stay readable at every glass value.
    pub fn ink(self) -> u32 {
        match self {
            Self::Dark => 0xffff_ffff,
            Self::Light => 0xff13_151a,
        }
    }
}
/// An icon as light as light glass (a white mark) or as dark as dark glass, with a soft contact
/// shadow of its own shape under it, so it stays seen there; a light halo on dark glass.
/// `bgra`: premultiplied, `w` x `h`. `None`: it stands out as it is, draw it unchanged.
pub fn lift_icon(bgra: &[u8], w: usize, h: usize, on: Tone) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || w.checked_mul(h).and_then(|n| n.checked_mul(4)) != Some(bgra.len()) {
        return None;
    }
    let (mut light, mut cover) = (0f32, 0f32);
    for p in bgra.as_chunks::<4>().0 {
        // (Premultiplied: each colour already carries its share of the coverage.)
        light += 0.0722 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.2126 * f32::from(p[2]);
        cover += f32::from(p[3]);
    }
    let mean = light / cover.max(1.);
    let (alike, shade) = match on {
        Tone::Light => (mean > 0.8, 0.),
        Tone::Dark => (mean < 0.2, 255.),
    };
    if cover == 0. || !alike {
        return None;
    }
    // Its coverage, blurred by a box in each direction and dropped a little.
    let r = (w.min(h) / 24).max(1);
    let drop = if on == Tone::Light { r.div_ceil(2) } else { 0 };
    let blur = |from: &[f32], step: usize, len: usize| {
        let mut to = vec![0.; from.len()];
        for (i, v) in to.iter_mut().enumerate() {
            let at = i / step % len;
            let near = at.saturating_sub(r)..(at + r + 1).min(len);
            *v = near.map(|n| from[i - at * step + n * step]).sum::<f32>() / (2 * r + 1) as f32;
        }
        to
    };
    let shape: Vec<f32> = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| f32::from(p[3]))
        .collect();
    let soft = blur(&blur(&shape, 1, w), w, h);
    let mut out = bgra.to_vec();
    for (i, p) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let Some(from) = (i / w).checked_sub(drop) else {
            continue;
        };
        let under = 0.55 * soft[from * w + i % w] * (1. - f32::from(p[3]) / 255.);
        for c in &mut p[..3] {
            *c = (f32::from(*c) + under * shade / 255.).round().min(255.) as u8;
        }
        p[3] = (f32::from(p[3]) + under).round().min(255.) as u8;
    }
    Some(out)
}
/// The tone for a pop-up or panel about to open over `rect` ([x, y, w, h] physical, still
/// hidden) at `scale`: one guarded look at the screen there, which its rim picture then uses.
pub fn tone_at(rect: [i32; 4], scale: f32) -> Tone {
    let seen = crate::liquid::sample::look_at(rect, scale);
    tone(
        seen.map_or(Behind::Unknown, Behind::Picture),
        Tone::windows(),
    )
}
/// A panel is about to open (its opener is pressed): wake the privacy check now, so
/// [`tone_at`] does not wait for it. Reads nothing from the screen.
pub fn expect_panel() {
    crate::liquid::sample::demand()
}
/// The tone for the menu bar, Dock or a widget over `rect` while no window covers it, from the
/// wallpaper there. Before that was read: from the wallpaper's top strip.
pub fn wall_tone(rect: [i32; 4]) -> Tone {
    if glass_sys::tint::solid() {
        return Tone::windows();
    }
    let seen = crate::liquid::wall::light(rect).or_else(|| {
        let [b, g, r, _] = glass_sys::preview::wallpaper_tone()?.to_le_bytes();
        Some((0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 255.)
    });
    tone(
        seen.map_or(Behind::Unknown, Behind::Picture),
        Tone::windows(),
    )
}
impl crate::Host<'_> {
    /// The tone of the picture this host's plate shows now; `None` with none (keep the one
    /// the plate has, or ask [`Tone::windows`]).
    pub fn tone(&self) -> Option<Tone> {
        crate::liquid::sample::light_behind(&self.lighting)
            .map(|v| tone(Behind::Picture(v), Tone::windows()))
    }
    /// The tone of `rect` after a new read of what lies behind; `None` while there is none.
    /// `read` remembers the read already judged: start each opening with `None`.
    pub fn tone_behind(
        &self,
        rect: [i32; 4],
        read: &mut Option<std::time::Instant>,
    ) -> Option<Tone> {
        let (light, born) = crate::liquid::sample::light_over(&self.lighting, rect, *read)?;
        *read = Some(born);
        Some(tone(Behind::Picture(light), Tone::windows()))
    }
    /// The same tree in the other tone while it is on screen: its plate and keyed words
    /// crossfade in 150 ms.
    // shortcut: an unkeyed word or a plate whose border changes lands at once, key it when one
    // shows on an always-up surface.
    pub fn retone(&mut self, tree: crate::Node, motion: crate::Motion) -> Result<()> {
        // Reduce motion's crossfade is exactly this one, and needs no movement.
        let motion = crate::Motion {
            fade: true,
            ..motion
        };
        self.animate_tree(tree, motion)?;
        let words: Vec<usize> = self.outgoing.keys().copied().collect();
        words
            .into_iter()
            .try_for_each(|id| self.reveal(id, false, motion))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, Node, Paint};

    /// The gate is private to the sampler, so this reads the source: it only asks, never looks.
    #[test]
    fn an_expected_panel_wakes_the_privacy_check_and_nothing_more() {
        let code = include_str!("tone.rs").replace('\r', "");
        assert!(code.contains(concat!(
            "pub fn expect_panel() {\n",
            "    crate::liquid::sample::demand()\n}"
        )));
    }

    #[test]
    fn a_white_icon_on_light_glass_gets_a_shadow_of_its_shape() {
        // A white square in the middle of an empty 48 px icon.
        let icon: Vec<u8> = (0..48 * 48)
            .flat_map(|i| {
                let inside = (16..32).contains(&(i % 48)) && (16..32).contains(&(i / 48));
                [if inside { 255 } else { 0 }; 4]
            })
            .collect();
        let lifted = lift_icon(&icon, 48, 48, Tone::Light).expect("lifted");
        let at = |px: &[u8], x: usize, y: usize| px[(y * 48 + x) * 4..][..4].to_vec();
        assert_eq!(
            at(&lifted, 24, 24),
            [255; 4],
            "the icon itself is as it was"
        );
        let under = at(&lifted, 24, 33);
        assert!(
            under[3] > 20 && under[0] == 0,
            "a dark shadow under it: {under:?}"
        );
        assert_eq!(at(&lifted, 2, 2), [0; 4], "nothing far from it");
        assert!(lift_icon(&icon, 48, 48, Tone::Dark).is_none(), "stands out");
        let black: Vec<u8> = icon.chunks(4).flat_map(|p| [0, 0, 0, p[3]]).collect();
        assert!(lift_icon(&black, 48, 48, Tone::Light).is_none());
        let halo = lift_icon(&black, 48, 48, Tone::Dark).expect("halo");
        assert!(at(&halo, 24, 33)[0] > 20, "a light halo");
    }
    #[test]
    fn one_tone_from_what_is_behind() {
        use Tone::*;
        for windows in [Dark, Light] {
            assert_eq!(tone(Behind::Black, windows), Dark);
            assert_eq!(tone(Behind::Unknown, windows), windows);
            for (v, want) in [
                (0., Dark),
                (0.449, Dark),
                (0.45, windows),
                (0.5, windows),
                (0.55, windows),
                (0.551, Light),
                (1., Light),
            ] {
                assert_eq!(tone(Behind::Picture(v), windows), want, "{v}");
            }
            assert_eq!(tone(Behind::Picture(f32::NAN), windows), windows);
        }
        // The pickers' own rule reads the ground the same way round.
        assert!(glass_luminance(Light.ground()) > 0.32 && glass_luminance(Dark.ground()) < 0.32);
    }
    fn glass_luminance(rgb: u32) -> f64 {
        let part = |shift: u32| {
            let v = f64::from((rgb >> shift) & 255) / 255.;
            ((v + 0.055) / 1.055).powf(2.4)
        };
        0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
    }
    #[test]
    fn a_new_tone_crossfades_the_words_and_the_plate() -> Result<()> {
        use windows::core::h;
        let ui = crate::Ui::new_proof()?;
        let tree = |plate: u32, t: Tone| -> Result<Node> {
            let paint = Paint::Rect {
                argb: plate,
                radius: 14.,
                border: None,
            };
            Node::leaf(200, 28, paint)?
                .keyed(2)
                .material(crate::Material::default())
                .with_children(vec![(
                    8,
                    4,
                    ui.label("Fri", 13., 400, 90, false, t.ink())?.keyed(3),
                )])
        };
        let mut host = ui.host(Kind::Bar, &tree(0xaa0c1016, Tone::Dark)?, 100, false)?;
        let still = crate::Motion {
            preset: crate::Preset::Default,
            fade: false,
            live: true,
            instant: false,
            speed: 1.,
        };
        host.retone(tree(0x8cffffff, Tone::Light)?, still)?;
        assert_eq!(host.layer(3)?.Children()?.Count()?, 2, "old and new ink");
        assert!(host.fill_moving(2)?, "the dim glides to its new colour");
        let word = host.layer(3)?.Children()?.First()?.Current()?;
        assert!(word.TryGetAnimationController(h!("Opacity")).is_ok());
        // With animations off it lands at once.
        let off = crate::Motion {
            instant: true,
            ..still
        };
        host.retone(tree(0xaa0c1016, Tone::Dark)?, off)?;
        assert_eq!(host.layer(3)?.Children()?.Count()?, 1);
        assert!(!host.fill_moving(2)?);
        Ok(())
    }
}
