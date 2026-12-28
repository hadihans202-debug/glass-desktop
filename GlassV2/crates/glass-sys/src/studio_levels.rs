//! The choices inside each Windows Studio Effect (standard or portrait blur, the two eye
//! contact modes). Never asks the camera: what is offered and picked comes from the same
//! Windows defaults store the on/off switches use, as their last read left it.
//! Effects in the switches' order: background, eye contact, auto framing, portrait light.
use std::sync::{
    Mutex, PoisonError,
    atomic::{
        AtomicBool,
        Ordering::{Acquire, Release},
    },
};
use windows::Win32::Media::KernelStreaming::*;

/// One choice of one effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub label: &'static str,
    /// What Windows stores for it; 0 is off. Sent back as `Command::StudioLevel`.
    pub flags: u64,
    pub now: bool,
}
const BLUR: u64 = KSCAMERA_EXTENDEDPROP_BACKGROUNDSEGMENTATION_BLUR;
const SHALLOW: u64 = KSCAMERA_EXTENDEDPROP_BACKGROUNDSEGMENTATION_SHALLOWFOCUS;
const GAZE: u64 = KSCAMERA_EXTENDEDPROP_EYEGAZECORRECTION_ON;
const STARE: u64 = KSCAMERA_EXTENDEDPROP_EYEGAZECORRECTION_STARE;
const FRAMED: u64 = KSCAMERA_EXTENDEDPROP_DIGITALWINDOW_AUTOFACEFRAMING;
const TABLE: [&[(&str, u64)]; 4] = [
    &[
        ("Off", 0),
        ("Standard blur", BLUR),
        ("Portrait blur", BLUR | SHALLOW),
    ],
    &[
        ("Off", 0),
        ("Standard", GAZE),
        ("Teleprompter", GAZE | STARE),
    ],
    &[("Off", 0), ("On", FRAMED)],
    &[("Off", 0), ("On", 1)],
];

/// The choices for an effect. `capability`: the bits the driver recorded in the store; 0 when
/// it recorded none, and then Windows' own standard choices are offered.
pub fn choices(effect: usize, capability: u64, flags: u64) -> Vec<Level> {
    TABLE
        .get(effect)
        .into_iter()
        .flat_map(|list| list.iter())
        .filter(|(_, f)| capability == 0 || f & (capability | flags) == *f)
        .map(|&(label, f)| Level {
            label,
            flags: f,
            now: f == flags,
        })
        .collect()
}
/// A choice some effect really has.
pub fn valid(effect: u8, flags: u64) -> bool {
    TABLE
        .get(usize::from(effect))
        .is_some_and(|list| list.iter().any(|c| c.1 == flags))
}
static READ: AtomicBool = AtomicBool::new(false);
pub(crate) fn mark_read() {
    READ.store(true, Release);
}
/// Whether this process's asked-for read of the effects has come back, whatever it found.
/// Before that, an effect without choices is not yet "unavailable".
pub fn was_read() -> bool {
    READ.load(Acquire)
}
/// (capability, flags) per effect, once read.
static SEEN: Mutex<Option<[(u64, u64); 4]>> = Mutex::new(None);
pub(crate) fn note(effects: [(u64, u64); 4]) {
    *SEEN.lock().unwrap_or_else(PoisonError::into_inner) = Some(effects);
}
/// Each effect's choices as last read; all empty before the first read of this process.
pub fn cached() -> [Vec<Level>; 4] {
    let seen = *SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    std::array::from_fn(|i| seen.map_or_else(Vec::new, |s| choices(i, s[i].0, s[i].1)))
}
pub(crate) fn set(
    effect: u8,
    flags: u64,
    permit: &crate::controls::Permit,
) -> windows::core::Result<()> {
    if !valid(effect, flags) {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    let pick = (flags != 0).then_some(flags);
    crate::panel_data::studio(Some((effect, flags != 0, pick, permit))).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_asked_read_is_told_once_it_came_back() {
        assert!(!was_read());
        mark_read();
        assert!(was_read());
        // Right after the panel worker's read, whatever it returned.
        let worker = include_str!("controls.rs").replace(char::is_whitespace, "");
        assert!(worker.contains("panel_data::studio(None);studio_levels::mark_read();"));
    }
    #[test]
    fn choices_follow_what_the_driver_recorded() {
        let labels = |e, c, f| choices(e, c, f).iter().map(|l| l.label).collect::<Vec<_>>();
        assert_eq!(labels(0, 0, 0), ["Off", "Standard blur", "Portrait blur"]);
        assert_eq!(labels(0, BLUR, BLUR), ["Off", "Standard blur"]);
        assert_eq!(labels(1, GAZE | STARE, 0).len(), 3);
        assert!(labels(9, 0, 0).is_empty());
        let now: Vec<bool> = choices(0, 0, BLUR | SHALLOW)
            .iter()
            .map(|l| l.now)
            .collect();
        assert_eq!(now, [false, false, true]);
        assert!(valid(0, BLUR) && valid(3, 0) && !valid(3, 2) && !valid(4, 0));
        assert_eq!((BLUR, SHALLOW, GAZE, STARE, FRAMED), (1, 4, 1, 2, 1));
        note([(0, BLUR), (0, 0), (0, FRAMED), (0, 1)]);
        let seen = cached();
        assert!(seen[0][1].now && seen[1][0].now && seen[2][1].now && seen[3][1].now);
    }
}
