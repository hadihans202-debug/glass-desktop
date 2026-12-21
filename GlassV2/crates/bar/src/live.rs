//! Map event-driven system data to pure bar state.
use crate::*;
use glass_sys::{
    pilot::{Playback, State},
    pilot_data::{Feed, Sample},
    preview,
};
use std::time::Duration;
fn present<T>(source: &State<T>) -> Option<bool> {
    match source {
        State::Available(_) => Some(true),
        State::Offline => Some(false),
        State::Unknown => None,
    }
}
fn image(i: glass_sys::pilot_data::Image) -> Image {
    Image {
        width: i.width,
        height: i.height,
        pixels: i.pixels,
    }
}
impl From<Sample> for Data {
    fn from(sample: Sample) -> Self {
        let status = sample.status;
        let mut data = Self {
            timeline_only: sample.timeline_only && sample.toast.is_none(),
            toast: sample.toast,
            ghelper_running: sample.ghelper_running,
            mode: sample.mode,
            media_online: !matches!(status.media, State::Offline),
            app: sample.app,
            logo: sample.logo.map(image),
            media_id: sample.media_id,
            title: sample.title,
            album: sample.album,
            artist: sample.artist,
            artwork: sample.artwork.map(image),
            accent: sample.accent,
            playing: matches!(status.media, State::Available(Playback::Playing)),
            position_ms: sample.position_ms,
            age_ms: sample.age_ms,
            shuffle: sample.shuffle,
            repeat: sample.repeat,
            duration: sample.duration,
            wifi: present(&status.wifi),
            wifi_enabled: status.wifi_enabled,
            wifi_local_only: matches!(&status.wifi, State::Available(w) if !w.internet),
            bluetooth_connected: sample.bluetooth_connected
                && matches!(status.bluetooth, State::Available(())),
            bluetooth: present(&status.bluetooth),
            mic: sample.mic,
            camera: sample.camera,
            mic_muted: sample.mic_muted,
            ..Default::default()
        };
        if let State::Available(power) = status.battery {
            data.ac = power.ac == Some(true);
            data.charging = power.charging.unwrap_or(false);
            data.battery = power.percent;
            data.on_battery = power.ac != Some(true) || power.saver;
            data.remaining = power.remaining_seconds;
        }
        if let State::Available(audio) = status.audio {
            data.volume = Some(audio.percent);
            data.muted = audio.muted
        }
        data
    }
}
fn due(second: u16, ms: u16, seconds: bool) -> Duration {
    let n = if seconds { 1 } else { 60 - second.min(59) };
    Duration::from_millis(u64::from(n) * 1000 - u64::from(ms.min(999)))
}
pub fn clock(seconds: bool) -> (Time, Duration) {
    let t = preview::time();
    (
        Time {
            weekday: t.wDayOfWeek,
            day: t.wDay,
            month: t.wMonth,
            year: t.wYear,
            hour: t.wHour,
            minute: t.wMinute,
            second: t.wSecond,
        },
        due(t.wSecond, t.wMilliseconds, seconds),
    )
}
pub struct Sources {
    pub watch: preview::Watch,
    pub(crate) status: Feed,
    fullscreen: glass_sys::desktop::Fullscreen,
    events: glass_sys::desktop::WindowEvents,
    generation: (u64, u64),
    front: glass_ui::Front,
}
impl Sources {
    pub fn new() -> Result<Option<Self>> {
        let Some(watch) = preview::Watch::new()? else {
            return Ok(None);
        };
        let mut status = Feed::new(preview::wake())?;
        status.request()?;
        Ok(Some(Self {
            watch,
            status,
            fullscreen: Default::default(),
            events: glass_sys::desktop::WindowEvents::watch()?,
            generation: (0, 0),
            front: Default::default(),
        }))
    }
    /// New status, what holds the screen (on change or a safety recheck), and whether another app
    /// took the front.
    pub fn read(
        &mut self,
        manual: &[String],
        recheck: bool,
    ) -> Result<(
        Option<Data>,
        Option<glass_sys::desktop::FullscreenKind>,
        bool,
    )> {
        let (event, moved) = self.watch.changed();
        // Only another app taking the front closes cards and re-reads the app name.
        let foreground = event && self.front.switched();
        if foreground {
            self.status.request()?;
        }
        let generation = (self.events.generation(), self.events.movement());
        let fullscreen = if recheck || event || moved || generation != self.generation {
            self.generation = generation;
            Some(self.fullscreen.kind(manual))
        } else {
            None
        };
        Ok((
            self.status.try_take()?.map(Data::from),
            fullscreen,
            foreground,
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundary() {
        assert_eq!(due(0, 0, false), Duration::from_secs(60));
        assert_eq!(due(58, 750, false), Duration::from_millis(1250));
        assert_eq!(due(59, 999, false), Duration::from_millis(1));
        assert_eq!(due(12, 999, true), Duration::from_millis(1));
    }
    #[test]
    fn known_off_and_missing() {
        let mut fixture = Sample::default();
        fixture.status.bluetooth = State::Offline;
        fixture.status.audio = State::Available(glass_sys::pilot::Volume {
            percent: 0,
            muted: true,
        });
        let snapshot = Data::from(fixture);
        assert_eq!(snapshot.wifi, None);
        assert_eq!(snapshot.bluetooth, Some(false));
        assert_eq!(snapshot.battery, None);
        assert_eq!(snapshot.volume, Some(0));
        assert!(snapshot.muted);
    }
}
