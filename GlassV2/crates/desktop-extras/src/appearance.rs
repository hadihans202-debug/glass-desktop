//! Settings > Appearance (V1 Appearance.cs): Light, Dark or Auto. Auto is light from sunrise to
//! sunset at the weather city (worked out here, no internet), dark otherwise, and on battery it
//! stays dark unless "Auto appearance on battery" is on (OLED). Glass V2's surfaces read the theme
//! from Windows, so this sets Windows' own app and system modes and tells open apps.
//! Driven once a second by the shell's corners part (cli.rs `shell_corners`); never in a game.
use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    System::Registry::{
        HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW,
    },
    UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    },
};
use windows::core::{HSTRING, PCWSTR, w};

const PERSONALIZE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");

/// Light wanted right now? `sun`: between sunrise and sunset.
pub fn wanted(mode: &str, sun: bool, plugged: bool, on_battery: bool) -> bool {
    match mode {
        "light" => true,
        "auto" => sun && (plugged || on_battery),
        _ => false,
    }
}

/// What to write to Windows (`Some(light)`), if anything. Glass acts only when what it wants
/// changes (`last`: the previous answer in this run), so a theme switched by hand in Windows
/// stays until the next sunrise, sunset, plug or Settings change. Dark that Glass never made
/// light (`made_light` false) leaves Windows alone, as V1's default did.
pub fn decide(
    want: bool,
    mode: &str,
    last: Option<bool>,
    windows_light: bool,
    made_light: bool,
) -> Option<bool> {
    if !matches!(mode, "light" | "auto") && !made_light {
        return None;
    }
    if last == Some(want) {
        return None;
    }
    (windows_light != want).then_some(want)
}

/// Between sunrise and sunset at `lat`/`lon` for a UTC moment (Unix seconds): the standard
/// almanac formula (V1 Appearance.Sun), good to a few minutes. Works in UTC, so no time zone.
pub fn daylight(unix: i64, lat: f64, lon: f64) -> bool {
    let day = unix.div_euclid(86_400);
    let now = unix.rem_euclid(86_400) as f64 / 3600.;
    let doy = day_of_year(day);
    match (event(doy, lat, lon, true), event(doy, lat, lon, false)) {
        (Sun::At(rise), Sun::At(set)) => {
            let wrap = |v: f64| v.rem_euclid(24.);
            wrap(now - rise) < wrap(set - rise)
        }
        (Sun::Never, _) | (_, Sun::Never) => false,
        _ => true,
    }
}
pub(crate) enum Sun {
    At(f64),
    /// Polar night: the sun never rises.
    Never,
    /// Midnight sun: it never sets.
    Always,
}
/// Day of the year (1-366) of a day counted from 1970-01-01 (H. Hinnant's civil algorithm).
pub(crate) fn day_of_year(days: i64) -> f64 {
    let z = days + 719_468;
    let doe = z - z.div_euclid(146_097) * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy_mar = doe - (365 * yoe + yoe / 4 - yoe / 100);
    // Counted from 1 March; turn it into from 1 January.
    let leap = {
        let mp = (5 * doy_mar + 2) / 153;
        let y = yoe + z.div_euclid(146_097) * 400 + i64::from(mp >= 10);
        y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
    };
    let jan1 = if doy_mar >= 306 {
        306
    } else {
        -(59 + i64::from(leap))
    };
    (doy_mar - jan1 + 1) as f64
}
/// Sunrise or sunset in UTC hours.
pub(crate) fn event(doy: f64, lat: f64, lon: f64, rising: bool) -> Sun {
    let rad = std::f64::consts::PI / 180.;
    let lng_hour = lon / 15.;
    let t = doy + ((if rising { 6. } else { 18. }) - lng_hour) / 24.;
    let m = 0.9856 * t - 3.289;
    let l = (m + 1.916 * (m * rad).sin() + 0.020 * (2. * m * rad).sin() + 282.634).rem_euclid(360.);
    let mut ra = ((0.91764 * (l * rad).tan()).atan() / rad).rem_euclid(360.);
    ra = (ra + (l / 90.).floor() * 90. - (ra / 90.).floor() * 90.) / 15.;
    let sin_dec = 0.39782 * (l * rad).sin();
    let cos_dec = sin_dec.asin().cos();
    let cos_h =
        ((90.833 * rad).cos() - sin_dec * (lat * rad).sin()) / (cos_dec * (lat * rad).cos());
    if cos_h > 1. {
        return Sun::Never;
    }
    if cos_h < -1. {
        return Sun::Always;
    }
    let h = if rising {
        360. - cos_h.acos() / rad
    } else {
        cos_h.acos() / rad
    } / 15.;
    Sun::At((h + ra - 0.06571 * t - 6.622 - lng_hour).rem_euclid(24.))
}

