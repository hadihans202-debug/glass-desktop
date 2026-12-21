//! Match ModePicker's per-user accent format. Leave title bar preferences alone.
//! Never write a missing value, and yield to Windows or ModePicker if either
//! changes the palette while Velvet owns it.
use std::{
    fs,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{LPARAM, WPARAM},
        System::Registry::{
            HKEY_CURRENT_USER, REG_BINARY, REG_DWORD, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD,
            RegGetValueW, RegSetKeyValueW,
        },
        UI::WindowsAndMessaging::{
            HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
        },
    },
    core::{PCWSTR, w},
};
const EXPLORER: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent");
const DWM: PCWSTR = w!(r"Software\Microsoft\Windows\DWM");
type Palette = [u8; 48];
const FIELDS: [(PCWSTR, PCWSTR, usize, usize); 5] = [
    (EXPLORER, w!("AccentPalette"), 0, 32),
    (EXPLORER, w!("AccentColorMenu"), 32, 36),
    (EXPLORER, w!("StartColorMenu"), 36, 40),
    (DWM, w!("AccentColor"), 40, 44),
    (DWM, w!("ColorizationColor"), 44, 48),
];
fn palette(rgb: [u8; 3]) -> Palette {
    let mut p = [0; 48];
    for (row, f) in p[..32]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip([0.55_f32, 0.35, 0.15, 0., -0.25, -0.45, -0.65, -0.8])
    {
        let target = if f > 0. { 255. } else { 0. };
        row[..3].copy_from_slice(
            &rgb.map(|c| (c as f32 + (target - c as f32) * f.abs()).round() as u8),
        );
    }
    let [r, g, b] = rgb;
    p[32..36].copy_from_slice(&[r, g, b, 255]);
    p.copy_within(16..19, 36);
    p[39] = 255;
    p[40..44].copy_from_slice(&[r, g, b, 255]);
    p[44..].copy_from_slice(&[b, g, r, 196]);
    p
}
fn read() -> Option<Palette> {
    let mut p = [0; 48];
    for (key, name, i, j) in FIELDS {
        let mut n = (j - i) as u32;
        let kind = if i == 0 {
            RRF_RT_REG_BINARY
        } else {
            RRF_RT_REG_DWORD
        };
        // SAFETY: the output slice has exactly n writable bytes, names are static.
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key,
                name,
                kind,
                None,
                Some(p[i..j].as_mut_ptr().cast()),
                Some(&mut n),
            )
        }
        .ok()
        .ok()?;
        if n as usize != j - i {
            return None;
        }
    }
    Some(p)
}
fn write(field: usize, p: &Palette) -> bool {
    if cfg!(test) {
        return false;
    }
    let (key, name, i, j) = FIELDS[field];
    let kind = if i == 0 { REG_BINARY } else { REG_DWORD };
    // SAFETY: field bounds are constants and the input stays live until return.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            kind.0,
            Some(p[i..j].as_ptr().cast()),
            (j - i) as u32,
        )
    }
    .is_ok()
}
fn apply(before: &Palette, next: &Palette) -> bool {
    let mut expected = *before;
    for (idx, &(_, _, i, j)) in FIELDS.iter().enumerate() {
        if read() != Some(expected) || !write(idx, next) {
            // Only undo our own completed fields, never a manual edit.
            for (prior, &(_, _, a, b)) in FIELDS[..idx].iter().enumerate().rev() {
                if read().is_some_and(|p| p[a..b] == next[a..b]) {
                    write(prior, before);
                }
            }
            return false;
        }
        expected[i..j].copy_from_slice(&next[i..j]);
    }
    if read() != Some(*next) {
        return false;
    }
    let _ = std::thread::Builder::new().spawn(|| {
        // SAFETY: broadcast uses a static UTF-16 name and bounded per-window timeout.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(w!("ImmersiveColorSet").as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                250,
                None,
            );
        }
    });
    true
}

