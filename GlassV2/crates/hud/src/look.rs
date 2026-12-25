//! The shared glass finish (Review 12 / 17 rule) and V1's motion settings, read-only.
use glass_ui::{Material, Motion, Node, Paint, Preset};
use std::collections::BTreeMap;
type Result<T> = windows::core::Result<T>;

#[derive(Clone, Copy)]
pub struct Look {
    pub wash: u32,
    pub frosted: bool,
    pub tone: u32,
}
impl Look {
    pub fn new(settings: &Settings, tone: u32) -> Self {
        let wash = match settings.get("glass_colour") {
            "wallpaper" => tone,
            "permenu" => glass_core::glass_color("graphite"),
            key => glass_core::glass_color(key),
        };
        Self {
            wash,
            frosted: settings.get("glass_material") == "frosted",
            tone,
        }
    }
    /// The same look in the tone of what lies behind the plate (glass-ui decides it).
    pub fn worn(self, tone: glass_ui::Tone) -> Self {
        Self {
            tone: tone.ground(),
            ..self
        }
    }
    /// Bright picture behind: light glass with dark ink (the bar's rule).
    pub fn light(&self) -> bool {
        glass_core::luminance(self.tone) > 0.32
    }
    pub fn ink(&self) -> u32 {
        if self.light() { 0xff151d2a } else { 0xfffafbff }
    }
    pub fn muted_ink(&self) -> u32 {
        if self.light() { 0xff2b303b } else { 0xffdfe3ea }
    }
    pub fn red(&self) -> u32 {
        self.legible(if self.light() { 0xffd70015 } else { 0xffff6961 })
    }
    /// Apple's system green (light / dark), for a battery on the charger.
    pub fn green(&self) -> u32 {
        let green = if self.light() { 0xff248a3d } else { 0xff30d158 };
        self.legible(glass_sys::tint::hue(green, self.ink()))
    }
    /// A colour moved toward the ink until it reads as words do on this plate, over any window.
    pub fn legible(&self, argb: u32) -> u32 {
        if glass_sys::tint::solid() {
            return argb;
        }
        let light = |c| glass_core::luminance(c) + 0.05;
        let fill = glass_core::glass_fill(self.wash, self.tone, self.frosted) & 0xffffff
            | u32::from(glass_ui::plate_alpha(glass_sys::tint::liquid(), false)) << 24;
        let halo =
            u32::from(glass_ui::halo_shade()) << 24 | if self.light() { 0xffffff } else { 0 };
        let backs = [0xff000000, 0xffffffff]
            .map(|window| light(glass_ui::over(halo, glass_ui::over(fill, window))));
        (0..10)
            .map(|part| glass_ui::over(self.ink() & 0xffffff | (part * 255 / 10) << 24, argb))
            .find(|&c| {
                backs
                    .iter()
                    .all(|&back| light(c).max(back) / light(c).min(back) >= 4.5)
            })
            .unwrap_or(self.ink())
    }
    pub fn track(&self) -> u32 {
        if self.light() { 0x2a151d2a } else { 0x3dffffff }
    }
    /// The same material and tint table as the bar, Dock and Notification Center.
    pub fn glass(&self, w: u32, h: u32, radius: f32, key: usize) -> Result<Node> {
        Ok(Node::leaf(
            w,
            h,
            Paint::Rect {
                argb: glass_core::glass_fill(self.wash, self.tone, self.frosted),
                radius,
                border: Some(0x75ffffff),
            },
        )?
        .keyed(key)
        .continuous(true)
        .material(Material {
            squircle: true,
            wash: self.wash,
            frosted: self.frosted,
            active: true,
        })
        .transparent())
    }
}
pub fn rect(w: u32, h: u32, argb: u32, radius: f32) -> Result<Node> {
    Node::leaf(
        w,
        h,
        Paint::Rect {
            argb,
            radius,
            border: None,
        },
    )
}

/// The shared V2 settings (glass_core::shared()), read once and never written here.
// shortcut: read at start only; a changed setting needs a HUD restart (the shell restarts it).
#[derive(Default)]
pub struct Settings(BTreeMap<String, String>);
impl Settings {
    pub fn load() -> Self {
        // Makes the V2 file (one V1 import) if no other part did yet.
        let _ = glass_core::shared();
        let raw = glass_sys::settings_text();
        Self(
            raw.trim_start_matches('\u{feff}')
                .lines()
                .filter_map(|l| l.split_once('='))
                .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_owned()))
                .collect(),
        )
    }
    pub fn get(&self, key: &str) -> &str {
        self.0.get(key).map_or("", String::as_str)
    }
    pub fn on(&self, key: &str) -> bool {
        !matches!(self.get(key), "0" | "false" | "off")
    }
    pub fn games(&self) -> Vec<String> {
        glass_core::decode(self.get("games_manual"), 3)
            .into_iter()
            .filter_map(|r| r.into_iter().next())
            .collect()
    }
    /// The HUD's motion for one kind: V1's "brightness" switch covers the whole pill (as in
    /// V1) and each kind has its own: anim_volume (V1), anim_brightness (V1), and the V2-only
    /// anim_hud_mic, anim_hud_keyboard, anim_hud_charger, anim_hud_mode (on unless set to 0).
    pub fn hud_motion(&self, kind: crate::logic::Kind) -> Motion {
        use crate::logic::Kind::*;
        let id = match kind {
            Volume => "volume",
            Brightness => "brightness",
            Mic => "hud_mic",
            Keyboard => "hud_keyboard",
            Charger => "hud_charger",
            Mode => "hud_mode",
        };
        let pill = self.motion(Preset::Snappy, "brightness");
        let own = self.motion(Preset::Snappy, id);
        // The keys' glow also obeys "simple on battery".
        let read = |k: &str| self.0.get(k).map(String::as_str);
        let live = own.live && (kind != Keyboard || Motion::current(own.preset, id, read).live);
        Motion {
            instant: pill.instant || own.instant,
            live,
            ..own
        }
    }
    /// Settings > Animations: "brightness" covers the HUD (as in V1), "screenshot" the thumbnail.
    pub fn motion(&self, preset: Preset, area: &str) -> Motion {
        Motion::resolve(
            preset,
            area,
            |k| self.0.get(k).map(String::as_str),
            glass_ui::windows_motion().unwrap_or(true),
            false,
            false,
        )
    }
}
/// Words on the plate and its cards, over a black and a white window, at every glass value.
#[test]
fn words_read_on_clear_glass() {
    use glass_sys::tint;
    use glass_ui::over;
    let light = |c| glass_core::luminance(c) + 0.05;
    for tone in [0xfffafafa, 0xff101010] {
        for g in [0, 25, 50, 75, 100] {
            tint::force_liquid(Some(g));
            let strength = u32::from(glass_ui::plate_alpha(g, false));
            let t = Look::new(&Settings::default(), tone);
            let fill = glass_core::glass_fill(t.wash, t.tone, t.frosted) & 0xffffff;
            // The halo glass-ui bakes round words on glass, opposite to the ink.
            let halo =
                u32::from(glass_ui::halo_shade()) << 24 | if t.light() { 0xffffff } else { 0 };
            for window in [0xff000000, 0xffffffff] {
                let plate = over(fill | strength << 24, window);
                for surface in [plate] {
                    let back = light(over(halo, surface));
                    for argb in [t.ink(), t.muted_ink(), t.red(), t.green()] {
                        let ink = light(argb);
                        assert!(
                            ink.max(back) / ink.min(back) >= 4.5,
                            "{tone:x} {g} {window:x} {argb:x}"
                        );
                    }
                }
            }
        }
    }
    tint::force_liquid(None);
}
