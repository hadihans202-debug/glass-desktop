//! Weather for the island: the idle island's "Weather" (V1 NowBar `bar_idle`) and the rain alert
//! (V1 WeatherWidget -> NowBar.Rain). The first weather city's report from Open-Meteo, read every
//! 15 minutes and only while the island wants it (`bar_idle=weather` or `live_rain` on). Each read
//! runs on its own short thread, so a slow connection never holds the live worker. Only the city's
//! validated coordinates leave the PC (the same request the weather widget makes).
use super::{SKY, Signal, Weather};
use crate::widget_data::{keep_sky, unix_now};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Open-Meteo's 15-minute slot at time T holds the rain of the 15 minutes before T; 0.1 mm is the
/// least that counts as rain. Minutes until rain starts within the hour, or None (none coming, or
/// it is raining already). V1 `Weather.RainIn`.
pub fn rain_in(now_mm: f64, now: i64, slots: &[i64], mm: &[f64]) -> Option<u32> {
    if now_mm >= 0.1 {
        return None;
    }
    for (&slot, &rain) in slots.iter().zip(mm) {
        let from = slot - 900;
        if slot <= now {
            continue;
        }
        if from > now + 3600 {
            break;
        }
        if rain >= 0.1 {
            return Some(((from - now).max(0) as f64 / 60.).round() as u32);
        }
    }
    None
}
/// V1 `Weather.RainLine`.
pub fn rain_line(minutes: u32) -> String {
    if minutes < 5 {
        "Rain starting in a few minutes".into()
    } else {
        format!("Rain starting in ~{} min", (minutes + 2) / 5 * 5)
    }
}
/// The weather word for a WMO code (as the weather widget).
pub fn describe(code: i32) -> &'static str {
    crate::widget_data::weather_condition(code)
}

/// One report: (temperature, code, rain now in mm, minutes until rain).
fn parse(body: &str, now: i64) -> Option<(i32, i32, f64, Option<u32>)> {
    let j = serde_json::from_str::<serde_json::Value>(body).ok()?;
    let current = &j["current"];
    let temp = current["temperature_2m"].as_f64()?;
    let code = current["weather_code"].as_f64()?;
    let wet = current["precipitation"].as_f64().unwrap_or_default();
    let m = &j["minutely_15"];
    let slots: Vec<i64> = m["time"]
        .as_array()
        .map(|a| a.iter().filter_map(serde_json::Value::as_i64).collect())
        .unwrap_or_default();
    let mm: Vec<f64> = m["precipitation"]
        .as_array()
        .map(|a| a.iter().map(|v| v.as_f64().unwrap_or_default()).collect())
        .unwrap_or_default();
    (-90.0..=70.0).contains(&temp).then_some(())?;
    Some((
        temp.round() as i32,
        code as i32,
        wet,
        rain_in(wet, now, &slots, &mm),
    ))
}
fn path(settings: &str) -> Option<String> {
    let get = |key: &str| {
        settings
            .lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim())
    };
    let lat = get("weather_lat")?.parse::<f64>().ok()?;
    let lon = get("weather_lon")?.parse::<f64>().ok()?;
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    Some(format!(
        "/v1/forecast?latitude={lat:.2}&longitude={lon:.2}&current=temperature_2m,weather_code,precipitation&minutely_15=precipitation&forecast_minutely_15=8&timezone=auto&timeformat=unixtime"
    ))
}
/// The island wants weather: Middle island "Weather", the rain alert on (V1 default on), rain
/// and snow on the desktop, or fog on the panels (both default on).
fn wanted(settings: &str) -> bool {
    let get = |key: &str| {
        settings
            .lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim().to_ascii_lowercase())
    };
    let on = |key: &str| !matches!(get(key).as_deref(), Some("0" | "off" | "false"));
    get("bar_idle").is_some_and(|v| v == "weather")
        || ["live_rain", "window_weather", "glass_fog"]
            .map(on)
            .contains(&true)
}

