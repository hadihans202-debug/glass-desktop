//! Glass's own soft sounds, made here (no sound files), and [`call_now`]. Only for a result, at
//! the moment the thing happened. Silent in a game, a call or while presenting, except the timer.
//! They follow Windows' "System sounds" volume.
use std::{
    sync::{Mutex, OnceLock, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{Foundation::ERROR_SUCCESS, Media::Audio::*, System::Registry::*},
    core::{PCWSTR, PWSTR},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    TimerDone,
    DownloadDone,
    FileDrop,
    ToggleOn,
    ToggleOff,
    Error,
}
const RATE: u32 = 48_000;
/// (start s, length s, from Hz, to Hz) per note, and the whole sound's peak.
fn notes(sound: Sound) -> (&'static [(f32, f32, f32, f32)], f32) {
    // -20 dB, the timer -12 dB.
    const SOFT: f32 = 0.1;
    match sound {
        Sound::TimerDone => (
            &[
                (0., 0.6, 523.25, 523.25),
                (0.3, 0.6, 659.25, 659.25),
                (0.6, 0.6, 783.99, 783.99),
            ],
            0.25,
        ),
        Sound::DownloadDone => (
            &[(0., 0.2, 783.99, 783.99), (0.12, 0.23, 1046.5, 1046.5)],
            SOFT,
        ),
        Sound::FileDrop => (&[(0., 0.09, 220., 160.)], SOFT),
        Sound::ToggleOn => (&[(0., 0.05, 1200., 1600.)], SOFT),
        Sound::ToggleOff => (&[(0., 0.05, 1600., 1200.)], SOFT),
        Sound::Error => (
            &[(0., 0.13, 329.63, 329.63), (0.11, 0.14, 261.63, 261.63)],
            SOFT,
        ),
    }
}
/// A 16-bit mono WAV in memory: each note is two sine partials with a 4 ms fade in and a long
/// soft fade out, so nothing clicks.
pub fn wave(sound: Sound) -> Vec<u8> {
    let (notes, peak) = notes(sound);
    let end = notes.iter().map(|n| n.0 + n.1).fold(0.0f32, f32::max);
    let mut mix = vec![0.0f32; (end * RATE as f32) as usize];
    for &(start, length, from, to) in notes {
        let first = (start * RATE as f32) as usize;
        let count = (length * RATE as f32) as usize;
        let mut phase = 0.0f32;
        for i in 0..count.min(mix.len().saturating_sub(first)) {
            let along = i as f32 / (count - 1).max(1) as f32;
            phase += std::f32::consts::TAU * (from + (to - from) * along) / RATE as f32;
            let fade_in = (i as f32 / (0.004 * RATE as f32)).min(1.);
            let fade_out = (1. - along) * (1. - along);
            mix[first + i] += (phase.sin() + 0.25 * (2. * phase).sin()) * fade_in * fade_out;
        }
    }
    let loudest = mix.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    let data = mix.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    for v in mix {
        out.extend(((v / loudest * peak * f32::from(i16::MAX)) as i16).to_le_bytes());
    }
    out
}

fn setting_on(settings: &str) -> bool {
    !settings
        .lines()
        .filter_map(|l| l.split_once('='))
        .any(|(k, v)| {
            k.trim().eq_ignore_ascii_case("glass_sounds")
                && matches!(v.trim(), "0" | "off" | "false")
        })
}
/// The "Glass sounds" switch (on unless turned off). Off: the timer keeps Windows' alarm.
pub fn enabled() -> bool {
    setting_on(&crate::settings_text())
}
/// At most one sound per 120 ms.
const PACE: Duration = Duration::from_millis(120);
fn paced(last: &mut Option<Instant>, now: Instant) -> bool {
    if last.is_some_and(|at| now.saturating_duration_since(at) < PACE) {
        return false;
    }
    *last = Some(now);
    true
}
/// The presenting file's own rule (presenter.rs): "word since", for at most 4 hours. Read here
/// because only the bar's process keeps the live value.
fn presenting(file: &str, now: i64) -> bool {
    file.trim().split_once(' ').is_some_and(|(word, since)| {
        matches!(word, "manual" | "auto")
            && since
                .parse::<i64>()
                .is_ok_and(|s| (0..4 * 3600).contains(&now.saturating_sub(s)))
    })
}
/// Not now: a game, a call, or he is presenting.
fn quiet() -> bool {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    crate::desktop::game_holds_screen()
        || call_now()
        || std::env::var_os("LOCALAPPDATA")
            .map(|d| std::path::PathBuf::from(d).join(r"GlassV2\presenting"))
            .and_then(|p| std::fs::read_to_string(p).ok())
            .is_some_and(|t| presenting(&t, now))
}
/// The one decision: the switch, then the quiet rule (never for the timer), then the sound.
fn play_with(sound: Sound, on: bool, quiet: impl Fn() -> bool, player: impl FnOnce(Sound)) {
    if on && (sound == Sound::TimerDone || !quiet()) {
        player(sound);
    }
}
/// Plays `sound` if the switch is on and nothing speaks against it. Returns at once.
pub fn play(sound: Sound) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    // Tests make no sound.
    if cfg!(test)
        || !enabled()
        || !paced(
            &mut LAST.lock().unwrap_or_else(PoisonError::into_inner),
            Instant::now(),
        )
    {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("glass-sound".into())
        .spawn(move || play_with(sound, true, quiet, send));
}
fn send(sound: Sound) {
    // Built once and kept: Windows reads the memory while it plays.
    static WAVES: [OnceLock<Vec<u8>>; 6] = [const { OnceLock::new() }; 6];
    let wave = WAVES[sound as usize].get_or_init(|| wave(sound));
    let tick = matches!(sound, Sound::ToggleOn | Sound::ToggleOff);
    let mut flags = SND_MEMORY | SND_ASYNC | SND_SYSTEM | SND_NODEFAULT;
    // A tick never cuts a timer off.
    if tick {
        flags |= SND_NOSTOP;
    }
    // SAFETY: a whole WAV image that lives for the life of the process.
    let _ = unsafe { PlaySoundW(PCWSTR(wave.as_ptr().cast()), None, flags) };
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: opened here, closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
fn open(parent: HKEY, path: &[u16]) -> Option<Key> {
    let mut key = HKEY::default();
    // SAFETY: a NUL-ended path and a local out handle.
    unsafe { RegOpenKeyExW(parent, PCWSTR(path.as_ptr()), None, KEY_READ, &mut key) }
        .ok()
        .ok()?;
    Some(Key(key))
}
fn qword(key: &Key, name: &str) -> Option<u64> {
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let (mut value, mut size) = (0u64, 8u32);
    // SAFETY: one typed QWORD into a local of that size.
    unsafe {
        RegGetValueW(
            key.0,
            None,
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_QWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    }
    .is_ok()
    .then_some(value)
}
/// A subkey that records a use still going on (started, not stopped).
fn any_open(key: &Key) -> bool {
    (0..512)
        .map_while(|i| {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            // SAFETY: a bounded name buffer; the key is open.
            let found = unsafe {
                RegEnumKeyExW(
                    key.0,
                    i,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            (found == ERROR_SUCCESS).then_some(name)
        })
        .any(|name| {
            open(key.0, &name).is_some_and(|sub| {
                qword(&sub, "LastUsedTimeStart").is_some_and(|start| start != 0)
                    && qword(&sub, "LastUsedTimeStop") == Some(0)
            })
        })
}
/// An app has the microphone or camera open now (a call or a screen share), from Windows'
/// privacy records. No app names leave here.
pub fn call_now() -> bool {
    const STORE: &str =
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
    ["microphone", "webcam"].iter().any(|device| {
        ["", r"\NonPackaged"].iter().any(|part| {
            let path: Vec<u16> = format!(r"{STORE}\{device}{part}")
                .encode_utf16()
                .chain([0])
                .collect();
            open(HKEY_CURRENT_USER, &path).is_some_and(|key| any_open(&key))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const ALL: [Sound; 6] = [
        Sound::TimerDone,
        Sound::DownloadDone,
        Sound::FileDrop,
        Sound::ToggleOn,
        Sound::ToggleOff,
        Sound::Error,
    ];
    #[test]
    fn each_wave_is_quiet_clickless_and_short() {
        let wanted = [
            (1.2, 0.25),
            (0.35, 0.1),
            (0.09, 0.1),
            (0.05, 0.1),
            (0.05, 0.1),
            (0.25, 0.1),
        ];
        for (sound, (seconds, limit)) in ALL.into_iter().zip(wanted) {
            let w = wave(sound);
            assert_eq!((&w[..4], &w[8..16]), (&b"RIFF"[..], &b"WAVEfmt "[..]));
            let data = u32::from_le_bytes([w[40], w[41], w[42], w[43]]) as usize;
            assert_eq!(data + 44, w.len());
            let samples: Vec<i32> = w[44..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| i32::from(i16::from_le_bytes(*c)))
                .collect();
            let length = samples.len() as f32 / RATE as f32;
            assert!((length - seconds).abs() < 0.01, "{sound:?} {length}");
            let peak = samples.iter().map(|v| v.abs()).max().unwrap_or(0) as f32 / 32767.;
            assert!(
                peak <= limit + 0.001 && peak > limit * 0.9,
                "{sound:?} {peak}"
            );
            assert!(samples[0].abs() < 40 && samples[samples.len() - 1].abs() < 40);
        }
    }
    #[test]
    fn the_switch_the_quiet_rule_and_the_pace() {
        assert!(setting_on("") && setting_on("glass_sounds=1"));
        assert!(!setting_on("glass_sounds=0") && !setting_on("glass_sounds=off"));
        let heard = |sound, on, quiet: bool| {
            let mut got = false;
            play_with(sound, on, || quiet, |_| got = true);
            got
        };
        assert!(heard(Sound::Error, true, false));
        assert!(!heard(Sound::Error, false, false), "switch off");
        assert!(!heard(Sound::ToggleOn, true, true), "game or call");
        assert!(heard(Sound::TimerDone, true, true), "the timer still rings");
        let (t, mut last) = (Instant::now(), None);
        assert!(paced(&mut last, t));
        assert!(!paced(&mut last, t + Duration::from_millis(119)));
        assert!(paced(&mut last, t + Duration::from_millis(120)));
        assert!(presenting("manual 100", 200) && presenting("auto 100", 100));
        assert!(!presenting("manual 100", 100 + 4 * 3600) && !presenting("off", 100));
        // Tests make no sound, and the records are only read.
        play(Sound::TimerDone);
        let _ = call_now();
    }
}