#[derive(Default)]
pub(super) struct Accent {
    owned: Option<(Palette, Palette)>,
    checked: Option<Instant>,
    suspended: bool,
    recovered: bool,
}
fn target(
    current: Palette,
    owned: Option<(Palette, Palette)>,
    rgb: Option<[u8; 3]>,
) -> Option<Palette> {
    if owned.is_some_and(|(_, last)| last != current) {
        return None;
    }
    Some(
        rgb.map(palette)
            .unwrap_or_else(|| owned.map_or(current, |(prior, _)| prior)),
    )
}
impl Accent {
    pub(super) fn tick(&mut self, rgb: Option<[u8; 3]>) {
        if cfg!(test) {
            return;
        }
        if rgb.is_none() {
            self.suspended = false;
            self.checked = None;
        }
        if self.suspended
            || self
                .checked
                .is_some_and(|at| at.elapsed() < Duration::from_secs(300))
        {
            return;
        }
        if self.recovered && self.owned.is_none() && rgb.is_none() {
            return;
        }
        let Some(dir) = glass_core::settings_dir() else {
            return;
        };
        let path = dir.join("velvet-accent.bin");
        if !self.recovered {
            self.recovered = true;
            if let Ok(mut file) = fs::File::open(&path) {
                use std::io::Read;
                let mut before = [0; 48];
                let mut after = [0; 48];
                if file.metadata().is_ok_and(|m| m.len() == 96)
                    && file.read_exact(&mut before).is_ok()
                    && file.read_exact(&mut after).is_ok()
                    && after == palette([after[12], after[13], after[14]])
                {
                    self.owned = Some((before, after));
                }
            }
        }
        self.checked = rgb.map(|_| Instant::now());
        if self.owned.is_none() && rgb.is_none() {
            return;
        }
        let Some(current) = read() else { return };
        let Some(next) = target(current, self.owned, rgb) else {
            self.owned = None;
            self.suspended = rgb.is_some();
            let _ = fs::remove_file(path);
            return;
        };
        let original = self.owned.map_or(current, |(before, _)| before);
        if next != current {
            if rgb.is_some() {
                let temp = path.with_extension(format!("{}.tmp", std::process::id()));
                // Leave any stale temp file untouched. A failed backup never
                // authorizes a palette change.
                use std::io::Write;
                let Ok(mut file) = fs::File::create_new(&temp) else {
                    return;
                };
                let saved = file
                    .write_all(&original)
                    .and_then(|()| file.write_all(&next))
                    .and_then(|()| file.sync_all());
                drop(file);
                if saved.and_then(|()| fs::rename(&temp, &path)).is_err() {
                    let _ = fs::remove_file(temp);
                    return;
                }
            }
            if !apply(&current, &next) {
                return;
            }
        }
        if rgb.is_none() {
            self.owned = None;
            let _ = fs::remove_file(path);
        } else {
            self.owned = Some((original, next));
        }
    }
}
impl Drop for Accent {
    fn drop(&mut self) {
        if self.owned.is_some() {
            self.tick(None)
        }
    }
}
#[test]
fn restore_only_when_windows_still_has_our_accent() {
    let a = palette([10, 50, 90]);
    let b = palette([30, 120, 200]);
    let manual = palette([45, 30, 190]);
    assert_eq!(&b[32..36], &[30, 120, 200, 255]);
    assert_eq!(&b[44..], &[200, 120, 30, 196]);
    let state = Some((a, b));
    assert_eq!(target(b, state, None), Some(a));
    assert_eq!(target(manual, state, None), None);
    assert_eq!(target(manual, state, Some([30, 120, 200])), None);
    assert_eq!(target(a, None, Some([30, 120, 200])), Some(b));
}
#[test]
#[ignore = "requires a Windows user with a complete accent palette"]
fn live_accent_read_only() {
    assert!(read().is_some());
}