/// Read results land here; the worker takes them on its SKY bit.
type Slot = Arc<Mutex<Option<Option<(i32, i32, f64, Option<u32>)>>>>;
pub(super) struct Sky {
    signal: Arc<Signal>,
    next: Instant,
    slot: Slot,
    /// The current rain spell was told (V1 `rainTold`); a new spell gets a new number.
    told: bool,
    spell: u32,
}
impl Sky {
    pub(super) fn new(signal: Arc<Signal>) -> Self {
        Self {
            signal,
            // A moment after start: the island's other sources come first.
            next: Instant::now() + Duration::from_secs(20),
            slot: Arc::default(),
            told: false,
            spell: 0,
        }
    }
    pub(super) fn due(&self) -> Option<Instant> {
        Some(self.next)
    }
    /// Start a read when one is due (on its own thread); `None` while nothing is wanted.
    pub(super) fn poll(&mut self, now: Instant) {
        if now < self.next {
            return;
        }
        let settings = crate::settings_text();
        let Some(path) = path(&settings).filter(|_| wanted(&settings)) else {
            // Turned on in Settings later: seen within two minutes.
            self.next = now + Duration::from_secs(120);
            if let Ok(mut s) = self.slot.lock() {
                *s = Some(None);
            }
            self.signal.mark(SKY);
            return;
        };
        self.next = now + Duration::from_secs(900);
        let (slot, signal) = (self.slot.clone(), self.signal.clone());
        let _ = std::thread::Builder::new()
            .name("glass-sky".into())
            .spawn(move || {
                let now = unix_now();
                let report = crate::agenda::https_get("api.open-meteo.com", &path)
                    .and_then(|body| parse(&body, now));
                // A failed read keeps the last report (the island keeps what it shows).
                if let Some(r) = report
                    && let Ok(mut s) = slot.lock()
                {
                    keep_sky(r.1, r.2, now, r.0);
                    *s = Some(Some(r));
                    signal.mark(SKY);
                }
            });
    }
    /// The newest read, if one came in: Some(None) when weather is off.
    pub(super) fn take(&mut self) -> Option<Option<Weather>> {
        let read = self.slot.lock().ok()?.take()?;
        Some(read.map(|(temp, code, wet, rain)| {
            match rain {
                Some(_) if !self.told => {
                    self.told = true;
                    self.spell = self.spell.wrapping_add(1);
                }
                None if wet < 0.1 => self.told = false,
                _ => {}
            }
            Weather {
                temp,
                code,
                rain: rain.map(|m| (self.spell, m)),
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// V1's own check: 10:00 .. 11:45 in 15-minute slots, now 10:07.
    #[test]
    fn rain_alert_like_v1() {
        let t0 = 1_000_000_000i64;
        let slots: Vec<i64> = (0..8).map(|i| t0 + 900 * i).collect();
        let now = t0 + 7 * 60;
        let at = |wet: f64, mm: [f64; 8]| rain_in(wet, now, &slots, &mm);
        assert_eq!(at(0., [0., 0., 0., 0.4, 0., 0., 0., 0.]), Some(23));
        assert_eq!(at(0.5, [0., 0., 0., 0.4, 0., 0., 0., 0.]), None);
        assert_eq!(at(0., [0., 0., 0., 0., 0., 0., 0.3, 0.]), None);
        assert_eq!(at(0., [0.05, 0., 0.09, 0., 0., 0., 0., 0.]), None);
        assert_eq!(at(0., [0.3, 0., 0., 0., 0., 0., 0., 0.]), None);
        assert_eq!(at(0., [0., 0.2, 0., 0., 0., 0., 0., 0.]), Some(0));
        assert_eq!(rain_line(23), "Rain starting in ~25 min");
        assert_eq!(rain_line(0), "Rain starting in a few minutes");
    }
    #[test]
    fn report_and_spells() {
        let body = r#"{"current":{"temperature_2m":11.6,"weather_code":3,"precipitation":0},
            "minutely_15":{"time":[900,1800,2700],"precipitation":[0,0.3,0]}}"#;
        assert_eq!(parse(body, 600), Some((12, 3, 0., Some(5))));
        assert!(parse("{}", 0).is_none());
        let mut sky = Sky::new(Signal::new().expect("event"));
        let mut put = |r| {
            *sky.slot.lock().expect("slot") = Some(Some(r));
            sky.take().flatten().and_then(|w| w.rain)
        };
        // Told once per spell; a dry report ends it, the next one is a new spell.
        assert_eq!(put((10, 3, 0., Some(20))), Some((1, 20)));
        assert_eq!(put((10, 3, 0., Some(5))), Some((1, 5)));
        assert_eq!(put((10, 61, 0.8, None)), None);
        assert_eq!(put((10, 61, 0., Some(10))), Some((1, 10)));
        assert_eq!(put((10, 3, 0., None)), None);
        assert_eq!(put((10, 3, 0., Some(30))), Some((2, 30)));
    }
    #[test]
    fn only_validated_coordinates_and_only_when_wanted() {
        assert!(path("weather_lat=52.52\nweather_lon=13.4").is_some());
        assert!(path("weather_lat=952\nweather_lon=13.4").is_none());
        assert!(path("weather_lat=x&y\nweather_lon=1").is_none());
        assert!(wanted(""));
        assert!(
            wanted("live_rain=0"),
            "rain on the desktop is on by default"
        );
        assert!(wanted("window_weather=0"));
        assert!(wanted("live_rain=0\nwindow_weather=0"), "fog on the panels");
        let none = "live_rain=0\nwindow_weather=0\nglass_fog=0";
        assert!(!wanted(none));
        assert!(wanted(&format!("{none}\nbar_idle=weather")));
    }
}
