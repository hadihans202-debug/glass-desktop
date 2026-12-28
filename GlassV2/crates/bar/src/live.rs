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
            app_key: sample.app_key,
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
            stamp: sample.stamp,
            no_shuffle: !sample.can_shuffle,
            no_repeat: !sample.can_repeat,
            wifi: present(&status.wifi),
            wifi_enabled: status.wifi_enabled,
            wifi_local_only: matches!(&status.wifi, State::Available(w) if !w.internet),
            bluetooth_connected: sample.bluetooth_connected
                && matches!(status.bluetooth, State::Available(())),
            bluetooth_clients: sample.bluetooth_clients,
            bluetooth: present(&status.bluetooth),
            headphones: sample.headphones,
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
    /// This pass asked for the name of the window in front: its menus are read again too.
    pub(crate) renames: bool,
    /// A window came, went or moved since the last pass.
    pub(crate) stirred: bool,
    /// The front window when its name and the screen were last asked (None: ask at every event).
    look: Option<glass_sys::pilot_data::FrontLook>,
    /// Nothing held the screen then.
    free: bool,
}
/// Whether the name in the bar and the full-screen state must be asked again. Most window events
/// are another app's tip, title or hidden helper window: the front window is the same one, in
/// the same place and style, and nothing it decides can have changed.
fn asks<T: PartialEq>(before: Option<&T>, now: Option<&T>, free: bool) -> bool {
    !free || now.is_none() || now != before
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
            renames: false,
            stirred: false,
            look: None,
            free: false,
        }))
    }
    /// A window came, went or moved since the last [`read`](Self::read).
    pub(crate) fn news(&self) -> bool {
        self.generation != (self.events.generation(), self.events.movement())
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
        // Only another app taking the front closes cards.
        let foreground = event && self.front.switched();
        self.stirred = event || moved || self.news();
        self.generation = (self.events.generation(), self.events.movement());
        self.renames = false;
        let mut fullscreen = None;
        if recheck || self.stirred {
            let look = glass_sys::pilot_data::front_look();
            self.stirred |= look != self.look;
            // (A switch is always asked, even back to the same window.)
            if recheck || event || asks(self.look.as_ref(), look.as_ref(), self.free) {
                // The name follows the window in front, not the switch: a minimised window gets
                // the front first and shows a moment later, which is no switch.
                self.renames = self.status.follow_front()?;
                let kind = self.fullscreen.kind(manual);
                self.free = kind == glass_sys::desktop::FullscreenKind::None;
                fullscreen = Some(kind);
            }
            // A name still on its way (a Store app's window that does not say yet which app it
            // is) is asked for again at the next event.
            self.look = look.filter(|_| !self.renames);
        }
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
    fn only_the_front_window_asks_for_its_name_and_the_screen_again() {
        // (window, minimised)
        let app = Some((7, false));
        assert!(!asks(app.as_ref(), app.as_ref(), true), "another app's tip");
        assert!(asks(app.as_ref(), Some(&(8, false)), true), "a switch");
        assert!(
            asks(app.as_ref(), Some(&(7, true)), true),
            "moved or restored"
        );
        assert!(
            asks(app.as_ref(), app.as_ref(), false),
            "a game may be ending"
        );
        assert!(
            asks::<(i32, bool)>(None, None, true),
            "no plain app in front"
        );
        assert!(
            asks(None, app.as_ref(), true),
            "its name was still on its way"
        );
    }
    #[test]
    fn boundary() {
        assert_eq!(due(0, 0, false), Duration::from_secs(60));
        assert_eq!(due(58, 750, false), Duration::from_millis(1250));
        assert_eq!(due(59, 999, false), Duration::from_millis(1));
        assert_eq!(due(12, 999, true), Duration::from_millis(1));
    }
    #[test]
    fn known_off_and_missing() {
        let player = Data::from(Sample {
            stamp: 7,
            can_repeat: true,
            ..Default::default()
        });
        assert!(player.stamp == 7 && player.no_shuffle && !player.no_repeat);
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
