//! What the wallpaper engine can draw (`wall_scene`), and how often.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Scene {
    /// The owner's art with slow waves (`shader.hlsl`).
    #[default]
    Velvet,
    /// The Windows picture as it is: only under the weather, never picked.
    Photo,
    /// The Windows picture in layers, with a clock in it.
    Depth,
    Sky,
    Aurora,
    Drift,
    Ocean,
    Fireflies,
}
impl Scene {
    /// The stored setting; an unknown one is Velvet.
    pub(crate) fn parse(setting: Option<&str>) -> Self {
        match setting.unwrap_or_default().trim() {
            "depth" => Self::Depth,
            "sky" => Self::Sky,
            "aurora" => Self::Aurora,
            "drift" => Self::Drift,
            "ocean" => Self::Ocean,
            "fireflies" => Self::Fireflies,
            _ => Self::Velvet,
        }
    }
    /// Its pixel shader (`build.rs` compiles one for each entry).
    pub(crate) fn ps(self) -> &'static [u8] {
        match self {
            Self::Velvet => include_bytes!(concat!(env!("OUT_DIR"), "/ps")),
            Self::Photo => include_bytes!(concat!(env!("OUT_DIR"), "/ps_photo")),
            Self::Depth => include_bytes!(concat!(env!("OUT_DIR"), "/ps_depth")),
            Self::Sky => include_bytes!(concat!(env!("OUT_DIR"), "/ps_sky")),
            Self::Aurora => include_bytes!(concat!(env!("OUT_DIR"), "/ps_aurora")),
            Self::Drift => include_bytes!(concat!(env!("OUT_DIR"), "/ps_drift")),
            Self::Ocean => include_bytes!(concat!(env!("OUT_DIR"), "/ps_ocean")),
            Self::Fireflies => include_bytes!(concat!(env!("OUT_DIR"), "/ps_fireflies")),
        }
    }
    /// It shows the Windows picture.
    pub(crate) fn photo(self) -> bool {
        matches!(self, Self::Photo | Self::Depth)
    }
    /// Soft shapes: drawn at half size and stretched by Windows.
    pub(crate) fn half_size(self) -> bool {
        matches!(self, Self::Aurora | Self::Drift | Self::Ocean)
    }
    /// Frames a second of its own movement, 0 = a still picture (redrawn when something changes,
    /// the sky every 30 s). `gentle` is the battery choice that is not "still" or "normal".
    pub(crate) fn rate(self, ac: bool, policy: &str, amp: f32, dim: bool, saver: bool) -> u32 {
        let full = match self {
            Self::Velvet => 30,
            Self::Aurora => 20,
            Self::Drift => 12,
            Self::Ocean => 24,
            Self::Fireflies => 15,
            Self::Photo | Self::Depth | Self::Sky => return 0,
        };
        if amp == 0. || (!ac && (policy == "still" || (policy != "normal" && (saver || dim)))) {
            0
        } else if !ac && policy != "normal" {
            match self {
                Self::Aurora | Self::Drift => 8,
                _ => 12,
            }
        } else if dim {
            full / 2
        } else {
            full
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_setting_parses_and_the_rates_follow_the_power() {
        let names = [
            "velvet",
            "depth",
            "sky",
            "aurora",
            "drift",
            "ocean",
            "fireflies",
        ];
        let scenes = names.map(|n| Scene::parse(Some(n)));
        for (i, a) in scenes.iter().enumerate() {
            assert!(scenes[i + 1..].iter().all(|b| a != b), "{a:?}");
        }
        for other in [None, Some("photo"), Some("x")] {
            assert_eq!(Scene::parse(other), Scene::Velvet);
        }
        let r = |s: Scene, ac, policy, dim, saver| s.rate(ac, policy, 0.42, dim, saver);
        for s in scenes {
            let full = r(s, true, "gentle", false, false);
            assert_eq!(full == 0, matches!(s, Scene::Depth | Scene::Sky), "{s:?}");
            assert_eq!(r(s, false, "still", false, false), 0);
            assert_eq!(r(s, false, "gentle", false, true), 0, "Energy Saver");
            assert_eq!(r(s, false, "gentle", true, false), 0, "away, on battery");
            assert_eq!(r(s, false, "normal", false, true), full);
            assert_eq!(s.rate(true, "gentle", 0., false, false), 0, "reduce motion");
            let battery = r(s, false, "gentle", false, false);
            assert!(battery <= 12 && battery <= full, "{s:?}");
            assert_eq!(r(s, true, "gentle", true, false), full / 2);
        }
        assert_eq!(r(Scene::Ocean, false, "gentle", false, false), 12);
        assert_eq!(r(Scene::Aurora, false, "gentle", false, false), 8);
    }
}
