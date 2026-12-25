//! Spotify work is lazy, serialized and independent of system transport controls.
use glass_sys::spotify::{self as api, Device, Track};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    #[default]
    Player,
    Tools,
    Queue,
    History,
    Devices,
    Receiver,
    Snapshot,
    Account,
}
use Page::*;
/// The tools page's tiles are keyed apart from the player's buttons of the same job, so the
/// engine hands the page over instead of flying one into the other.
const TOOL: usize = 1000;
/// The id a tools tile stands for; every other id is itself.
pub fn canonical(id: usize) -> usize {
    match id.checked_sub(TOOL) {
        Some(job @ (867 | 880..=909)) => job,
        _ => id,
    }
}
#[derive(Clone, Default)]
pub struct View {
    pub page: Page,
    pub queue: Vec<Track>,
    pub history: Vec<Track>,
    pub devices: Vec<Device>,
    pub top: bool,
    pub name: String,
    pub saved: bool,
    pub uncertain: bool,
    pub editing: bool,
    pub replacing: bool,
    pub offset: usize,
    pub minutes: u16,
    pub clock: String,
    pub status: &'static str,
    pub connected: bool,
    pub receiver: bool,
    pub returned: bool,
    pub busy: bool,
}
enum Job {
    Peek,
    Read(Page),
    Connect,
    Disconnect,
    Add(String),
    Play(Vec<String>),
    Transfer(String),
    Snapshot(String, bool),
    Route(bool),
}
enum Reply {
    Offline,
    Queue(Vec<Track>),
    History(Vec<Track>),
    Devices(Vec<Device>),
    Receiver(bool, bool),
    Account(bool),
    Message(&'static str),
    Saved,
}
fn work(job: Job) -> Result<Reply, &'static str> {
    if glass_sys::desktop::game_holds_screen() {
        return Err("Available after fullscreen");
    }
    if matches!(job, Job::Connect) {
        api::auth::connect()?;
        return Ok(Reply::Account(true));
    }
    if matches!(job, Job::Disconnect) {
        api::auth::disconnect()?;
        return Ok(Reply::Account(false));
    }
    if !api::auth::connected() {
        return Ok(if matches!(job, Job::Peek) {
            Reply::Offline
        } else {
            Reply::Account(false)
        });
    }
    Ok(match job {
        Job::Peek | Job::Read(Queue) => Reply::Queue(api::queue()?),
        Job::Read(History) => Reply::History(api::recent()?),
        Job::Read(Devices) => Reply::Devices(api::devices()?),
        Job::Read(Receiver) => Reply::Receiver(api::soloist::running(), api::soloist::active()),
        Job::Read(_) => Reply::Account(true),
        Job::Play(uris) => {
            api::play(&uris)?;
            Reply::Message("Playing")
        }
        Job::Add(uri) => {
            api::add(&uri)?;
            Reply::Message("Added to queue")
        }
        Job::Transfer(id) => {
            api::transfer(&id)?;
            Reply::Message("Transfer requested")
        }
        Job::Snapshot(name, top) => {
            api::snapshot(&name, top)?;
            Reply::Saved
        }
        Job::Route(back) => {
            if back {
                api::soloist::stop()?
            } else {
                api::soloist::start()?
            };
            Reply::Receiver(api::soloist::running(), api::soloist::active())
        }
        _ => return Err("Choose an action"),
    })
}
#[derive(Default)]
pub struct Session {
    pending: Option<Receiver<Result<Reply, &'static str>>>,
    peek: bool,
    discard: bool,
    title: String,
    drag: Option<f32>,
    pub transition: bool,
}
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
impl View {
    pub fn count(&self) -> usize {
        match self.page {
            Queue => self.queue.len(),
            Devices => self.devices.len(),
            History => self.history.len(),
            _ => 0,
        }
    }
    fn move_rows(&mut self, next: bool) {
        self.offset = if next {
            (self.offset + 3).min(self.count().saturating_sub(1) / 3 * 3)
        } else {
            self.offset.saturating_sub(3)
        };
    }
    fn nearest(&mut self, now: u64) {
        let target = now.saturating_sub(u64::from(self.minutes) * 60_000);
        self.offset = self
            .history
            .iter()
            .position(|r| r.played_ms <= target)
            .unwrap_or(self.history.len())
            .saturating_sub(1)
            .min(self.history.len().saturating_sub(3));
        self.status = if self.history.last().is_some_and(|r| r.played_ms > target) {
            "Earlier plays unavailable"
        } else {
            ""
        };
    }
    fn open(&mut self, page: Page) {
        self.page = page;
        self.editing = false;
        self.status = "";
        self.offset = 0;
        self.minutes = 0;
        self.clock.clear();
        if page == Snapshot && self.name.is_empty() {
            self.name = "My mix".into();
        }
    }
    fn enter_time(&mut self, c: u16, local: u16, now: u64) {
        match c {
            8 => {
                self.clock.pop();
            }
            13 | 27 => {
                self.editing = false;
                self.clock.clear();
                self.status = "";
            }
            48..=57 if self.clock.len() < 4 => self.clock.push(c as u8 as char),
            _ => return,
        }
        if self.clock.len() == 4 {
            let raw = self.clock.parse::<u16>().unwrap_or(2400);
            if raw >= 2400 || raw % 100 >= 60 {
                self.status = "Enter a time from 00:00 to 23:59";
                return;
            }
            self.minutes = (local + 1440 - (raw / 100 * 60 + raw % 100)) % 1440;
            self.nearest(now);
            self.editing = false;
        }
    }
    pub fn type_char(&mut self, c: u16) {
        match c {
            8 => {
                if self.replacing {
                    self.name.clear()
                } else {
                    self.name.pop();
                }
            }
            13 | 27 => {
                self.editing = false;
                return;
            }
            _ => {
                if let Some(ch) = char::from_u32(c.into()).filter(|c| !c.is_control()) {
                    if self.replacing {
                        self.name.clear()
                    }
                    if self.name.chars().count() < 32 {
                        self.name.push(ch)
                    }
                } else {
                    return;
                }
            }
        }
        self.replacing = false;
        self.saved = false;
        self.uncertain = false;
    }
}
impl Session {
    pub fn invalidate(&mut self) {
        self.title.clear();
    }
    pub fn track_changed(&mut self, v: &mut View, same_source: bool) {
        self.invalidate();
        v.queue.clear();
        if !same_source {
            self.discard = self.pending.is_some();
            self.drag = None;
        } else if v.page != Snapshot && !v.busy {
            v.saved = false;
        }
    }
    fn interrupt_peek(&mut self) {
        // An explicit action takes priority. This drops only a read-only reply.
        if self.peek {
            self.pending = None;
            self.peek = false;
            self.discard = false;
        }
    }
    fn submit(&mut self, v: &mut View, job: Job) {
        self.interrupt_peek();
        if self.pending.is_some() {
            return;
        }
        let peek = matches!(job, Job::Peek);
        let wake = glass_sys::preview::wake();
        let (tx, rx) = mpsc::sync_channel(1);
        let wait = if matches!(job, Job::Connect) {
            "Finish in your browser"
        } else {
            "Working…"
        };
        if std::thread::Builder::new()
            .spawn(move || {
                let _ = tx.send(work(job));
                wake()
            })
            .is_ok()
        {
            self.pending = Some(rx);
            self.peek = peek;
            v.busy = !peek;
            if !peek {
                v.status = wait
            }
        } else {
            v.status = "Try again"
        }
    }
    pub fn poll(&mut self, v: &mut View) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(_) => Err("Try again"),
            Ok(x) => x,
        };
        self.pending = None;
        v.busy = false;
        let peek = std::mem::take(&mut self.peek);
        if std::mem::take(&mut self.discard) || peek && self.title.is_empty() {
            return true;
        }
        v.status = "";
        match result {
            Ok(Reply::Offline) => {
                let page = v.page;
                *v = View::default();
                v.open(page)
            }
            Ok(Reply::Account(false)) => {
                let page = v.page;
                *v = View::default();
                if page != Player && page != Tools {
                    v.open(Account);
                    self.transition = true
                } else {
                    v.open(page);
                    v.status = "Connect in tools"
                }
            }
            Ok(Reply::Account(true)) => {
                if !v.connected {
                    self.invalidate()
                }
                v.connected = true;
                v.status = if v.page == Account { "Connected" } else { "" }
            }
            Ok(Reply::Queue(q)) => {
                v.queue = q;
                if v.page == Queue {
                    v.offset = v.offset.min(v.queue.len().saturating_sub(1) / 3 * 3);
                }
                v.connected = true
            }
            Ok(Reply::History(h)) => {
                v.history = h;
                v.connected = true
            }
            Ok(Reply::Devices(d)) => {
                v.devices = d;
                v.connected = true
            }
            Ok(Reply::Receiver(on, back)) => {
                v.receiver = on;
                v.returned = back;
                v.connected = true
            }
            Ok(Reply::Saved) => {
                v.status = "Private playlist saved";
                v.saved = true
            }
            Ok(Reply::Message(msg)) => {
                v.status = msg;
                if msg == "Transfer requested" {
                    self.submit(v, Job::Read(Devices))
                }
                // A late reply must not move another page.
                if msg == "Playing" && v.page == Queue {
                    v.open(Player);
                    self.transition = true
                }
            }
            Err(msg) => {
                v.status = msg;
                if msg.starts_with("Playlist created") || msg.starts_with("Check Spotify") {
                    v.uncertain = true
                }
            }
        }
        true
    }
    pub fn close(&mut self, v: &mut View) {
        self.drag = None;
        v.open(Player);
        self.transition = false
    }
    fn wants_peek(&self, v: &View, title: &str) -> bool {
        // The Up next page too: a song change empties its list.
        let stale = v.page == Player || v.page == Queue && v.queue.is_empty();
        self.pending.is_none() && self.title != title && stale
    }
    pub fn refresh(&mut self, v: &mut View, title: &str) {
        if self.wants_peek(v, title) {
            self.title.clear();
            self.title.push_str(title);
            v.queue.clear();
            self.submit(v, Job::Peek)
        }
    }
    pub fn event(&mut self, v: &mut View, e: glass_ui::Event, y: f32) -> bool {
        use glass_ui::Event::*;
        match e {
            Press(880) if v.page == Player => {
                self.drag = Some(y);
                return false;
            }
            Drag(880, ..) if self.drag.is_some_and(|start| start - y >= 16.) => {
                self.drag = None;
                v.open(Tools);
                self.transition = true;
                return true;
            }
            Release(_) | Cancel => {
                self.drag = None;
                return false;
            }
            Activate(896) if v.editing => {
                v.editing = false;
                return true;
            }
            Character(c) if v.editing && v.page == History => {
                let now = glass_sys::preview::time();
                v.enter_time(c, now.wHour * 60 + now.wMinute, now_ms());
                return true;
            }
            Character(c) if v.editing => {
                v.type_char(c);
                return true;
            }
            Wheel(_, delta) if v.count() > 3 => {
                v.move_rows(delta < 0);
                return true;
            }
            Close if v.editing => {
                v.status = "";
                v.clock.clear();
                v.editing = false;
                return true;
            }
            Close if v.page != Player => {
                v.open(Player);
                self.transition = true;
                return true;
            }
            _ => {}
        }
        let Activate(id @ 880..=909) = e else {
            return false;
        };
        if (v.busy || self.discard) && !matches!(id, 884 | 883) {
            return true;
        }
        v.editing = false;
        let mut page = None;
        match id {
            880 => {
                self.drag = None;
                page = Some(Queue)
            }
            881 => page = Some(History),
            882 => page = Some(Snapshot),
            883 => page = Some(Tools),
            884 => page = Some(Player),
            885 => page = Some(Devices),
            886 => page = Some(Receiver),
            887 => page = Some(Account),
            888 => self.submit(
                v,
                if v.connected {
                    Job::Disconnect
                } else {
                    Job::Connect
                },
            ),
            890 | 891 => v.move_rows(id == 891),
            903 => {
                v.clock.clear();
                v.status = "Type four digits · 24-hour time";
                v.editing = true
            }
            892 | 893 => {
                v.clock.clear();
                v.status = "";
                v.minutes = if id == 892 {
                    (v.minutes + 5).min(1440)
                } else {
                    v.minutes.saturating_sub(5)
                };
                v.nearest(now_ms())
            }
            894 | 895 => {
                if v.top == (id == 895) {
                    return true;
                }
                v.top = id == 895;
                v.saved = false;
                v.uncertain = false;
                v.status = ""
            }
            896 => {
                v.editing = true;
                v.replacing = true
            }
            897 if !v.saved && !v.uncertain && !v.name.trim().is_empty() => {
                self.submit(v, Job::Snapshot(v.name.clone(), v.top))
            }
            898 if !v.receiver && !v.returned => page = Some(Receiver),
            898 if v.receiver || v.returned => self.submit(v, Job::Route(v.returned)),
            899 => page = Some(v.page),
            900..=902 => {
                let i = v.offset + id - 900;
                if v.page == Devices {
                    if let Some(d) = v.devices.get(i).filter(|d| !d.active) {
                        self.submit(v, Job::Transfer(d.id.clone()))
                    }
                } else if let Some(job) = row_job(v, i) {
                    self.submit(v, job)
                }
            }
            _ => {}
        }
        if let Some(p) = page {
            self.transition = v.page != p;
            v.open(p);
            if p == Queue {
                self.title.clear();
            }
            if !matches!(p, Player | Tools) {
                self.submit(v, Job::Read(p))
            }
        }
        true
    }
}
/// What a tap on a song row does.
fn row_job(v: &View, i: usize) -> Option<Job> {
    if v.page == History {
        return v.history.get(i).map(|t| Job::Add(t.uri.clone()));
    }
    // Up next: play from the tapped row on.
    let uris: Vec<_> = v.queue.iter().skip(i).map(|t| t.uri.clone()).collect();
    (!uris.is_empty()).then_some(Job::Play(uris))
}
pub fn spotify(id: &str) -> bool {
    let base = id.rsplit(['\\', '/']).next().unwrap_or_default();
    base.eq_ignore_ascii_case("spotify.exe")
        || base.eq_ignore_ascii_case("spotify")
        || base
            .split('_')
            .next()
            .is_some_and(|x| x.eq_ignore_ascii_case("SpotifyAB.SpotifyMusic"))
}
type Hit = (usize, [u32; 4]);
impl View {
    pub fn areas(&self, h: u32) -> Vec<Hit> {
        let mut a = vec![];
        if self.page == Player {
            return vec![
                (880, [26, h - 36, 154, 36]),
                (883, [188, h - 36, 34, 36]),
                (881, [230, h - 36, 36, 36]),
                (882, [274, h - 36, 36, 36]),
                (885, [108, 72, 202, 24]),
            ];
        }
        a.push((884, [26, 22, 32, 32]));
        match self.page {
            Tools => {
                for (i, id) in [880, 881, 882, 885, 867, 887]
                    .map(|id| id + TOOL)
                    .into_iter()
                    .enumerate()
                {
                    let step = (h - 76) / 3;
                    a.push((
                        id,
                        [
                            26 + (i as u32 % 2) * 148,
                            64 + (i as u32 / 2) * step,
                            140,
                            step - 8,
                        ],
                    ))
                }
            }
            Queue | History | Devices => {
                for i in 0..self.count().saturating_sub(self.offset).min(3) {
                    a.push((900 + i, [26, 62 + i as u32 * 38, 288, 30]))
                }
                let y = h - 60;
                if self.offset > 0 {
                    a.push((890, [26, y, 32, 30]))
                }
                if self.offset + 3 < self.count() {
                    a.push((891, [282, y, 32, 30]))
                }
                match self.page {
                    History => a.extend([
                        (892, [66, y, 56, 30]),
                        (903, [130, y, 80, 30]),
                        (893, [218, y, 56, 30]),
                    ]),
                    Devices => a.push((886, [66, y, 208, 30])),
                    _ => a.push((899, [66, y, 208, 30])),
                }
            }
            Snapshot => a.extend([
                (894, [26, 66, 140, 34]),
                (895, [174, 66, 140, 34]),
                (896, [26, 110, 288, 38]),
                (897, [26, 158, 288, 38]),
            ]),
            Receiver | Account => a.push((
                if self.page == Receiver { 898 } else { 888 },
                [26, 154, 288, 38],
            )),
            Player => unreachable!(),
        }
        a
    }
    pub fn hits(&self, h: u32, enabled: bool) -> Vec<Hit> {
        let mut hits = if enabled {
            self.areas(h)
        } else {
            vec![(853, [108, 70, 202, 24]), (867, [24, h - 34, 84, 32])]
        };
        if !enabled || self.page == Player {
            if enabled {
                hits.push((853, [30, 30, 64, 64]))
            }
            hits.extend(
                crate::draw::ACTIONS.map(|(id, x, _)| (id, [x, crate::draw::TRANSPORT_Y, 44, 44])),
            );
            hits.push((866, [30, 100, 280, 24]));
            if h > 270 {
                hits.extend(
                    crate::draw::LYRIC_BUTTONS
                        .map(|(id, x, w, _)| (id, [x, crate::draw::LYRIC_TOOLS - 2, w, 44])),
                )
            }
        }
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glass_ui::Event::*;
    fn row(time: u64) -> Track {
        Track {
            name: String::new(),
            artist: String::new(),
            uri: String::new(),
            played_ms: time,
        }
    }
    #[test]
    fn spotify_regions_fit_both_pill_heights_at_200_percent() {
        for h in [236, 296] {
            for page in [
                Player, Tools, Queue, History, Snapshot, Account, Receiver, Devices,
            ] {
                let v = View {
                    page,
                    queue: vec![row(0); 9],
                    devices: vec![
                        Device {
                            name: String::new(),
                            id: String::new(),
                            active: false
                        };
                        9
                    ],
                    history: vec![row(0); 9],
                    offset: if matches!(page, Queue | History | Devices) {
                        3
                    } else {
                        0
                    },
                    ..Default::default()
                };
                let all = v.hits(h, true);
                for (i, &(id, [x, y, w, t])) in all.iter().enumerate() {
                    assert!(
                        x >= 10 && y >= 10 && (x + w) * 2 <= 660 && (y + t) * 2 <= (h + 10) * 2
                    );
                    for &(other, [a, b, c, d]) in &all[..i] {
                        assert_ne!(id, other);
                        assert!(
                            x + w <= a || a + c <= x || y + t <= b || b + d <= y,
                            "{id} {other}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn a_tools_tile_is_its_own_layer_and_does_the_same_job() {
        let v = View {
            page: Tools,
            ..Default::default()
        };
        let ids: Vec<_> = v.areas(296).iter().skip(1).map(|a| a.0).collect();
        assert!(ids.iter().all(|&id| id > 1000));
        assert_eq!(
            ids.into_iter().map(canonical).collect::<Vec<_>>(),
            [880, 881, 882, 885, 867, 887]
        );
        assert_eq!(
            (canonical(884), canonical(1190), canonical(2700)),
            (884, 1190, 2700)
        );
    }
    #[test]
    fn spotify_drawer_drag_reverses_without_requests() {
        let mut v = View::default();
        let mut s = Session::default();
        s.event(&mut v, Press(880), 217.);
        s.event(&mut v, Drag(880, 3, -2), 216.);
        assert_eq!(v.page, Player);
        s.event(&mut v, Drag(880, 3, -40), 197.);
        assert_eq!(v.page, Tools);
        s.event(&mut v, Release(880), 197.);
        s.event(&mut v, Close, 0.);
        assert_eq!(v.page, Player);
        assert!(s.pending.is_none());
    }
    #[test]
    fn spotify_snapshot_edit_keeps_spacing_and_guards_second_save() {
        let mut v = View::default();
        v.open(Snapshot);
        let mut s = Session::default();
        s.event(&mut v, Activate(896), 0.);
        for c in "A Bx".encode_utf16() {
            s.event(&mut v, Character(c), 0.);
        }
        v.type_char(8);
        assert_eq!(v.name, "A B");
        v.saved = true;
        s.event(&mut v, Activate(897), 0.);
        assert!(s.pending.is_none());
    }
    #[test]
    fn spotify_history_clock_crosses_midnight_and_rejects_bad_minutes() {
        let mut v = View {
            page: History,
            editing: true,
            ..Default::default()
        };
        for c in "2361".encode_utf16() {
            v.enter_time(c, 10, 900_000);
        }
        assert!(v.editing);
        v.enter_time(8, 10, 900_000);
        v.enter_time(8, 10, 900_000);
        for c in "55".encode_utf16() {
            v.enter_time(c, 10, 900_000);
        }
        assert_eq!(v.minutes, 15);
        assert!(!v.editing);
    }
    #[test]
    fn spotify_history_shows_the_requested_time_in_order() {
        let mut v = View {
            page: History,
            history: (0..9).map(|i| row(900_000 - i * 60_000)).collect(),
            minutes: 5,
            ..Default::default()
        };
        v.nearest(900_000);
        assert_eq!(v.offset, 4);
        v.minutes = 15;
        v.nearest(900_000);
        assert_eq!(v.offset, 6);
        assert!(!v.status.is_empty());
    }
    #[test]
    fn spotify_non_spotify_player_retains_original_controls() {
        assert!(spotify("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        assert!(spotify("Spotify.exe"));
        assert!(!spotify("NotSpotify.exe"));
        assert!(!spotify("Chrome.exe"));
        let legacy = View::default().hits(296, false);
        assert!(legacy.iter().any(|a| a.0 == 867));
        assert!(legacy.iter().all(|a| a.0 < 880));
    }
    #[test]
    fn spotify_partial_playlist_is_not_success() {
        let (tx, rx) = mpsc::channel();
        let mut s = Session {
            pending: Some(rx),
            ..Default::default()
        };
        let mut v = View::default();
        v.open(Snapshot);
        assert!(
            tx.send(Err("Playlist created. Check tracks in Spotify"))
                .is_ok()
        );
        assert!(s.poll(&mut v));
        assert!(v.uncertain && !v.saved);
        s.event(&mut v, Activate(897), 0.);
        assert!(s.pending.is_none());
    }
    #[test]
    fn spotify_provider_change_rejects_old_reply() {
        let (tx, rx) = mpsc::channel();
        let mut s = Session {
            pending: Some(rx),
            ..Default::default()
        };
        let mut v = View::default();
        s.track_changed(&mut v, false);
        assert!(tx.send(Ok(Reply::Queue(vec![row(0)]))).is_ok());
        assert!(s.poll(&mut v));
        assert!(v.queue.is_empty() && !v.connected);
    }
    #[test]
    fn spotify_peek_yields_to_user_input() {
        let (tx, rx) = mpsc::channel();
        let mut s = Session {
            pending: Some(rx),
            peek: true,
            ..Default::default()
        };
        s.interrupt_peek();
        assert!(s.pending.is_none());
        assert!(tx.send(Ok(Reply::Offline)).is_err());
    }
    #[test]
    fn spotify_late_result_cannot_reopen_drawer() {
        let mut v = View::default();
        v.open(History);
        let (tx, rx) = mpsc::channel();
        let mut s = Session {
            pending: Some(rx),
            ..Default::default()
        };
        s.close(&mut v);
        assert!(tx.send(Ok(Reply::Account(false))).is_ok());
        assert!(s.poll(&mut v));
        assert_eq!(v.page, Player);
    }
}

#[cfg(test)]
mod pick_tests {
    use super::*;
    fn song(uri: &str) -> Track {
        Track {
            name: String::new(),
            artist: String::new(),
            uri: uri.into(),
            played_ms: 0,
        }
    }
    #[test]
    fn a_queue_row_plays_from_there_and_a_history_row_queues() {
        let mut v = View {
            page: Queue,
            queue: vec![song("a"), song("b"), song("c")],
            history: vec![song("h")],
            ..Default::default()
        };
        assert!(matches!(row_job(&v, 1), Some(Job::Play(u)) if u == ["b", "c"]));
        assert!(row_job(&v, 3).is_none());
        v.page = History;
        assert!(matches!(row_job(&v, 0), Some(Job::Add(u)) if u == "h"));
    }
    #[test]
    fn a_song_change_reloads_the_queue_page_and_play_returns_to_the_player() {
        let mut v = View {
            page: Queue,
            queue: vec![song("a")],
            ..Default::default()
        };
        let mut s = Session::default();
        s.track_changed(&mut v, true);
        assert!(s.wants_peek(&v, "New"));
        let (tx, rx) = mpsc::channel();
        s.pending = Some(rx);
        assert!(tx.send(Ok(Reply::Message("Playing"))).is_ok());
        assert!(s.poll(&mut v));
        assert_eq!(v.page, Player);
    }
}
