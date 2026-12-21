//! Menu-bar preview. Only anonymous, owned values cross the worker boundary.
use crate::status::*;
use std::{
    io,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread::{self, JoinHandle},
};
use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus;

#[derive(Clone, Default)]
pub enum State<T> {
    Available(T),
    Offline,
    #[default]
    Unknown,
}

#[derive(Clone)]
pub enum Playback {
    Playing,
    Paused,
    Stopped,
    Opened,
    Changing,
}
#[derive(Clone)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub battery: State<Power>,
    pub wifi: State<Wireless>,
    pub wifi_enabled: Option<bool>,
    pub bluetooth: State<()>,
    pub audio: State<Volume>,
    pub media: State<Playback>,
    pub brightness_percent: State<u8>,
}

fn percent(scalar: f32) -> Option<u8> {
    (0.0..=1.0)
        .contains(&scalar)
        .then(|| (100.0 * scalar).round() as u8)
}
pub(crate) fn playback(status: PlaybackStatus) -> State<Playback> {
    use State::*;
    match status {
        PlaybackStatus::Playing => Available(Playback::Playing),
        PlaybackStatus::Paused => Available(Playback::Paused),
        PlaybackStatus::Stopped => Available(Playback::Stopped),
        PlaybackStatus::Opened => Available(Playback::Opened),
        PlaybackStatus::Changing => Available(Playback::Changing),
        PlaybackStatus::Closed => Offline,
        _ => Unknown,
    }
}
fn read_bar() -> Snapshot {
    let mut snapshot = Snapshot::default();
    refresh_bar(&mut snapshot, true);
    snapshot
}
pub(crate) fn refresh_bar(snapshot: &mut Snapshot, network: bool) {
    use State::*;
    let battery = match power() {
        Ok(p) if p.present == Some(false) => Offline,
        Ok(p) => Available(p),
        Err(_) => Unknown,
    };
    if network {
        use windows::Devices::Radios::{RadioKind, RadioState};
        let radios = radios().ok();
        let enabled =
            |kind| {
                radios.as_ref()?.iter().find(|(k, _)| *k == kind).and_then(
                    |(_, state)| match *state {
                        RadioState::On => Some(true),
                        RadioState::Off | RadioState::Disabled => Some(false),
                        _ => None,
                    },
                )
            };
        let wifi_enabled = enabled(RadioKind::WiFi);
        let wifi = match connected_wifi() {
            Ok(Some(w)) if w.wlan => Available(w),
            Ok(_) => Offline,
            Err(_) => Unknown,
        };
        let bluetooth = match enabled(RadioKind::Bluetooth) {
            Some(true) => Available(()),
            Some(false) => Offline,
            _ => Unknown,
        };
        snapshot.wifi = wifi;
        snapshot.wifi_enabled = wifi_enabled;
        snapshot.bluetooth = bluetooth;
    }
    snapshot.battery = battery;
    snapshot.audio = match master_volume() {
        Ok((v, muted)) => {
            percent(v).map_or(Unknown, |percent| Available(Volume { percent, muted }))
        }
        Err(_) => Unknown,
    };
}
pub(crate) fn read() -> Snapshot {
    use State::*;
    let media = match media().and_then(|m| optional(crate::status::session(&m))) {
        Ok(Some(s)) => s
            .GetPlaybackInfo()
            .and_then(|p| p.PlaybackStatus())
            .map_or(Unknown, playback),
        Ok(None) => Offline,
        Err(_) => Unknown,
    };
    let brightness_percent = brightness()
        .ok()
        .flatten()
        .and_then(percent)
        .map_or(Unknown, Available);
    Snapshot {
        media,
        brightness_percent,
        ..read_bar()
    }
}

