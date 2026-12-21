//! Read-only transitions. Only observed states are eligible, never key presses.
use crate::{
    pilot::{Snapshot, State},
    status::Power,
};
use serde_json::Value as JsonObject;
use std::{io::Read, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toast {
    MicMuted(bool),
    Plugged(bool, Option<u8>),
    Mode(u8),
    Keyboard(u8),
    Touchpad(bool),
    Camera(bool),
    FnLock(bool),
    Gpu(u8),
    ChargeLimit(u8),
}
#[derive(Default, Clone, Copy)]
pub(crate) struct Facts {
    pub muted: Option<bool>,
    ac: Option<bool>,
    percent: Option<u8>,
    limit: Option<u8>,
    pub mode: Option<u8>,
    keyboard: Option<u8>,
    pub touchpad: Option<bool>,
    camera: Option<bool>,
    fn_lock: Option<bool>,
    pub gpu: Option<u8>,
}

pub(crate) fn directory() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("GHelper"))
}

pub(crate) fn config() -> Option<JsonObject> {
    let mut text = String::new();
    std::fs::File::open(directory()?.join("config.json"))
        .ok()?
        .take(1_048_577)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() > 1_048_576 {
        return None;
    }
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}
fn number(json: &JsonObject, key: &str, max: u8) -> Option<u8> {
    let n = json.get(key)?.as_f64()?;
    (n.fract() == 0. && (0.0..=f64::from(max)).contains(&n)).then_some(n as u8)
}
fn keyboard(json: &JsonObject) -> [Option<u8>; 2] {
    ["keyboard_brightness", "keyboard_brightness_ac"].map(|key| number(json, key, 3))
}
/// G-Helper's keyboard-light steps (0..=3): [on the charger, on battery] (its key naming).
pub fn keyboard_levels() -> [Option<u8>; 2] {
    config().map_or([None, None], |json| keyboard(&json))
}
impl Facts {
    pub(crate) fn read(
        status: &Snapshot,
        muted: Option<bool>,
        touchpad: Option<bool>,
        prior: Option<Self>,
    ) -> Self {
        let mut result = Self {
            muted,
            touchpad,
            ..Default::default()
        };
        if let State::Available(Power { ac, percent, .. }) = &status.battery {
            result.ac = *ac;
            result.percent = *percent;
        }
        if let Some(previous) = prior.filter(|v| v.ac == result.ac) {
            return Self {
                ac: result.ac,
                percent: result.percent,
                muted,
                touchpad,
                ..previous
            };
        }
        if let Some(json) = config() {
            let number = |key: &str, max: u8| number(&json, key, max);
            result.mode = number("performance_mode", 4);
            result.limit = number("charge_limit", 100).filter(|n| *n >= 40);
            result.gpu = number("gpu_mode", 2);
            result.fn_lock = number("fn_lock", 1).map(|v| v == 1);
            result.camera = number("camera_status", 1).map(|v| v == 1);
            result.keyboard = result
                .ac
                .and_then(|line| keyboard(&json)[usize::from(!line)]);
        }
        result
    }
    pub(crate) fn changed(self, old: Self) -> Option<Toast> {
        use Toast::*;
        fn delta<T: PartialEq>(a: Option<T>, b: Option<T>) -> Option<T> {
            let value = b?;
            (a? != value).then_some(value)
        }
        if let Some(ac) = delta(old.ac, self.ac) {
            return Some(Plugged(ac, self.percent));
        }
        if let Some(t) = delta(old.muted, self.muted)
            .map(MicMuted)
            .or_else(|| delta(old.touchpad, self.touchpad).map(Touchpad))
            .or_else(|| delta(old.camera, self.camera).map(Camera))
            .or_else(|| delta(old.fn_lock, self.fn_lock).map(FnLock))
            .or_else(|| delta(old.mode, self.mode).map(Mode))
            .or_else(|| delta(old.gpu, self.gpu).map(Gpu))
            .or_else(|| delta(old.keyboard, self.keyboard).map(Keyboard))
        {
            return Some(t);
        }
        let limit = self.limit?;
        (old.ac == Some(true)
            && self.ac == Some(true)
            && old.limit == Some(limit)
            && old.percent? < limit
            && self.percent? >= limit)
            .then_some(ChargeLimit(limit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyboard_light_levels() -> serde_json::Result<()> {
        let parse = |t: &str| serde_json::from_str::<JsonObject>(t);
        let json = parse(r#"{"gpu_mode":1,"keyboard_brightness": 2,"keyboard_brightness_ac":1}"#)?;
        assert_eq!(keyboard(&json), [Some(2), Some(1)]);
        assert_eq!(keyboard(&parse("{}")?), [None, None]);
        assert_eq!(
            keyboard(&parse(r#"{"keyboard_brightness":7}"#)?),
            [None, None]
        );
        Ok(())
    }
    #[test]
    fn no_replay_on_start_recovery_or_repeated_snapshot() {
        let old = Facts {
            muted: Some(true),
            ac: Some(true),
            limit: Some(80),
            percent: Some(79),
            ..Default::default()
        };
        assert_eq!(old.changed(Facts::default()), None);
        assert_eq!(old.changed(old), None);
        assert_eq!(
            Facts {
                percent: Some(80),
                ..old
            }
            .changed(old),
            Some(Toast::ChargeLimit(80))
        );
        assert_eq!(
            Facts {
                limit: Some(75),
                ..old
            }
            .changed(old),
            None
        );
        assert_eq!(
            Facts {
                ac: Some(false),
                ..old
            }
            .changed(old),
            Some(Toast::Plugged(false, Some(79)))
        );
        assert_eq!(
            Facts {
                muted: Some(false),
                ..old
            }
            .changed(old),
            Some(Toast::MicMuted(false))
        );
    }
    #[test]
    fn one_osd_per_change() {
        let old = Facts {
            mode: Some(2),
            gpu: Some(0),
            keyboard: Some(1),
            camera: Some(true),
            fn_lock: Some(true),
            touchpad: Some(true),
            ..Default::default()
        };
        for (now, expected) in [
            (
                Facts {
                    mode: Some(0),
                    gpu: Some(1),
                    ..old
                },
                Toast::Mode(0),
            ),
            (
                Facts {
                    gpu: Some(1),
                    ..old
                },
                Toast::Gpu(1),
            ),
            (
                Facts {
                    keyboard: Some(2),
                    ..old
                },
                Toast::Keyboard(2),
            ),
            (
                Facts {
                    camera: Some(false),
                    ..old
                },
                Toast::Camera(false),
            ),
            (
                Facts {
                    touchpad: Some(false),
                    ..old
                },
                Toast::Touchpad(false),
            ),
            (
                Facts {
                    fn_lock: Some(false),
                    ..old
                },
                Toast::FnLock(false),
            ),
        ] {
            assert_eq!(now.changed(old), Some(expected));
        }
    }
}
