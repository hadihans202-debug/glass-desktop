//! Small drivers the bar's loop runs beside its drawing: what ModePicker's lid is told, the
//! held key to speak, and the teleprompter's script.
use glass_sys::mission::Toggle;
use glass_sys::picker_link::{DOWNLOAD, ENDED, PAUSED, TIMER, pair};

/// How often a running download's level is said again (ModePicker may have started meanwhile).
const AGAIN_MS: u64 = 30_000;

/// What ModePicker's lid was last told. Only a change travels.
#[derive(Default)]
pub(crate) struct LidSends {
    /// Paused, total ms, and when it ends (bar time).
    timer: Option<(bool, u64, u64)>,
    download: Option<(u32, u64)>,
}
impl LidSends {
    /// `timer`: (paused, left ms, total ms). `download`: level 0..=28. `send` is
    /// `picker_link::send`; what nobody took is said again at the next look.
    pub(crate) fn step(
        &mut self,
        timer: Option<(bool, u64, u64)>,
        download: Option<u32>,
        now: u64,
        mut send: impl FnMut(usize, isize) -> bool,
    ) {
        let secs = |ms: u64| u32::try_from(ms.div_ceil(1000)).unwrap_or(u32::MAX);
        match timer {
            Some((paused, left, total)) => {
                let end = if paused { left } else { now + left };
                let same = self
                    .timer
                    .is_some_and(|(p, t, e)| p == paused && t == total && e.abs_diff(end) <= 1500);
                let kind = if paused { PAUSED } else { TIMER };
                // Refused: ModePicker is gone, so what it was told is forgotten.
                if !same {
                    self.timer =
                        send(kind, pair(secs(left), secs(total))).then_some((paused, total, end));
                }
            }
            None => {
                if self.timer.take().is_some() {
                    send(ENDED + TIMER, 0);
                }
            }
        }
        match download {
            Some(level) => {
                let same = self
                    .download
                    .is_some_and(|(l, at)| l == level && now.saturating_sub(at) < AGAIN_MS);
                // (A time kept after a refusal would be a wake that is always due.)
                if !same {
                    self.download = send(DOWNLOAD, level as isize).then_some((level, now));
                }
            }
            None => {
                if self.download.take().is_some() {
                    send(ENDED + DOWNLOAD, 0);
                }
            }
        }
    }
    /// When the running download must be said again.
    pub(crate) fn next(&self) -> Option<u64> {
        self.download.map(|(_, at)| at + AGAIN_MS)
    }
}

/// The setting's key to speak: (modifiers, key). "Off" and anything else: none.
pub(crate) fn speak_keys(name: Option<&str>) -> Option<(u32, u32)> {
    match name?.to_ascii_lowercase().as_str() {
        "f9" => Some((0, 0x78)),
        // Control and Alt.
        "ctrl+alt+z" => Some((2 | 1, 0x5a)),
        _ => None,
    }
}
/// Why a held key is not listened to.
pub(crate) fn refusal(call: bool, mic_muted: bool, sharing: bool) -> Option<&'static str> {
    if call {
        Some("In a call: the others would hear you")
    } else if mic_muted {
        Some("Microphone is muted")
    } else if sharing {
        Some("Not while you share the screen")
    } else {
        None
    }
}

/// The key to speak and the running dictation.
#[derive(Default)]
pub(crate) struct Speak {
    /// Registered once per change: a key another program holds is not retried every pass.
    wanted: Option<(u32, u32)>,
    pub(crate) key: Option<Toggle>,
    pub(crate) run: Option<glass_sys::dictate::Dictation>,
    /// Esc, taken from the window in front while a run is on (empty: not taken).
    pub(crate) esc: Vec<Toggle>,
}
/// Esc stays ours until the run is over and the key is up: given back while it is down, its
/// auto-repeat would reach the window in front.
pub(crate) fn keep_esc(running: bool, esc_down: bool) -> bool {
    running || esc_down
}
#[test]
fn esc_is_given_back_only_after_the_run_and_with_the_key_up() {
    assert!(keep_esc(true, false) && keep_esc(true, true));
    assert!(keep_esc(false, true));
    assert!(!keep_esc(false, false));
}
impl Speak {
    /// Plain Esc, and Esc with the speak key's modifiers (they are often still down); a key
    /// another program holds is left out.
    pub(crate) fn take_esc(&mut self) {
        let mods = self.wanted.map_or(0, |(mods, _)| mods);
        self.esc = [Some(0), (mods != 0).then_some(mods)]
            .into_iter()
            .flatten()
            .filter_map(|mods| Toggle::key(mods, 0x1b).ok())
            .collect();
    }
    /// Esc was pressed since the last look.
    pub(crate) fn esc_pressed(&self) -> bool {
        // (Every one is asked, so none keeps an old press.)
        self.esc.iter().fold(false, |any, key| key.pressed() | any)
    }
    pub(crate) fn register(&mut self, wanted: Option<(u32, u32)>) {
        // No speaking here (a game, a full screen): Esc is not ours to keep.
        if wanted.is_none() {
            self.esc.clear();
        }
        if wanted != self.wanted {
            self.wanted = wanted;
            self.key = None;
            self.key = wanted.and_then(|(mods, vk)| Toggle::key(mods, vk).ok());
        }
    }
    pub(crate) fn vk(&self) -> u16 {
        self.wanted.map_or(0, |(_, vk)| vk as u16)
    }
}