/// Exactly one outstanding request, including any unread result.
/// Dropping the reader signals shutdown without joining on the UI thread.
pub struct Reader {
    request: SyncSender<()>,
    result: Receiver<Snapshot>,
    busy: bool,
    worker: JoinHandle<()>,
}
fn disconnected() -> io::Error {
    io::ErrorKind::BrokenPipe.into()
}
impl Reader {
    pub fn new() -> io::Result<Self> {
        Self::spawn(|| {
            let com = Worker::new().ok();
            move || {
                if com.is_some() {
                    read()
                } else {
                    Snapshot::default()
                }
            }
        })
    }
    fn spawn<R: FnMut() -> Snapshot>(
        init: impl FnOnce() -> R + Send + 'static,
    ) -> io::Result<Self> {
        let (request, rx) = mpsc::sync_channel(1);
        let (tx, result) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("glass-status".into())
            .spawn(move || {
                let mut collect = init();
                while rx.recv().is_ok() {
                    if tx.try_send(collect()).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            request,
            result,
            busy: false,
            worker,
        })
    }
    /// Returns false while a previous request or unread snapshot exists.
    pub fn request(&mut self) -> io::Result<bool> {
        if self.busy {
            return Ok(false);
        }
        self.request.try_send(()).map_err(|_| disconnected())?;
        self.busy = true;
        Ok(true)
    }
    pub fn try_take(&mut self) -> io::Result<Option<Snapshot>> {
        match self.result.try_recv() {
            Ok(snapshot) => {
                self.busy = false;
                Ok(Some(snapshot))
            }
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(disconnected()),
        }
    }
    /// Join the returned handle only off the UI thread. A pending Windows
    /// call is allowed to finish. No further refreshes are accepted.
    pub fn shutdown(self) -> JoinHandle<()> {
        drop(self.request);
        drop(self.result);
        self.worker
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    fn status_boundaries() {
        assert_eq!(percent(0.), Some(0));
        assert_eq!(percent(1.), Some(100));
        assert_eq!(percent(f32::NAN), None);
        assert_eq!(percent(1.1), None);
        assert!(matches!(playback(PlaybackStatus::Closed), State::Offline));
        assert!(matches!(
            playback(PlaybackStatus::Playing),
            State::Available(Playback::Playing)
        ));
        assert!(matches!(playback(PlaybackStatus(100)), State::Unknown));
    }
    #[test]
    fn coalesces_and_stops() -> io::Result<()> {
        let (started, rx) = mpsc::channel();
        let (allow, go) = mpsc::channel();
        let mut reader = Reader::spawn(move || {
            move || {
                started.send(thread::current().id()).expect("signal");
                go.recv_timeout(Duration::from_secs(2)).expect("resume");
                Snapshot {
                    bluetooth: State::Offline,
                    ..Default::default()
                }
            }
        })?;
        assert!(reader.request()?);
        let id = rx.recv_timeout(Duration::from_secs(2)).expect("worker");
        assert_ne!(id, thread::current().id());
        for _ in 0..256 {
            assert!(!reader.request()?);
            assert!(reader.try_take()?.is_none())
        }
        allow.send(()).expect("release");
        let result = reader
            .result
            .recv_timeout(Duration::from_secs(2))
            .expect("result");
        assert!(matches!(result.bluetooth, State::Offline));
        assert!(matches!(result.wifi, State::Unknown));
        assert!(!reader.request()?);
        reader.shutdown().join().expect("join");
        assert!(rx.try_recv().is_err());
        Ok(())
    }
    fn receive(reader: &mut Reader) -> io::Result<Snapshot> {
        let until = Instant::now() + Duration::from_secs(15);
        while Instant::now() < until {
            if let Some(result) = reader.try_take()? {
                return Ok(result);
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err(io::ErrorKind::TimedOut.into())
    }
    #[test]
    fn accepts_request_after_consumption() -> io::Result<()> {
        let mut reader = Reader::spawn(|| Snapshot::default)?;
        for _ in 0..2 {
            assert!(reader.request()?);
            assert!(matches!(receive(&mut reader)?.media, State::Unknown));
        }
        reader.shutdown().join().expect("join");
        Ok(())
    }
    #[test]
    #[ignore = "read-only Windows status smoke test"]
    fn live_status() -> io::Result<()> {
        let mut reader = Reader::new()?;
        assert!(reader.request()?);
        let s = receive(&mut reader)?;
        reader.shutdown().join().expect("join");
        fn code<T>(s: &State<T>) -> i8 {
            match s {
                State::Available(_) => 1,
                State::Offline => 0,
                State::Unknown => -1,
            }
        }
        let states = [
            code(&s.battery),
            code(&s.wifi),
            code(&s.bluetooth),
            code(&s.audio),
            code(&s.media),
            code(&s.brightness_percent),
        ];
        println!("availability={states:?}");
        assert!(states.iter().any(|&v| v >= 0));
        Ok(())
    }
}