fn read_light(name: PCWSTR) -> Option<bool> {
    let mut v = 0u32;
    let mut size = 4u32;
    // SAFETY: reads one DWORD into a local of the stated size.
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PERSONALIZE,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut v).cast()),
            Some(&mut size),
        )
    }
    .is_ok();
    ok.then_some(v != 0)
}
/// Either of Windows' two modes light.
pub fn windows_light() -> bool {
    read_light(w!("AppsUseLightTheme")) == Some(true)
        || read_light(w!("SystemUsesLightTheme")) == Some(true)
}
/// Windows' app and system modes, then tell open apps (off this thread: a slow app can hold it).
pub fn set_windows(light: bool) -> bool {
    let v = u32::from(light);
    let write = |name: PCWSTR| {
        // SAFETY: writes one DWORD from a local of the stated size.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PERSONALIZE,
                name,
                REG_DWORD.0,
                Some((&raw const v).cast()),
                4,
            )
        }
        .is_ok()
    };
    let ok = write(w!("AppsUseLightTheme")) & write(w!("SystemUsesLightTheme"));
    let ok = ok
        && read_light(w!("AppsUseLightTheme")) == Some(light)
        && read_light(w!("SystemUsesLightTheme")) == Some(light);
    std::thread::spawn(|| {
        let area = HSTRING::from("ImmersiveColorSet");
        // SAFETY: broadcast with a NUL-terminated string that outlives the call.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(area.as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                3000,
                None,
            );
        }
    });
    ok
}