/// The strip's one-instance name (`desktop_extras::prompter`).
pub(crate) const STRIP: &str = "PrompterStrip";
/// Nothing holds `name`. A second start of the strip closes it, so a start of its own
/// only goes to a closed one.
pub(crate) fn closed(name: &str) -> bool {
    matches!(glass_sys::preview::single(name), Ok(Some(_)))
}

/// A script is saved for the teleprompter.
pub(crate) fn script() -> bool {
    std::env::var_os("LOCALAPPDATA").is_some_and(|dir| {
        let file = std::path::PathBuf::from(dir).join(r"GlassV2\teleprompter.txt");
        std::fs::metadata(file).is_ok_and(|m| m.len() > 0)
    })
}

#[test]
fn the_lid_hears_only_changes_and_again_when_nobody_listened() {
    let mut said = Vec::new();
    let mut lid = LidSends::default();
    let mut step = |lid: &mut LidSends, t, d, now, heard: bool| {
        lid.step(t, d, now, |w, l| {
            said.push((w, l));
            heard
        });
        std::mem::take(&mut said)
    };
    // Nothing running: nothing said.
    assert!(step(&mut lid, None, None, 0, true).is_empty());
    let run = Some((false, 60_000, 60_000));
    assert_eq!(step(&mut lid, run, None, 0, false), [(TIMER, pair(60, 60))]);
    assert_eq!(step(&mut lid, run, None, 0, true), [(TIMER, pair(60, 60))]);
    assert!(step(&mut lid, Some((false, 50_000, 60_000)), None, 10_000, true).is_empty());
    assert_eq!(
        step(&mut lid, Some((true, 50_000, 60_000)), None, 10_000, true),
        [(PAUSED, pair(50, 60))]
    );
    // One more minute.
    assert_eq!(
        step(
            &mut lid,
            Some((false, 110_000, 120_000)),
            None,
            10_000,
            true
        ),
        [(TIMER, pair(110, 120))]
    );
    assert_eq!(
        step(&mut lid, None, None, 20_000, true),
        [(ENDED + TIMER, 0)]
    );
    assert_eq!(step(&mut lid, None, Some(3), 0, true), [(DOWNLOAD, 3)]);
    assert!(step(&mut lid, None, Some(3), 29_999, true).is_empty());
    assert_eq!(step(&mut lid, None, Some(3), 30_000, true), [(DOWNLOAD, 3)]);
    assert_eq!(step(&mut lid, None, Some(4), 30_001, true), [(DOWNLOAD, 4)]);
    assert_eq!(
        step(&mut lid, None, None, 40_000, true),
        [(ENDED + DOWNLOAD, 0)]
    );
}
#[test]
fn a_refused_send_leaves_no_wake_behind() {
    let mut lid = LidSends::default();
    for then in [Some(3), Some(4), None] {
        lid.step(None, Some(3), 0, |_, _| true);
        assert!(lid.next().is_some());
        // ModePicker closed: the repeat, a new level or the end is refused.
        lid.step(None, then, 30_000, |_, _| false);
        assert_eq!(lid.next(), None);
    }
}
#[test]
fn a_call_never_closes_an_open_teleprompter() {
    let name = format!("StripTest.{}", std::process::id());
    assert!(closed(&name));
    let open = glass_sys::preview::single(&name).ok().flatten();
    assert!(open.is_some() && !closed(&name));
    drop(open);
    assert!(closed(&name));
    let strip = include_str!("../../desktop-extras/src/prompter.rs");
    assert!(strip.contains(&format!("const STRIP: &str = \"{STRIP}\";")));
}
#[test]
fn the_key_to_speak_is_off_until_chosen_and_refuses_where_others_listen() {
    for off in [None, Some("Off"), Some(""), Some("F8")] {
        assert_eq!(speak_keys(off), None);
    }
    assert_eq!(speak_keys(Some("F9")), Some((0, 0x78)));
    assert_eq!(speak_keys(Some("Ctrl+Alt+Z")), Some((3, 0x5a)));
    assert_eq!(refusal(false, false, false), None);
    assert!(refusal(true, false, false).is_some());
    assert!(refusal(false, true, false).is_some());
    assert!(refusal(false, false, true).is_some());
}