/// From sunset to sunrise at the weather city (`weather`: its latitude and longitude). With no
/// city, the island's own rule: 19:00 to 06:00 on the clock here.
pub(crate) fn night(unix: i64, hour: u16, weather: Option<(f64, f64)>) -> bool {
    match weather {
        Some((lat, lon)) => !daylight(unix, lat, lon),
        None => !(6..19).contains(&hour),
    }
}
/// [`night`] for this moment.
pub(crate) fn night_now(s: &glass_core::Settings) -> bool {
    let has = |k: &str| s.get(k).is_some_and(|v| v.parse::<f64>().is_ok());
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let place = (has("weather_lat") && has("weather_lon")).then(|| city(s));
    night(unix, glass_sys::preview::time().wHour, place)
}
#[test]
fn night_with_and_without_a_city() {
    // 2026-03-20 00:00 UTC; London.
    let midnight = 1_773_964_800;
    let london = Some((51.5, 0.));
    assert!(night(midnight, 12, london) && !night(midnight + 12 * 3600, 2, london));
    assert_eq!(
        [2, 6, 18, 19].map(|h| night(midnight, h, None)),
        [true, false, false, true]
    );
    // Polar day and night: the sun never sets, or never rises.
    let june = 1_781_913_600;
    assert!(!night(june, 0, Some((80., 0.))) && night(midnight - 90 * 86_400, 12, Some((80., 0.))));
}
pub(crate) fn city(s: &glass_core::Settings) -> (f64, f64) {
    let num = |k: &str, def: f64, max: f64| {
        s.get(k)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.abs() <= max)
            .unwrap_or(def)
    };
    (num("weather_lat", 51.48, 90.), num("weather_lon", 0., 180.))
}
/// The shell's state between ticks.
#[derive(Default)]
pub struct Appearance {
    last: Option<bool>,
    retries: u8,
    reply: Option<std::sync::mpsc::Sender<bool>>,
}
impl Appearance {
    /// One check. `game`: a game holds the screen (switching would make it redraw: retried after).
    pub fn tick(&mut self, s: &mut glass_core::Settings, plugged: bool, game: bool, sync: bool) {
        if game {
            return;
        }
        let on = |v: Option<&str>| matches!(v, Some("1" | "true" | "on"));
        let (lat, lon) = city(s);
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let mode = if sync {
            "auto"
        } else {
            s.get("appearance").unwrap_or("dark")
        }
        .to_owned();
        let want = wanted(
            &mode,
            daylight(unix, lat, lon),
            plugged,
            sync || on(s.get("appearance_battery")),
        );
        let made_light = on(s.get("appearance_light"));
        let explicit = glass_sys::controls::system::take_appearance(&mode);
        if explicit.is_some() || self.last != Some(want) {
            self.reply = explicit;
            self.retries = 0;
        }
        let write = if self.reply.is_some() || self.retries > 0 {
            // Reapply both app and shell settings even if just one is out of sync.
            Some(want)
        } else {
            decide(want, &mode, self.last, windows_light(), made_light)
        };
        self.last = Some(want);
        if let Some(light) = write {
            if s.get("orig_apps_light").is_none() {
                // Remembered once, for undoing by hand (V1).
                let _ = s.set("orig_apps_light", if windows_light() { "1" } else { "0" });
            }
            if set_windows(light) {
                if let Some(reply) = self.reply.take() {
                    let _ = reply.send(true);
                }
                self.retries = 0;
                let _ = s.set("appearance_light", if light { "1" } else { "0" });
            } else {
                self.retries = match self.retries {
                    0 => 2,
                    2 => 1,
                    _ => 0,
                };
                if self.retries == 0 {
                    self.reply = None;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // 2026-12-03 00:00 UTC.
    const DEC3: i64 = 1_796_256_000;
    #[test]
    fn greenwich_sun_on_3_december() {
        // V1's self-check: sunrise ~07:50, sunset ~15:54 UTC.
        let at = |h: i64, m: i64| daylight(DEC3 + h * 3600 + m * 60, 51.48, 0.);
        assert!(!at(7, 35) && at(8, 5) && at(12, 0) && at(15, 40) && !at(16, 10) && !at(23, 0));
        assert_eq!(day_of_year(DEC3 / 86_400), 337.);
        assert_eq!(day_of_year(0), 1.);
        // 2024-12-31 is day 366 of a leap year.
        assert_eq!(day_of_year(20_088), 366.);
    }
    #[test]
    fn sunset_past_utc_midnight_and_poles() {
        // Los Angeles in December: sunset ~00:45 UTC, so 23:00 UTC is still day.
        let la = |h: i64| daylight(DEC3 + h * 3600, 34.05, -118.24);
        assert!(la(23) && la(20) && !la(5) && !la(12));
        // Polar night and midnight sun.
        assert!(!daylight(DEC3 + 12 * 3600, 78., 15.));
        assert!(daylight(DEC3 + 12 * 3600, -78., 15.));
    }
    #[test]
    fn rules() {
        assert!(wanted("auto", true, true, false) && !wanted("auto", true, false, false));
        assert!(wanted("auto", true, false, true) && !wanted("auto", false, true, true));
        assert!(wanted("light", false, false, false) && !wanted("dark", true, true, true));
        // Dark that Glass never made light: Windows is left alone.
        assert_eq!(decide(false, "dark", None, true, false), None);
        // Dark after Glass made it light: back to dark, once.
        assert_eq!(decide(false, "dark", None, true, true), Some(false));
        // First check of a run, and a change of what Glass wants, write only if Windows differs.
        assert_eq!(decide(true, "auto", None, false, false), Some(true));
        assert_eq!(decide(true, "auto", None, true, false), None);
        assert_eq!(decide(false, "auto", Some(true), true, true), Some(false));
        // Same answer as last time: a theme switched by hand in Windows stays.
        assert_eq!(decide(true, "light", Some(true), false, true), None);
    }
}
