#![forbid(unsafe_code)]
//! Pure menu bar layout. Units are logical pixels. Actual text widths come from the renderer.
pub mod activities;
pub use control_center::lid as hold_lid;
pub mod animations;
#[cfg(test)]
mod assistant_tour;
mod cc_drag;
pub mod center;
pub mod config;
pub mod draw;
mod extras;
pub mod fixture;
pub mod friday;
mod listening;
pub mod live;
pub mod lyrics;
mod moments;
mod port_feed;
pub mod preview;
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub const LIGHT: u8 = 1;
/// Room for the bar's crossed-out mic while the mic is muted.
pub const MUTED_MIC: u32 = 18;
pub const OUTLINE: u8 = 2;
pub const BUBBLES: u8 = 4;
pub const ALBUM: u8 = 8;
pub const BARE: u8 = 16;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Length {
    Off,
    Short,
    Long,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Charge {
    None,
    Pulse,
    Shimmer,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Spacing {
    Tight,
    Flush,
    Gap,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    Islands,
    Full,
    Automatic,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route {
    Logo,
    App,
    Song,
    Sound,
    Wifi,
    Bluetooth,
    Battery,
    Clock,
    Center,
    Tray,
    Search,
    Focus,
    Privacy,
    Notifications,
    Grab,
    /// "Glass over <App>", from a right click on the app's name.
    AppGlass,
    Bubble = 30,
    Bubble2,
    Bubble3,
    Bubble4,
    Bubble5,
    Bubble6,
    Bubble7,
}
impl Route {
    pub const SIDE: [Self; 7] = [
        Self::Bubble,
        Self::Bubble2,
        Self::Bubble3,
        Self::Bubble4,
        Self::Bubble5,
        Self::Bubble6,
        Self::Bubble7,
    ];
    pub fn key(self) -> usize {
        100 + self as usize
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Logo => "Glass",
            Self::App => "App menu",
            Self::Song => "Now playing",
            Self::Sound => "Sound",
            Self::Wifi => "Wi-Fi",
            Self::Bluetooth => "Bluetooth",
            Self::Battery => "Battery",
            Self::Clock => "Calendar",
            Self::Center => "Control Center",
            Self::Tray => "More icons",
            Self::Search => "Search",
            Self::Focus => "Focus",
            Self::Privacy => "Privacy",
            Self::Notifications => "Notifications",
            Self::Grab => "Grab",
            Self::AppGlass => "Glass over an app",
            _ => "Live activity",
        }
    }
    pub fn status(self) -> bool {
        matches!(
            self,
            Self::Battery | Self::Wifi | Self::Bluetooth | Self::Sound | Self::Center
        )
    }
}
#[derive(Clone)]
pub struct Clock {
    pub weekday: Length,
    pub month: Length,
    pub day: bool,
    pub year: bool,
    pub ampm: bool,
    pub seconds: bool,
    pub h24: bool,
    pub date_first: bool,
}
impl Default for Clock {
    fn default() -> Self {
        Self {
            weekday: Length::Short,
            month: Length::Short,
            day: true,
            year: false,
            ampm: false,
            seconds: false,
            h24: false,
            date_first: true,
        }
    }
}
#[derive(Clone, Copy)]
pub struct Time {
    pub weekday: u16,
    pub day: u16,
    pub month: u16,
    pub year: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}
impl Time {
    pub const SAMPLE: Self = Self {
        weekday: 0,
        day: 13,
        month: 12,
        year: 2026,
        hour: 14,
        minute: 25,
        second: 9,
    };
}
pub fn clock_parts(clock: &Clock, t: Time) -> Vec<(usize, String)> {
    let mut parts = Vec::new();
    let mut date = Vec::new();
    let name = |style: Length, name: &str| match style {
        Length::Short => name[..3].to_string(),
        _ => name.to_string(),
    };
    if clock.weekday != Length::Off {
        date.push((
            300,
            name(
                clock.weekday,
                [
                    "Sunday",
                    "Monday",
                    "Tuesday",
                    "Wednesday",
                    "Thursday",
                    "Friday",
                    "Saturday",
                ][t.weekday as usize % 7],
            ),
        ))
    }
    if clock.day {
        date.push((301, t.day.to_string()))
    }
    if clock.month != Length::Off {
        date.push((
            302,
            name(
                clock.month,
                [
                    "January",
                    "February",
                    "March",
                    "April",
                    "May",
                    "June",
                    "July",
                    "August",
                    "September",
                    "October",
                    "November",
                    "December",
                ][t.month.clamp(1, 12) as usize - 1],
            ),
        ))
    }
    if clock.year {
        date.push((303, t.year.to_string()))
    }
    if clock.date_first {
        parts.append(&mut date)
    }
    let hour = if clock.h24 {
        format!("{:02}", t.hour)
    } else {
        ((t.hour + 11) % 12 + 1).to_string()
    };
    let time = format!("{hour}:{:02}", t.minute);
    let time = if clock.seconds {
        format!("{time}:{:02}", t.second)
    } else {
        time
    };
    let shift = usize::from(hour.len() == 1);
    for (i, c) in time.chars().enumerate() {
        parts.push((310 + i + shift, c.to_string()))
    }
    if !clock.h24 && clock.ampm {
        parts.push((320, if t.hour < 12 { "AM" } else { "PM" }.into()))
    }
    parts.append(&mut date);
    parts
}
#[derive(Clone)]
pub struct Settings {
    pub live: activities::Options,
    pub lyrics: lyrics::Options,
    pub options: std::collections::BTreeMap<String, String>,
    pub mono: bool,
    pub wifi_bars: bool,
    /// Battery icon (bar_battery_style): 5 bars, outline, solid or slim.
    pub battery_style: BatteryStyle,
    /// Bluetooth as the rune cut out of a disc (bar_icon_bt=badge).
    pub bt_badge: bool,
    /// Sound as three level bars (bar_icon_sound=bars).
    pub sound_bars: bool,
    pub wash: u32,
    pub wallpaper: u32,
    /// What lies behind the surface being drawn makes it dark or light ([`glass_ui::tone`]).
    pub tone: Option<glass_ui::Tone>,
    pub frosted: bool,
    pub squircle: bool,
    pub looks: u8,
    pub separate: bool,
    pub compact: bool,
    pub spacing: Spacing,
    pub style: Style,
    pub melt: bool,
    pub clock: Clock,
    pub charge: Charge,
    pub percent: BatteryText,
    pub inside: bool,
    pub low: bool,
    pub indicators: Vec<Route>,
    pub logo: bool,
    pub app: bool,
    pub app_icon: bool,
    pub menus: bool,
    pub search: bool,
    pub tray: bool,
    pub privacy: bool,
    pub song: bool,
    pub detail: bool,
    pub fps: u32,
    pub animations: bool,
    pub reduce: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            live: Default::default(),
            lyrics: Default::default(),
            options: Default::default(),
            mono: true,
            wifi_bars: false,
            battery_style: BatteryStyle::Segments,
            bt_badge: false,
            sound_bars: false,
            wash: 0,
            wallpaper: 0,
            tone: None,
            frosted: false,
            squircle: false,
            looks: 0,
            separate: false,
            compact: false,
            spacing: Spacing::Flush,
            style: Style::Islands,
            melt: false,
            clock: Clock::default(),
            charge: Charge::Pulse,
            percent: BatteryText::Icon,
            inside: false,
            low: true,
            indicators: vec![Route::Sound, Route::Wifi, Route::Bluetooth, Route::Battery],
            logo: false,
            app: true,
            app_icon: true,
            menus: true,
            search: false,
            tray: false,
            privacy: true,
            song: true,
            detail: false,
            fps: 30,
            animations: true,
            reduce: false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryStyle {
    Segments,
    Outline,
    Solid,
    Slim,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryText {
    Icon,
    Both,
    Low,
}
impl Settings {
    pub fn show_percent(&self, d: &Data) -> bool {
        self.percent == BatteryText::Both
            || self.percent == BatteryText::Low && !d.charging && d.battery.is_some_and(|v| v < 20)
    }

    pub fn enabled(&self, flag: u8) -> bool {
        self.looks & flag != 0
    }
    pub fn full(&self, maximized: bool) -> bool {
        self.style == Style::Full || (maximized && (self.style == Style::Automatic || self.melt))
    }
    pub fn pill(&self) -> u32 {
        if self.compact { 22 } else { 26 }
    }
    pub fn height(&self, maximized: bool) -> u32 {
        self.pill()
            + if self.full(maximized) {
                4
            } else {
                match self.spacing {
                    Spacing::Tight => 4,
                    Spacing::Flush => 6,
                    Spacing::Gap => 10,
                }
            }
    }
    pub fn route(&self, r: Route) -> Route {
        if !self.separate && r.status() {
            Route::Center
        } else {
            r
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    Low,
    Warning,
    Normal,
    Unknown,
}
pub fn battery(p: Option<u8>) -> (u8, Level) {
    match p {
        Some(value @ 0..=100) => (
            value.div_ceil(20),
            match value {
                0..=20 => Level::Low,
                21..=40 => Level::Warning,
                _ => Level::Normal,
            },
        ),
        _ => (0, Level::Unknown),
    }
}
#[derive(Default, Clone)]
pub struct Data {
    pub toast: Option<glass_sys::system_toasts::Toast>,
    pub ghelper_running: bool,
    /// G-Helper's performance mode as its config says (a late switch shows up here).
    pub mode: Option<u8>,
    pub lyrics: lyrics::Lyrics,
    pub ac: bool,
    pub timeline_only: bool,
    pub media_online: bool,
    pub app: String,
    /// The app in front (`pilot_data::Sample::app_key`); empty for Glass and the desktop.
    pub app_key: String,
    pub menu_labels: Vec<String>,
    pub maximized: bool,
    pub media_id: String,
    pub output: String,
    pub fixture: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub shuffle: bool,
    pub repeat: glass_sys::controls::RepeatMode,
    pub battery: Option<u8>,
    pub charging: bool,
    pub remaining: Option<u32>,
    pub on_battery: bool,
    pub volume: Option<u8>,
    pub muted: bool,
    pub wifi: Option<bool>,
    pub wifi_enabled: Option<bool>,
    pub wifi_local_only: bool,
    pub bluetooth_connected: bool,
    pub bluetooth_clients: u32,
    pub bluetooth: Option<bool>,
    /// Control Center connects a network, a device right now.
    pub linking: [bool; 2],
    pub mic: bool,
    pub mic_apps: String,
    pub camera: bool,
    /// The default communications mic is muted (the bar shows a crossed-out mic).
    pub mic_muted: bool,
    /// Music plays but the speakers are silent (music_bars_sound): the bars rest.
    pub quiet: bool,
    pub overflow: bool,
    pub artwork: Option<Image>,
    pub logo: Option<Image>,
    pub accent: Option<u32>,
    pub position_ms: u64,
    pub age_ms: u64,
    pub duration: u64,
    /// The player's stamp for `position_ms`: the same stamp is the same report.
    pub stamp: i64,
    /// The player says it offers no shuffle / repeat (negated so the default keeps them).
    pub no_shuffle: bool,
    pub no_repeat: bool,
    /// Other apps' tray icons (glass_sys::controls::tray) and the revision they came from.
    pub tray: Vec<glass_sys::controls::tray::Icon>,
    pub tray_rev: u64,
    /// The names behind the tooltip on show (network, output, devices or tray icon).
    pub detail: String,
    /// The default output is headphones (alive 18).
    pub headphones: bool,
    /// Alive 16, both only for a moment: the Wi-Fi arcs lit so far (0: all), the mute stroke.
    pub wifi_step: u8,
    pub mute_line: bool,
    /// The Focus mode in force, schedules too: its index in the Control Center's `FOCUS_MODES`.
    pub focus: Option<usize>,
    /// Grab is installed: its button shows.
    pub grab: bool,
    /// Presenter mode: the island shows no song, file or meeting name.
    pub presenting: bool,
}
#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: std::sync::Arc<[u8]>,
}
impl Data {
    pub fn fixture(song: bool) -> Self {
        Self {
            app: "Studio".into(),
            media_id: "Music".into(),
            output: "Headphones".into(),
            fixture: true,
            menu_labels: vec!["File".into(), "Window".into(), "Help".into()],
            title: if song {
                "Midnight Bloom".into()
            } else {
                String::new()
            },
            artist: "Nova".into(),
            album: "Skyline".into(),
            playing: song,
            battery: Some(80),
            charging: true,
            ac: true,
            remaining: Some(7200),
            volume: Some(72),
            wifi: Some(true),
            wifi_enabled: Some(true),
            bluetooth_connected: true,
            bluetooth: Some(true),
            position_ms: 72_000,
            lyrics: if song {
                lyrics::Lyrics::fixture()
            } else {
                Default::default()
            },
            duration: 195,
            accent: Some(0xffce497c),
            ..Self::default()
        }
    }
    pub fn tooltip(&self, r: Route) -> String {
        match r {
            Route::Privacy if self.mic && !self.mic_muted && !self.mic_apps.is_empty() => format!(
                "Microphone · {}{}",
                self.mic_apps,
                if self.camera { " · Camera on" } else { "" }
            ),
            Route::Privacy => match (self.mic_muted, self.mic, self.camera) {
                (true, _, true) => "Microphone muted · Camera in use",
                (true, _, false) => "Microphone muted",
                (false, true, true) => "Microphone and camera in use",
                (false, true, false) => "Microphone in use",
                (false, false, true) => "Camera in use",
                _ => "No active sensors",
            }
            .into(),
            Route::Battery => {
                if let Some(p) = self.battery {
                    let time = if self.charging {
                        "Charging".into()
                    } else if self.ac {
                        "Plugged in · not charging".into()
                    } else {
                        self.remaining
                            .map(|n| format!("{}h {}m left", n / 3600, (n % 3600) / 60))
                            .unwrap_or_else(|| "Time unavailable".into())
                    };
                    format!("Battery {p}% · {time}")
                } else {
                    "Battery unavailable".into()
                }
            }
            Route::Sound => {
                let level = if self.muted {
                    "Muted".into()
                } else {
                    self.volume
                        .map_or_else(|| "Volume unavailable".into(), |n| format!("Volume {n}%"))
                };
                if self.detail.is_empty() {
                    level
                } else {
                    format!("{} · {level}", self.detail)
                }
            }
            Route::Tray if !self.detail.is_empty() => self.detail.clone(),
            Route::Tray => "Tray icon".into(),
            Route::Wifi if self.linking[0] && self.wifi_enabled != Some(false) => {
                "Wi-Fi connecting…".into()
            }
            Route::Bluetooth if self.linking[1] && self.bluetooth == Some(true) => {
                "Bluetooth connecting…".into()
            }
            Route::Wifi
                if self.wifi == Some(true)
                    && self.wifi_enabled != Some(false)
                    && !self.detail.is_empty() =>
            {
                let local = if self.wifi_local_only {
                    ", no internet"
                } else {
                    ""
                };
                format!("{}{local}", self.detail)
            }
            Route::Bluetooth if self.bluetooth == Some(true) && !self.detail.is_empty() => {
                self.detail.clone()
            }
            Route::Wifi => match self.wifi {
                _ if self.wifi_enabled == Some(false) => "Wi-Fi off",
                Some(true) if self.wifi_local_only => "Wi-Fi connected, no internet",
                Some(true) => "Wi-Fi connected",
                Some(false) => "Wi-Fi disconnected",
                None => "Wi-Fi unavailable",
            }
            .into(),
            Route::Bluetooth => match self.bluetooth {
                Some(true) if self.bluetooth_connected => "Bluetooth connected",
                Some(true) => "Bluetooth on",
                Some(false) => "Bluetooth off",
                None => "Bluetooth unavailable",
            }
            .into(),
            Route::Focus => self
                .focus
                .and_then(|i| control_center::ui::FOCUS_MODES.get(i))
                .map_or(r.title(), |m| m.1)
                .into(),
            _ => r.title().into(),
        }
    }
}
/// Separate from song hover and pinning. A call can preempt an open player.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CallPeek {
    #[default]
    Closed,
    Waiting(u64),
    Open,
    Leaving(u64),
    Pinned,
}
impl CallPeek {
    fn next(self) -> u64 {
        match self {
            Self::Waiting(t) | Self::Leaving(t) => t,
            _ => 0,
        }
    }
    fn visible(self, now: u64) -> bool {
        match self {
            Self::Closed => false,
            Self::Waiting(t) => now >= t,
            Self::Leaving(t) => now < t,
            Self::Open | Self::Pinned => true,
        }
    }
    fn hover(&mut self, inside: bool, now: u64) {
        if *self == Self::Pinned {
            return;
        }
        *self = if inside {
            if self.visible(now) {
                Self::Open
            } else {
                Self::Waiting(now.saturating_add(420))
            }
        } else if self.visible(now) {
            Self::Leaving(now.saturating_add(360))
        } else {
            Self::Closed
        };
    }
    fn toggle(&mut self) {
        *self = if *self == Self::Pinned {
            Self::Closed
        } else {
            Self::Pinned
        };
    }
}
#[derive(Default, Clone)]
pub struct Interaction {
    pub call_peek: CallPeek,
    pub activities: activities::Deck,
    pub fan: bool,
    pub player: draw::Player,
    /// The island's glow as it was painted last.
    pub glow: draw::Glow,
    pub hover: Option<Route>,
    pub pressed: Option<Route>,
    pub pinned: bool,
    pub card: Option<Route>,
    pub over_card: bool,
    pub entered: u64,
    pub returning: bool,
    /// Another activity or its card is or was in front: the pointer that rested on that one
    /// opens no song card until it comes to the island again ([`Self::song_behind`]).
    pub behind: bool,
    pub leave_until: u64,
    pub peek_until: u64,
    /// Presenter mode: no song card, however it is asked for ([`Self::present`]).
    pub presenting: bool,
    /// A press on FRIDAY's island, for the loop to send to her process.
    pub friday_out: Option<friday::Command>,
    /// Resume was pressed on the "headphones out" pill, for the loop.
    resume: bool,
    /// The camera chip was pressed, for the loop.
    mirror_asked: bool,
    /// A right click on the app's name, for the loop.
    app_glass_asked: bool,
    /// "Phone" on a shelf row, for the loop.
    phone_asked: Option<std::path::PathBuf>,
    /// The speaking island was clicked: the loop gives the dictation up.
    speak_hushed: bool,
    /// "Tray icons: On hover" (V1 TrayPill): shown until then (the right pill hovered + 600 ms).
    pub tray_until: u64,
    /// A tray icon just clicked (its key, when): its menu or flyout may be coming up.
    pub tray_menu: Option<(String, u64)>,
    /// The window that had the front at that click (item 120).
    pub tray_before: isize,
    /// The inline tray icon under the pointer.
    pub tray_hover: Option<usize>,
    /// When the pointer reached that tray icon (its name shows after the tip delay).
    pub tray_since: u64,
    /// The app under the pointer draws its own tip (item 50): the bar shows none.
    pub tray_own: bool,
    /// Shown over a game for the Windows key: only the menus work.
    pub peek: bool,
    /// Grab was asked for: it opens once the bar's tip and hover are off the screen, or they
    /// would be in its picture.
    grab: bool,
    /// A click used the icon under the pointer: no tooltip until it leaves.
    pub no_tip: bool,
    /// A click on an inline tray icon (its index in `Data::tray`, right button) for the loop.
    pub tray_out: Option<(usize, bool)>,
    /// A tray icon being dragged (its region id, how far in pixels): dropped far enough, it
    /// moves between the bar and "More icons" (macOS: drag icons out of the menu bar).
    pub tray_drag: Option<(usize, i32, i32)>,
    /// An app's tray icon to move: its exe, true = into the bar (pin), false = into More icons.
    pub tray_pin: Option<(String, bool)>,
    /// An inline icon (its index in `Data::tray`) dropped away from the bar, for the loop.
    pub tray_unpin: Option<usize>,
    /// The shelf card is open; a row pressed (to drag), and one dragged far enough to go out.
    pub shelf: bool,
    pub shelf_press: bool,
    pub shelf_drag: Option<usize>,
    pub tools: draw::ShelfTools,
    /// The timer's or stopwatch's card, open under the island.
    pub clock_card: Option<activities::Kind>,
    /// The shutdown countdown's card has the keyboard: any key stops it.
    pub closing_keys: bool,
    /// A finished download pulled off the island, for the loop to drag out.
    pub pill_drag: Option<std::path::PathBuf>,
    /// The microphone card's button: the mute it offered.
    pub mic_set: Option<bool>,
    /// Something outside the bar a click asked for; the shell does it (never in a game).
    pub open_out: Option<Outside>,
    pub swipe: Swipe,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Outside {
    /// The meeting's call link (checked again before it opens).
    Join(String),
    Clock,
    Weather,
    Downloads,
    Reveal(std::path::PathBuf),
    /// Windows' clipboard history, after a "Copied" pill.
    Clipboard,
    /// Explorer's copy progress window.
    CopyWindow,
    /// Steam's own downloads page.
    Steam,
    /// The Epic launcher's own window.
    Epic,
    /// The window an AI helper works in.
    Helper(glass_sys::ai_door::Window),
    /// ShareX, from the recording card.
    StopRecording,
    RecordingFolder,
}
/// V1 NowBar.Wheel: one touchpad swipe flips one activity (40 of small steps, locked until
/// 260 ms pass without one); a mouse notch is a gesture of its own.
#[derive(Default, Clone)]
pub struct Swipe {
    sum: i32,
    used: bool,
    last: u64,
}
impl Swipe {
    /// The turn to act on, if this step completes one.
    pub fn step(&mut self, delta: i16, now: u64) -> Option<i16> {
        if now >= self.last + 260 {
            (self.sum, self.used) = (0, false);
        }
        self.last = now;
        if delta.unsigned_abs() >= 120 {
            (self.sum, self.used) = (0, true);
            return Some(delta);
        }
        if self.used {
            return None;
        }
        self.sum += i32::from(delta);
        self.used = self.sum.abs() >= 40;
        self.used.then_some(delta)
    }
}
impl Interaction {
    pub fn playback(&mut self, previous: &Data, current: &Data, now: u64) {
        if current.title != previous.title || current.artist != previous.artist {
            let listening = std::mem::take(&mut self.player.listening);
            let hovered = self.player.hovered;
            self.player = Default::default();
            self.player.hovered = hovered;
            if listening::spotify(&current.media_id) && previous.media_id == current.media_id {
                self.player.listening = listening
            }
        }
        // Windows confirmed a play/pause: the click's at-once flip has done its job (V1 L57).
        if current.playing != previous.playing {
            self.player.toggle = false
        }
        if current.title.is_empty() {
            if !current.media_online {
                self.pinned = false;
            }
            self.over_card = false;
            if self.hover == Some(Route::Song) {
                self.hover = None
            }
            self.peek_until = 0;
            self.leave_until = 0;
        } else if current.playing
            && (!previous.playing
                || current.title != previous.title
                || current.artist != previous.artist
                || current.album != previous.album)
        {
            self.peek_until = now.saturating_add(3000);
        }
    }
    pub fn enter(&mut self, r: Option<Route>, now: u64) {
        if r == self.hover {
            return;
        }
        if self.hover == Some(Route::Song) && self.song_card(now) {
            self.leave_until = now + 360
        }
        self.returning = r == Some(Route::Song) && self.song_card(now);
        self.hover = r;
        self.behind = false;
        self.no_tip = false;
        self.entered = if self.returning {
            now.saturating_sub(420)
        } else {
            now
        };
    }
    /// A capture picker takes the pointer (B148). Its leave and release are not read while it
    /// is up, so what they end is ended here; a pinned card stays.
    pub fn picker_up(&mut self, now: u64) {
        self.enter(None, now);
        if std::mem::take(&mut self.over_card) {
            self.leave_until = now + 360;
        }
        self.pressed = None;
        self.player.seek = None;
        self.tray_drag = None;
    }
    /// Presenter mode each pass: the song card and FRIDAY's answer go, and none asked for meanwhile waits to
    /// open once the mode ends.
    pub fn present(&mut self, on: bool) {
        self.presenting = on;
        self.activities.presenting = on;
        if on {
            (self.pinned, self.over_card, self.returning) = (false, false, false);
            (self.leave_until, self.peek_until) = (0, 0);
            // (Its menu names the file.)
            self.tools = Default::default();
            self.activities.collapse_answer();
        }
    }
    /// Another activity, or its card, is in front of the song: a hover belongs to it. Without
    /// this the song card flashed up when that activity ended under the pointer.
    pub fn song_behind(&mut self) {
        self.behind = true;
        (self.over_card, self.returning) = (false, false);
        self.leave_until = 0;
    }
    pub fn song_card(&self, now: u64) -> bool {
        !self.presenting
            && (self.pinned
                || self.over_card
                || now < self.leave_until
                || (self.hover == Some(Route::Song)
                    && !self.behind
                    && (self.returning || now.saturating_sub(self.entered) >= 420)))
    }
    pub fn expanded(&self, now: u64) -> bool {
        self.hover == Some(Route::Song) || now < self.peek_until || self.song_card(now)
    }
    /// Settings > Focus "Open Focus": shows the card, never closes it.
    pub fn open_focus(&mut self) {
        self.pinned = false;
        self.leave_until = 0;
        self.card = Some(Route::Focus);
    }
    pub fn click(&mut self, s: &Settings, r: Route) {
        let r = s.route(r);
        // Using another menu puts the island's own cards away.
        (self.shelf, self.clock_card) = (false, None);
        // "Name only" (bar_left=name) still opens the app's menus under its name, as V1's name
        // click did; only App menus switched off keeps the name a label.
        if r == Route::App
            && matches!(
                s.options.get("app_menus").map(String::as_str),
                Some("0" | "off" | "false")
            )
        {
            self.card = None;
            return;
        }
        if r == Route::Song {
            self.pinned = !self.pinned;
            self.card = None;
            if !self.pinned {
                // Closed at once: neither the pointer still on the pill nor the leave delay
                // may bring the hover card back.
                (self.over_card, self.returning) = (false, false);
                (self.leave_until, self.hover) = (0, None);
            }
        } else {
            self.own_menu(r)
        }
    }
    /// An icon's own menu or flyout is up (or still coming, 1.5 s): the tray page and the inline
    /// icons stay while it is, instead of closing as for a click elsewhere (V1). At most 30 s.
    pub fn tray_held(&mut self, now: u64, up: impl FnOnce(&str) -> bool) -> bool {
        let held = self.tray_menu.as_ref().is_some_and(|(key, at)| {
            now < at.saturating_add(30_000) && (now < at.saturating_add(1500) || up(key))
        });
        if held {
            self.tray_until = self.tray_until.max(now + 600)
        } else {
            self.tray_menu = None
        }
        held
    }
    /// Item 120: the app's own window came forward, so the panel need not wait for it.
    pub fn tray_opened(&mut self, other_front: impl FnOnce() -> bool) {
        if self.tray_menu.is_some() && other_front() {
            self.tray_menu = None;
        }
    }
    /// A click on an inline tray icon.
    pub fn tray_clicked(&mut self, key: String, right: bool, now: u64) {
        // Refused over a game: no tray menu to wait for.
        if self.peek {
            return;
        }
        self.tray_before = glass_sys::desktop::front_window();
        self.tray_menu = Some((key, now));
        // The icon's own menu takes over from the bar's (V1). The More icons page stays
        // under it: closing it on a right-click read as the click being lost.
        if !(right && self.card == Some(Route::Tray)) {
            self.card = None;
        }
        self.pinned = false;
        self.no_tip = true;
    }
    /// Opens (or closes) the menu under an icon, whatever the icons are grouped into.
    pub fn own_menu(&mut self, r: Route) {
        (self.shelf, self.clock_card) = (false, None);
        self.pinned = false;
        self.leave_until = 0;
        self.no_tip = true;
        self.card = (self.card != Some(r)).then_some(r);
    }
    /// The pointer is on the right pill (status icons, chevron, clock) or a tray icon.
    pub fn over_right(&self) -> bool {
        self.tray_hover.is_some()
            || self.hover.is_some_and(|r| {
                r.status()
                    || matches!(
                        r,
                        Route::Tray
                            | Route::Focus
                            | Route::Clock
                            | Route::Notifications
                            | Route::Privacy
                    )
            })
    }
    pub fn next(&self, now: u64) -> Option<u64> {
        [
            self.peek_until,
            self.call_peek.next(),
            self.leave_until,
            self.tray_until,
            if self.hover.is_some() {
                self.entered + 420
            } else {
                0
            },
            if self.tray_hover.is_some() {
                self.tray_since + 420
            } else {
                0
            },
        ]
        .into_iter()
        .filter(|v| *v > now)
        .min()
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}
impl Rect {
    pub fn end(self) -> u32 {
        self.x + self.w
    }
    pub fn inset(self, dx: u32, dy: u32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            w: self.w.saturating_sub(2 * dx),
            h: self.h.saturating_sub(2 * dy),
        }
    }
    pub fn contains(self, x: u32, y: u32) -> bool {
        x >= self.x && y >= self.y && x < self.end() && y < self.y + self.h
    }
}
pub struct Placement {
    clock_second: u32,
    pub items: Vec<activities::Item>,
    pub toast: Option<(Rect, activities::Item)>,
    pub bubbles: Vec<Rect>,
    pub spread: usize,
    pub badge: Option<Rect>,
    pub width: u32,
    pub height: u32,
    pub left: Rect,
    pub music: Rect,
    pub right: Rect,
    pub icons: Vec<(Route, Rect)>,
    pub hit: Vec<(Route, Rect)>,
    pub app_width: u32,
    pub clock: Vec<(usize, String, Rect)>,
    pub full: bool,
    pub menu: bool,
    pub menu_bounds: Vec<Rect>,
    pub status: Rect,
    /// Inline tray icons (V1's tray pill), in `Data::tray` order; region ids [`TRAY_ID`]+i.
    pub tray: Vec<Rect>,
    pub uncovered: bool,
    /// Compositor rings the island painted (key, progress, colour, clock-driven).
    pub rings: Vec<(usize, f32, u32, bool)>,
    /// The island's glow, for [`Interaction::glow`] at the next redraw.
    pub glow: draw::Glow,
}
impl Placement {
    pub fn alternate(&self) -> Option<&activities::Item> {
        self.items
            .first()
            .filter(|item| item.kind != activities::Kind::Music)
    }
    /// Status icons the settings ask for that had no room (the tray page offers them).
    pub fn hidden(&self, s: &Settings) -> Vec<Route> {
        s.indicators
            .iter()
            .copied()
            .filter(|r| !self.icons.iter().any(|(k, _)| k == r))
            .collect()
    }
    pub fn rect(&self, r: Route) -> Option<Rect> {
        self.hit.iter().find(|(k, _)| *k == r).map(|p| p.1)
    }
    pub fn regions(&self) -> impl Iterator<Item = (Route, Rect)> + '_ {
        self.hit.iter().map(|&(route, mut b)| {
            if let Some((first, _)) = self.icons.first()
                && route == *first
                && self.tray.is_empty()
            {
                b.w += b.x - self.right.x;
                b.x = self.right.x;
            }
            if route == Route::App {
                let x = if [Route::Logo, Route::Search, Route::Grab]
                    .iter()
                    .all(|r| self.rect(*r).is_none())
                {
                    self.left.x
                } else {
                    b.x
                };
                b.w = self.left.end().saturating_sub(x).max(b.w);
                b.x = x;
            }
            (route, b)
        })
    }
    pub fn at(&self, x: u32, y: u32) -> Option<Route> {
        self.regions().find(|(_, b)| b.contains(x, y)).map(|p| p.0)
    }
}
pub fn fit(width: u32, room: u32) -> u32 {
    width.min(200).min(room)
}
const EDGE: u32 = 8;
const GAP: u32 = 8;
/// Region ids of the inline tray icons (after the activity bubbles' 130..=136).
pub const TRAY_ID: usize = 160;
/// At most this many inline; the rest stay behind the chevron (V1 showed one row too).
pub const TRAY_MAX: usize = 6;
const TRAY_CELL: u32 = 24;
/// Set on the narrowed settings when status icons had no room (they need the chevron's page).
const SQUEEZED: &str = "_tray_squeezed";
/// The bar is too narrow for the Focus icon beside the others.
const NO_FOCUS: &str = "_focus_squeezed";
/// Too narrow for the Grab button: it goes before Focus.
/// How many tray icons show inline: "Tray icons: Always", or "On hover" while the right
/// pill is hovered (V1 TrayPill); "Off": none (the chevron's page still has them).
pub fn tray_inline(s: &Settings, d: &Data, ui: &Interaction, now: u64) -> usize {
    let on = match s.options.get("bar_tray").map(String::as_str) {
        Some("always") => true,
        // (Out while the chevron's page is open: it lists only the rest.)
        Some("hover") => tray_revealed(ui, now),
        _ => false,
    };
    if on {
        tray_kept(s, &d.tray).min(TRAY_MAX)
    } else {
        0
    }
}
/// "On hover" (V1 TrayPill): the tray's bubble shows while the right side is hovered, 600 ms
/// after, and while its More icons page is open.
fn tray_revealed(ui: &Interaction, now: u64) -> bool {
    ui.tray_until > now || ui.over_right() || ui.card == Some(Route::Tray)
}
/// Inside the tray's own bubble, before the first and after the last icon: with a cell's own
/// 4 DIP the icons' ink stays 8 DIP from its edge.
pub(crate) const TRAY_PAD: u32 = 4;
/// Inside the app name's bubble, before its icon and after its name.
pub(crate) const APP_PAD: u32 = 8;
/// The exe file names a V1 tray setting lists ('|'), lower case.
fn tray_names(s: &Settings, key: &str) -> Vec<String> {
    let v = s.options.get(key).map_or("", String::as_str);
    v.split('|')
        .filter(|n| !n.is_empty())
        .map(str::to_lowercase)
        .collect()
}
fn tray_file(exe: &str) -> String {
    exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_owned()
}
/// An app unpinned from the bar (`tray_hidden`, V1): its icon waits behind the chevron.
pub fn tray_tucked(s: &Settings, exe: &str) -> bool {
    tray_names(s, "tray_hidden").contains(&tray_file(exe).to_lowercase())
}
/// Pinned apps first, then the rest, the unpinned ones last; each in their own order.
pub fn tray_sorted(
    s: &Settings,
    mut icons: Vec<glass_sys::controls::tray::Icon>,
) -> Vec<glass_sys::controls::tray::Icon> {
    let pins = tray_names(s, "tray_pins");
    icons.sort_by_key(|i| {
        let pinned = pins.contains(&tray_file(&i.exe).to_lowercase());
        (tray_tucked(s, &i.exe), !pinned)
    });
    icons
}
/// How many of [`tray_sorted`]'s icons may show in the bar.
pub fn tray_kept(s: &Settings, icons: &[glass_sys::controls::tray::Icon]) -> usize {
    icons.iter().take_while(|i| !tray_tucked(s, &i.exe)).count()
}
/// The new `tray_pins` and `tray_hidden` after pinning (true) or unpinning an app's icon
/// (V1 PinTray: file names, '|').
pub fn tray_pin(s: &Settings, exe: &str, on: bool) -> (String, String) {
    let file = tray_file(exe);
    let lower = file.to_lowercase();
    let list = |key: &str, add: bool| {
        let v = s.options.get(key).map_or("", String::as_str);
        let mut names: Vec<&str> = v
            .split('|')
            .filter(|n| !n.is_empty() && n.to_lowercase() != lower)
            .collect();
        if add && !file.is_empty() {
            names.push(&file);
        }
        names.join("|")
    };
    (list("tray_pins", on), list("tray_hidden", !on))
}
// A six-DIP slim bar cannot contain a legible eight-DIP text line.
fn inside_percent(s: &Settings) -> bool {
    s.inside && s.battery_style != BatteryStyle::Slim
}
/// V1 shows the bolt on mains, even while a charge cap pauses the cell.
/// Keep its 8 DIP glyph and 2 DIP gap outside the battery fill and percentage.
fn bolt_slot(d: &Data) -> u32 {
    if d.ac || d.charging { 10 } else { 0 }
}
// Two DIP trail the battery nub inside its hit cell.
const CLOCK_GAP: u32 = 10;
/// "Status bubbles": the room between two bubbles, and inside each bubble's ends (with a
/// cell's own 4 DIP the icons' ink stays 10 DIP from the edge).
pub(crate) const BUBBLE_GAP: u32 = 8;
/// Between the island and its side bubbles.
pub(crate) const SIDE_GAP: u32 = 5;
pub(crate) const BUBBLE_PAD: u32 = 8;
const ART: u32 = 11;
const GLYPH: u32 = 10;
const END: u32 = 11;
/// Where a card hangs.
/// The Focus card hangs under its own icon while a mode is on; without one it hangs under the
/// status icons, else the clock.
/// A status menu opened from the island hangs under it when its icon has no room.
pub(crate) fn anchor(layout: &Placement, route: Route) -> Option<Rect> {
    layout
        .rect(route)
        .or_else(|| {
            (route == Route::Focus).then_some(())?;
            [Route::Center, Route::Clock, Route::Notifications]
                .into_iter()
                .find_map(|r| layout.rect(r))
        })
        .or_else(|| {
            let page = route.status() || route == Route::Clock;
            (page && layout.music.w > 0).then_some(layout.music)
        })
}
pub fn arrange(
    width: u32,
    s: &Settings,
    d: &Data,
    time: Time,
    ui: &Interaction,
    now: u64,
    measure: impl Fn(&str, bool) -> u32,
) -> Result<Placement> {
    arrange_measured(width, s, d, time, ui, now, measure, [0; 6])
}
#[allow(clippy::too_many_arguments)]
fn arrange_measured(
    width: u32,
    s: &Settings,
    d: &Data,
    time: Time,
    ui: &Interaction,
    now: u64,
    measure: impl Fn(&str, bool) -> u32,
    status_ink: [u32; 6],
) -> Result<Placement> {
    if !(320..=8192).contains(&width) {
        return Err("unsupported width".into());
    }
    let height = s.height(d.maximized);
    let ph = s.pill();
    let y = (height - ph) / 2;
    let dims = |x, w| Rect { x, y, w, h: ph };
    let hit_box = |x, w| {
        let h = ph.max(24);
        Rect {
            x,
            y: (height - h) / 2,
            w,
            h,
        }
    };
    let mut clock = Vec::new();
    let mut clock_width = 0;
    let mut prev = 0;
    let mut format = s.clock.clone();
    if width < 680 {
        format.weekday = Length::Off;
        format.year = false;
        format.month = Length::Off;
        format.day = false
    }
    for (key, label) in clock_parts(&format, time) {
        let digits = (310..320).contains(&key);
        if clock_width > 0 && (!digits || !(310..320).contains(&prev)) {
            clock_width += if (key < 310) != (prev < 310) { 5 } else { 3 }
        }
        let w = if digits && label != ":" {
            measure("8", false).max(measure(&label, false))
        } else {
            measure(&label, false)
        };
        clock.push((key, label, dims(clock_width, w)));
        clock_width += w;
        prev = key;
    }
    let inline = tray_inline(s, d, ui, now);
    let hover_mode = s.options.get("bar_tray").is_some_and(|v| v == "hover");
    let mut icons = Vec::new();
    // The chevron: for icons that don't fit inline and status icons without room. On hover
    // (V1 TrayPill) it comes out with the icons, in their bubble, only while revealed.
    let squeezed = s.options.contains_key(SQUEEZED);
    let chevron = (s.tray || d.overflow)
        && (squeezed || inline < d.tray.len())
        && (!hover_mode || squeezed || tray_revealed(ui, now));
    if chevron {
        icons.push(Route::Tray)
    }
    // The tray's bubble: its icons and the chevron, apart from the status icons.
    let tray_bubble = inline > 0 || chevron;
    let focus = d.focus.is_some() && !s.options.contains_key(NO_FOCUS);
    if focus {
        icons.push(Route::Focus)
    }
    icons.extend(s.indicators.iter().copied());
    if s.separate || s.indicators.is_empty() {
        icons.push(Route::Center)
    }
    let bubbles = s.enabled(BUBBLES) && !s.full(d.maximized);
    // The status icons share one bubble (Control Center); the rest are bubbles of their own.
    let shared = !s.separate && !s.indicators.is_empty();
    let alone = |r: Route| !(shared && r.status());
    let mut grouped = false;
    let mut cells = Vec::new();
    let pad = if tray_bubble { TRAY_PAD } else { 0 };
    let mut tray: Vec<Rect> = (0..inline as u32)
        .map(|i| dims(pad + i * TRAY_CELL, TRAY_CELL))
        .collect();
    let inline_width = inline as u32 * TRAY_CELL;
    let mut icon_width = pad + inline_width;
    // (Status bubbles add their own gap before the next bubble.)
    let tray_end = TRAY_PAD + if bubbles { 0 } else { BUBBLE_GAP };
    if tray_bubble && !chevron {
        icon_width += tray_end
    }
    for route in icons {
        let w = match route {
            Route::Battery => {
                32 + bolt_slot(d)
                    + if s.show_percent(d) && !inside_percent(s) {
                        measure(&format!("{}%", d.battery.unwrap_or(0)), false) + 4
                    } else {
                        0
                    }
            }
            _ => 24,
        };
        let w = if let Some(&measured) = status_ink.get(route as usize).filter(|&&n| n != 0) {
            measured + 9
        } else {
            w
        };
        if bubbles && route != Route::Tray && (alone(route) || !grouped) {
            // A new bubble: the gap after the one before, then its own end room.
            if icon_width > 0 {
                icon_width += BUBBLE_GAP
            }
            icon_width += BUBBLE_PAD;
        }
        cells.push((route, dims(icon_width, w)));
        icon_width += w;
        if route == Route::Tray {
            // The tray bubble ends here; the status icons start a bubble gap later.
            icon_width += tray_end;
            continue;
        }
        if bubbles && alone(route) {
            icon_width += BUBBLE_PAD
        }
        grouped = !alone(route);
    }
    if bubbles && grouped {
        icon_width += BUBBLE_PAD
    }
    let clock_gap = CLOCK_GAP + if bubbles { BUBBLE_GAP } else { 0 };
    let dots = if s.privacy {
        // (a muted mic shows the crossed-out mic instead of its orange dot)
        (u32::from(d.mic && !d.mic_muted) + u32::from(d.camera)) * 10
            + u32::from(d.mic_muted) * MUTED_MIC
    } else {
        0
    };
    let inset = 6;
    let sensor = if dots > 0 { (dots + 10).max(24) } else { 0 };
    let right_width = inset + sensor + icon_width + clock_gap + clock_width + END;
    if right_width + 2 * EDGE > width {
        let mut fewer = s.clone();
        if inline > 0 || !focus {
            fewer.options.insert(SQUEEZED.into(), "1".into());
        }
        if inline > 0 {
            // Collapse inline apps first. Hover is not a smaller layout while
            // the pointer is still on the right or the tray page is open.
            fewer.options.insert("bar_tray".into(), "off".into());
            fewer.tray = true;
        } else if focus {
            fewer.options.insert(NO_FOCUS.into(), "1".into());
        } else if let Some(i) = fewer.indicators.iter().position(|r| *r != Route::Battery) {
            fewer.indicators.remove(i);
            fewer.tray = true;
        } else if !fewer.indicators.is_empty() {
            fewer.indicators.clear();
            fewer.tray = true
        } else {
            return Err("status overflow".into());
        }
        return arrange_measured(width, &fewer, d, time, ui, now, measure, status_ink);
    }
    let right = dims(width - EDGE - right_width, right_width);
    let mut hit = Vec::new();
    let start = right.x + inset;
    for rect in &mut tray {
        rect.x += start;
    }
    for (route, rect) in &mut cells {
        rect.x += start;
        hit.push((
            *route,
            if bubbles && alone(*route) {
                hit_box(rect.x - BUBBLE_PAD, rect.w + 2 * BUBBLE_PAD)
            } else {
                hit_box(
                    rect.x.saturating_sub(24u32.saturating_sub(rect.w) / 2),
                    rect.w.max(24),
                )
            },
        ));
    }
    let tray_width = if tray_bubble {
        pad + inline_width + if chevron { 24 } else { 0 } + TRAY_PAD + BUBBLE_GAP
    } else {
        0
    };
    let grouped = cells.iter().filter(|c| !alone(c.0)).map(|c| c.1);
    let status = match (bubbles, grouped.clone().next(), grouped.clone().next_back()) {
        (true, Some(a), Some(b)) => dims(a.x - BUBBLE_PAD, b.end() + 2 * BUBBLE_PAD - a.x),
        _ => {
            // (Focus comes before the shared icons, outside their wash.)
            let own = tray_width + 24 * u32::from(focus);
            dims(start + own, icon_width - own)
        }
    };
    if !s.separate && !s.indicators.is_empty() {
        hit.push((Route::Center, hit_box(status.x, status.w)))
    }
    let clock_x = start + icon_width + clock_gap + sensor;
    if sensor != 0 {
        hit.push((Route::Privacy, hit_box(clock_x - 10 - sensor, sensor)));
    }
    for (_, _, b) in &mut clock {
        b.x += clock_x
    }
    // Group measured glyphs, including seconds and AM/PM, in either date order.
    let mut left = clock_x - 10;
    for (i, (key, _, cell)) in clock.iter().enumerate() {
        let date = *key < 310;
        let end = match clock.get(i + 1) {
            Some((k, _, _)) if (*k < 310) == date => continue,
            Some((_, _, next)) => u32::midpoint(cell.end(), next.x),
            None => right.end(),
        };
        hit.push((
            if date {
                Route::Clock
            } else {
                Route::Notifications
            },
            hit_box(left, end - left),
        ));
        left = end;
    }
    let a = if s.compact { 16 } else { 18 };
    let min_music =
        ART + if d.presenting || s.options.get("island_song_icon").is_some_and(|v| v == "eq") {
            0
        } else {
            a + 6
        } + 18
            + END;
    let available = right.x.saturating_sub(EDGE + 2 * GAP);
    use activities::Kind::*;
    let mut items = ui.activities.ordered(&s.live, d, now);
    if !s.song || d.title.is_empty() {
        items.retain(|item| item.kind != Music);
    }
    let song = !items.is_empty() && available >= min_music + 48;
    let notice = ui.activities.toast(&s.live, now);
    let space = available.saturating_sub(48 + if song { min_music + GAP } else { 0 });
    let notice_w = notice
        .as_ref()
        .filter(|_| space >= 60)
        .map_or(0, |item| (measure(&item.label, true) + 45).min(space));
    let available = if song && notice_w > 0 {
        available - notice_w - GAP
    } else {
        available
    };
    let edge = EDGE + 2 * GAP + available;
    let mut desired = min_music;
    if let Some(item) = items.first().filter(|item| item.kind != Music) {
        let dot = item.friday == Some(friday::Phase::Down) && s.live.friday.down_dot;
        desired = if dot {
            // A bubble: ring only (FRIDAY's dot style).
            ph.saturating_sub(45)
        } else {
            let large = item.kind == Friday && s.live.friday.large;
            let measured = measure(&item.label, true);
            let text = if large {
                measured.saturating_add(48).clamp(168, 300)
            } else {
                // Alive 12's line is long and short-lived; `available` still bounds it.
                measured.min(if matches!(item.kind, Notice | Job | Closing) {
                    420
                } else {
                    220
                })
            };
            text + draw::dots_room(item.dots)
        } + match item.kind {
            Timer if matches!(item.countdown, Some(1..=10)) => 58,
            Charging => 64,
            Battery => 53,
            Port => 45 + glass_ui::LAPTOP_SIDE.0 - 18,
            Unplugged => 45 + draw::UNPLUGGED_ROOM,
            Calendar if s.live.mirror_chip => 45 + draw::CHIP_ROOM,
            Friday | Speak => {
                45 + item
                    .friday
                    .map_or(0, |ph| friday::extra(ph, &s.live.friday))
            }
            _ => 45,
        };
    } else if !d.presenting && (ui.expanded(now) || s.detail) {
        desired += 8 + measure(&d.title, true).min(200);
        if !d.artist.is_empty() {
            desired += 14 + measure(&d.artist, false).min(100)
        }
        // With bars for the icon the words need 6 more than `min_music` leaves them.
        if s.options.get("island_song_icon").is_some_and(|v| v == "eq") {
            desired += 6;
        }
    }
    // Keep a contiguous hit strip across the gaps, without expanding the painted shapes.
    let stride = ph + SIDE_GAP;
    let count = items
        .len()
        .saturating_sub(1)
        .min(Route::SIDE.len())
        .min((available.saturating_sub(48 + min_music) / stride) as usize);
    let mut spread = if ui.fan { count } else { count.min(1) };
    let badge_width = loop {
        let extra = items.len().saturating_sub(1 + spread);
        if extra == 0 || spread == 0 {
            break 0;
        }
        let width = (measure(&format!("+{extra}"), true) + 10).max(ph) + SIDE_GAP;
        if available >= min_music + 48 + stride * spread as u32 + width {
            break width;
        }
        if spread == 1 {
            break 0;
        }
        spread -= 1;
    };
    let reserve = stride * spread as u32 + badge_width;
    let mw = if song {
        desired.min(available - 48 - reserve)
    } else {
        0
    };
    let music_x = if song {
        let center = ((width - mw) / 2).clamp(EDGE + 48 + GAP, edge - GAP - mw - reserve);
        // Reserve the normal app/menu footprint on narrow displays. Move the
        // whole activity group so paint, anchors and hit targets stay in sync.
        if items
            .iter()
            .take(1 + spread)
            .any(|item| item.kind == Friday)
        {
            match s.options.get("companion_position").map(String::as_str) {
                Some("left") => {
                    center.min((width / 4).saturating_sub(mw / 2).max(EDGE + GAP + 320))
                }
                Some("right") => edge - GAP - mw - reserve,
                _ => center,
            }
        } else {
            center
        }
    } else {
        0
    };
    let music = dims(music_x, mw);
    if song {
        hit.push((Route::Song, hit_box(music.x, mw)))
    }
    let mut bubbles = Vec::with_capacity(count);
    for (i, route) in Route::SIDE.iter().copied().enumerate().take(count) {
        let x = music.end() + SIDE_GAP + stride * i.min(spread - 1) as u32;
        bubbles.push(dims(x, ph));
        if i < spread {
            let tail = if i + 1 == spread { badge_width } else { 0 };
            hit.push((route, hit_box(x - SIDE_GAP, stride + tail)));
        }
    }
    let badge = (badge_width != 0).then(|| dims(music.end() + stride * spread as u32, badge_width));
    let toast = notice.filter(|_| notice_w > 0).map(|item| {
        let x = if song {
            music.end() + reserve + GAP
        } else {
            ((width - notice_w) / 2).clamp(EDGE + 48 + GAP, right.x - GAP - notice_w)
        };
        (dims(x, notice_w), item)
    });
    let start = if song {
        music.x
    } else {
        toast.as_ref().map_or(right.x, |(r, _)| r.x)
    };
    let room = start.saturating_sub(EDGE + GAP);
    let mut x = EDGE + GLYPH;
    if s.logo && room >= 80 {
        hit.push((Route::Logo, hit_box(x, 24)));
        x += 28
    }
    if s.search && room >= 114 {
        hit.push((Route::Search, hit_box(x, 24)));
        x += 28
    }
    // Beside Search, and only where the companion is installed.
    if d.grab && room >= 142 {
        hit.push((Route::Grab, hit_box(x, 24)));
        x += 28
    }
    let app_start = x;
    let app_icon = if s.app_icon { 20 } else { 0 };
    // Room inside the app's hover/press bubble at both ends (the icon never at its edge).
    let pad = if s.app || s.app_icon { APP_PAD } else { 0 };
    let used = x - EDGE + app_icon + END + 2 * pad;
    let app_width = if s.app {
        fit(measure(&d.app, true), room.saturating_sub(used))
    } else {
        0
    };
    x += pad + app_icon + app_width + pad;
    let mut menu_bounds = Vec::new();
    if s.menus {
        for name in d.menu_labels.iter().take(6) {
            let w = measure(name, false).min(90) + 10;
            if x - EDGE + w + END > room {
                break;
            }
            menu_bounds.push(dims(x, w));
            x += w
        }
    }
    let menu = !menu_bounds.is_empty();
    let left = dims(EDGE, (x - EDGE + END).min(room));
    if x > app_start && left.w >= 44 && app_start + 24 <= left.end() {
        hit.push((Route::App, hit_box(app_start, (x - app_start).max(24))))
    }
    Ok(Placement {
        clock_second: u32::from(time.hour) * 3600
            + u32::from(time.minute) * 60
            + u32::from(time.second),
        items,
        toast,
        bubbles,
        spread,
        badge,
        width,
        height,
        left,
        music,
        right,
        icons: cells,
        hit,
        app_width,
        clock,
        full: s.full(d.maximized),
        menu,
        menu_bounds,
        status,
        tray,
        uncovered: !song && !d.title.is_empty(),
        rings: Vec::new(),
        glow: Default::default(),
    })
}

#[test]
fn the_greeting_is_not_cut_on_the_island() -> Result<()> {
    let mut h = Interaction::default();
    let d = Data {
        battery: Some(82),
        ..Data::fixture(false)
    };
    h.activities.greet(&d, 8 * 60, 0);
    let line = "Good morning · no meetings · 82%";
    let measure = |t: &str, _: bool| t.chars().count() as u32 * 9;
    let s = Settings::default();
    let p = arrange(1440, &s, &d, Time::SAMPLE, &h, 0, measure)?;
    assert!(
        p.music.w >= measure(line, true) + 45,
        "{} holds {line}",
        p.music.w
    );
    Ok(())
}
#[test]
fn a_song_change_keeps_the_hovered_button() {
    let mut h = Interaction::default();
    h.player.hovered = Some(862);
    let song = Data {
        title: "Next".into(),
        ..Default::default()
    };
    h.playback(&Data::default(), &song, 0);
    assert_eq!(h.player.hovered, Some(862));
}
#[cfg(test)]
mod tests {
    use super::*;
    fn text(t: &str, _: bool) -> u32 {
        (t.chars().count() * 7) as u32
    }
    #[test]
    fn companion_positions_preserve_hit_geometry() -> Result<()> {
        for width in [640, 720, 1440, 1920] {
            for split in [false, true] {
                let d = Data::fixture(split);
                let mut positions = Vec::new();
                for choice in ["left", "center", "right", "unknown"] {
                    let s = config::settings(
                        [
                            ("companion_position".into(), choice.into()),
                            (
                                "friday_look".into(),
                                if split { "split" } else { "ring" }.into(),
                            ),
                        ]
                        .into_iter()
                        .collect(),
                    );
                    let h = Interaction {
                        activities: activities::Deck::preview("friday", 0),
                        ..Default::default()
                    };
                    let p = arrange(width, &s, &d, Time::SAMPLE, &h, 0, text)?;
                    if p.music.w > 0 {
                        assert!(p.left.end() + GAP <= p.music.x);
                        assert!(p.music.end() + GAP <= p.right.x);
                        for b in &p.bubbles {
                            assert!(b.end() + GAP <= p.right.x);
                        }
                    }
                    positions.push(p.music.x);
                }
                assert_eq!(positions[1], positions[3]);
                if width >= 1440 {
                    assert!(
                        positions[0] < positions[1] && positions[1] < positions[2],
                        "{positions:?}"
                    );
                }
            }
        }
        Ok(())
    }
    #[test]
    fn size_and_spacing() -> Result<()> {
        for separate in [false, true] {
            for compact in [false, true] {
                for looks in 0..32 {
                    for song in [true, false] {
                        let s = Settings {
                            looks,
                            separate,
                            compact,
                            ..Default::default()
                        };
                        let data = Data {
                            app: "Long title ".repeat(90),
                            ..Data::fixture(song)
                        };
                        for width in [640, 960, 1280, 1440, 1920] {
                            for hover in [None, Some(Route::Song)] {
                                let h = Interaction {
                                    hover,
                                    ..Default::default()
                                };
                                let p = arrange(width, &s, &data, Time::SAMPLE, &h, 0, text)?;
                                assert_eq!(p.height, if compact { 28 } else { 32 });
                                assert_eq!(p.right.y, 3);
                                assert_eq!(p.right.end(), width - 8);
                                assert!(p.app_width <= 200);
                                assert!(p.left.end() + 8 <= p.right.x);
                                if song && p.music.w > 0 {
                                    assert!(
                                        p.left.end() + 8 <= p.music.x
                                            && p.music.end() + 8 <= p.right.x
                                    );
                                    if width >= 1280 {
                                        assert!(width.abs_diff(p.music.x * 2 + p.music.w) <= 1);
                                    }
                                }
                                for (_, b) in &p.hit {
                                    assert!(
                                        b.w >= 24
                                            && b.h >= 24
                                            && b.end() <= width
                                            && b.y + b.h <= p.height
                                    )
                                }
                                let a = p.rect(Route::Sound).expect("cell");
                                let r = p.at(a.x + 1, 10).expect("route");
                                assert_eq!(
                                    s.route(r),
                                    if separate {
                                        Route::Sound
                                    } else {
                                        Route::Center
                                    }
                                );
                                if !separate {
                                    assert_eq!(
                                        p.at(a.end() + 1, 10).map(|r| s.route(r)),
                                        Some(Route::Center)
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
    #[test]
    fn privacy_and_clock_keep_separate_targets() -> Result<()> {
        for date_first in [true, false] {
            let mut s = Settings::default();
            s.clock.date_first = date_first;
            s.clock.seconds = true;
            s.clock.h24 = false;
            s.clock.ampm = true;
            let d = Data {
                mic: true,
                mic_apps: "Chrome".into(),
                ..Data::fixture(true)
            };
            assert!(d.tooltip(Route::Privacy).contains("Chrome"));
            for width in [1440, 640] {
                let p = arrange(
                    width,
                    &s,
                    &d,
                    Time::SAMPLE,
                    &Interaction::default(),
                    0,
                    text,
                )?;
                let sensor = p.rect(Route::Privacy).expect("active microphone region");
                assert!(sensor.x >= p.status.end() && sensor.w >= 24);
                assert_eq!(p.at(sensor.x + 1, sensor.y + 5), Some(Route::Privacy));
                assert_eq!(p.rect(Route::Clock).is_some(), width == 1440);
                for (key, _, cell) in &p.clock {
                    assert_eq!(
                        p.at(cell.x + cell.w / 2, cell.y + 5),
                        Some(if *key < 310 {
                            Route::Clock
                        } else {
                            Route::Notifications
                        })
                    );
                }
            }
        }
        Ok(())
    }
    #[test]
    fn narrow_bar_stays_usable() -> Result<()> {
        let s = Settings {
            clock: Clock {
                seconds: true,
                ampm: true,
                ..Default::default()
            },
            separate: true,
            tray: true,
            ..Default::default()
        };
        let p = arrange(
            320,
            &s,
            &Data {
                mic: true,
                camera: true,
                ..Data::fixture(true)
            },
            Time::SAMPLE,
            &Interaction::default(),
            0,
            text,
        )?;
        assert!(p.rect(Route::Center).is_some());
        // No app icons here: the chevron shows only for status icons without room.
        assert_eq!(p.rect(Route::Tray).is_some(), !p.hidden(&s).is_empty());
        assert!(p.right.end() <= 320);
        Ok(())
    }
    #[test]
    fn a_tray_icons_menu_keeps_the_tray_open_until_it_ends() {
        let mut h = Interaction {
            tray_menu: Some(("app".into(), 1000)),
            ..Default::default()
        };
        // The app's menu is still coming: held without asking.
        assert!(h.tray_held(1200, |_| panic!("not asked yet")));
        // Its menu (or hidden menu owner, or flyout) has the front: held, inline icons stay.
        assert!(h.tray_held(5000, |k| k == "app") && h.tray_until == 5600);
        // The menu ended (a pick opened the app's window, or another app came forward).
        assert!(!h.tray_held(6000, |_| false) && h.tray_menu.is_none());
        assert!(
            !h.tray_held(6100, |_| true),
            "nothing clicked: nothing held"
        );
        // Never longer than 30 s.
        h.tray_menu = Some(("app".into(), 0));
        assert!(!h.tray_held(30_000, |_| true));
    }
    #[test]
    fn inline_tray_count_for_always_hover_never_and_the_open_page() {
        let mut d = Data::fixture(false);
        let icon = glass_sys::controls::tray::Icon {
            key: String::new(),
            tip: String::new(),
            exe: String::new(),
            image: None,
            inverted: None,
        };
        let mode = |v: &str| config::settings([("bar_tray".into(), v.into())].into());
        let mut h = Interaction::default();
        for (n, want) in [(3, 3), (9, TRAY_MAX)] {
            d.tray = vec![icon.clone(); n];
            assert_eq!(tray_inline(&mode("always"), &d, &h, 0), want);
            assert_eq!(tray_inline(&mode("never"), &d, &h, 0), 0);
            h.card = None;
            assert_eq!(tray_inline(&mode("hover"), &d, &h, 0), 0);
            // The chevron's page open: the inline icons are out, so the page lists the rest.
            h.card = Some(Route::Tray);
            assert_eq!(tray_inline(&mode("hover"), &d, &h, 0), want);
        }
    }
    #[test]
    fn disabled_app_menus_never_open() {
        let mut h = Interaction::default();
        h.click(
            &config::settings([("app_menus".into(), "0".into())].into()),
            Route::App,
        );
        assert!(h.card.is_none());
        // The owner's "Name only" left island: the name click still opens the app's menus.
        let name_only = config::settings([("bar_left".into(), "name".into())].into());
        assert!(!name_only.menus);
        h.click(&name_only, Route::App);
        assert_eq!(h.card, Some(Route::App));
    }
    #[test]
    fn unplugged_and_ac_limit() -> Result<()> {
        let mut d = Data::fixture(true);
        d.charging = false;
        let s = Settings::default();
        let width = |d: &Data| -> Result<u32> {
            Ok(
                arrange(1440, &s, d, Time::SAMPLE, &Interaction::default(), 0, text)?
                    .rect(Route::Battery)
                    .ok_or("missing battery")?
                    .w,
            )
        };
        let plugged = width(&d)?;
        assert!(
            d.tooltip(Route::Battery)
                .contains("Plugged in \u{b7} not charging")
        );
        d.ac = false;
        d.on_battery = true;
        assert_eq!(plugged, width(&d)? + 10);
        d.charging = true;
        assert_eq!(plugged, width(&d)?);
        d.charging = false;
        let mut h = Interaction {
            pinned: true,
            ..Default::default()
        };
        let mut blank = Data {
            media_online: true,
            ..Default::default()
        };
        h.playback(&d, &blank, 1200);
        assert!(h.pinned);
        blank.media_online = false;
        h.playback(&d, &blank, 1600);
        assert!(!h.pinned);
        Ok(())
    }
    #[test]
    fn a_picker_ends_what_the_pointer_held() {
        let mut h = Interaction {
            over_card: true,
            hover: Some(Route::Song),
            pressed: Some(Route::Song),
            tray_drag: Some((1, 2, 3)),
            ..Default::default()
        };
        h.player.seek = Some(1);
        h.picker_up(100);
        assert!(!h.over_card && h.pressed.is_none() && h.tray_drag.is_none());
        assert!(h.player.seek.is_none());
        assert!(h.song_card(101) && !h.song_card(460), "the card closes");
    }
    #[test]
    fn returning_card_and_battery_threshold() {
        let mut h = Interaction {
            over_card: true,
            hover: Some(Route::Song),
            ..Default::default()
        };
        h.enter(None, 0);
        h.over_card = false;
        h.enter(Some(Route::Song), 100);
        assert!(h.song_card(400));
        h.enter(None, 500);
        let mut d = Data::fixture(false);
        let s = config::settings([("bar_battery_text".into(), "low".into())].into());
        for (p, charging, expected) in [
            (19, false, true),
            (20, false, false),
            (1, true, false),
            (80, false, false),
        ] {
            d.battery = Some(p);
            d.charging = charging;
            assert_eq!(s.show_percent(&d), expected);
        }
        assert!(!config::settings(Default::default()).show_percent(&d));
    }
    #[test]
    fn battery_bands() {
        for (p, segments, b) in [
            (0, 0, Level::Low),
            (19, 1, Level::Low),
            (20, 1, Level::Low),
            (21, 2, Level::Warning),
            (39, 2, Level::Warning),
            (40, 2, Level::Warning),
            (41, 3, Level::Normal),
            (100, 5, Level::Normal),
        ] {
            assert_eq!(battery(Some(p)), (segments, b))
        }
        assert_eq!(battery(None), (0, Level::Unknown));
    }
    #[test]
    fn all_clock_formats() {
        for weekday in [Length::Off, Length::Short, Length::Long] {
            for month in [Length::Off, Length::Short, Length::Long] {
                for flags in 0..64 {
                    let on = |bit: u32| flags & (1i32 << bit) != 0;
                    let c = Clock {
                        weekday,
                        month,
                        day: on(0),
                        year: on(1),
                        ampm: on(2),
                        seconds: on(3),
                        date_first: on(4),
                        h24: on(5),
                    };
                    let parts = clock_parts(&c, Time::SAMPLE);
                    assert!(parts.iter().all(|(_, t)| !t.is_empty() && t.trim() == t));
                    let time = parts
                        .iter()
                        .filter(|(k, _)| (310..320).contains(k))
                        .map(|(_, s)| s.as_str())
                        .collect::<String>();
                    assert_eq!(
                        time,
                        format!(
                            "{}:25{}",
                            if c.h24 { "14" } else { "2" },
                            if c.seconds { ":09" } else { "" }
                        )
                    );
                    for (k, expected) in [
                        (300, weekday != Length::Off),
                        (301, c.day),
                        (302, month != Length::Off),
                        (303, c.year),
                        (320, c.ampm && !c.h24),
                    ] {
                        assert_eq!(parts.iter().any(|p| p.0 == k), expected);
                    }
                }
            }
        }
    }
    #[test]
    fn overlapping_music_states() {
        let mut h = Interaction::default();
        let s = Settings::default();
        let song = Data::fixture(true);
        h.playback(&Data::default(), &song, 100);
        assert!(h.expanded(3099));
        assert!(!h.expanded(3100));
        h.enter(Some(Route::Song), 3200);
        assert!(!h.song_card(3619));
        assert!(h.song_card(3620));
        h.click(&s, Route::Song);
        h.enter(None, 3700);
        assert!(h.song_card(5000));
        h.click(&s, Route::Song);
        assert!(!h.song_card(5000));
        let paused = Data {
            playing: false,
            ..song.clone()
        };
        h.playback(&paused, &song, 5000);
        h.playback(&song, &song, 6000);
        assert!(h.expanded(7999));
        assert!(!h.expanded(8000));
        h.playback(
            &song,
            &Data {
                title: "Other".into(),
                ..song.clone()
            },
            8050,
        );
        assert!(h.expanded(8100));
        h.playback(&song, &Data::default(), 8150);
        assert!(!h.expanded(8151));
    }
    #[test]
    fn play_pause_flip_ends_when_windows_confirms() {
        let mut h = Interaction::default();
        let song = Data::fixture(true);
        h.player.action(862);
        assert!(!h.player.playing(song.playing));
        let paused = Data {
            playing: false,
            ..song.clone()
        };
        h.playback(&song, &paused, 100);
        assert!(!h.player.playing(paused.playing));
    }
}
pub mod panels;
#[test]
fn tray_icons_inline_always_or_on_hover() -> Result<()> {
    let icon = |k: &str| glass_sys::controls::tray::Icon {
        key: k.into(),
        tip: String::new(),
        exe: String::new(),
        image: None,
        inverted: None,
    };
    let mut d = Data::fixture(false);
    d.tray = (0..8).map(|i| icon(&i.to_string())).collect();
    d.overflow = true;
    let mut s = Settings {
        tray: true,
        ..Default::default()
    };
    let measure = |t: &str, _: bool| t.len() as u32 * 7;
    let mut h = Interaction::default();
    s.options.insert("bar_tray".into(), "always".into());
    let p = arrange(1440, &s, &d, Time::SAMPLE, &h, 0, measure)?;
    assert_eq!(p.tray.len(), TRAY_MAX);
    assert_eq!(p.icons[0].0, Route::Tray, "two more behind the chevron");
    assert!(
        p.tray
            .iter()
            .all(|t| t.end() <= p.icons[0].1.x && t.x >= p.right.x)
    );
    h.card = Some(Route::Tray);
    let narrow = arrange(345, &s, &d, Time::SAMPLE, &h, 0, |t, _| t.len() as u32 * 55)?;
    assert!(narrow.tray.is_empty() && narrow.rect(Route::Tray).is_some());
    assert!(narrow.rect(Route::Battery).is_some());
    h.card = None;
    d.tray.truncate(3);
    let p = arrange(1440, &s, &d, Time::SAMPLE, &h, 0, measure)?;
    assert_eq!(p.tray.len(), 3);
    assert!(p.icons.iter().all(|(r, _)| *r != Route::Tray), "all inline");
    // On hover: out only while the right pill is under the pointer, and 600 ms after; the
    // status icons and clock keep their place (the pill grows to the left).
    s.options.insert("bar_tray".into(), "hover".into());
    let calm = arrange(1440, &s, &d, Time::SAMPLE, &h, 0, measure)?;
    assert!(calm.tray.is_empty());
    h.hover = Some(Route::Battery);
    let out = arrange(1440, &s, &d, Time::SAMPLE, &h, 0, measure)?;
    assert_eq!(out.tray.len(), 3);
    assert_eq!(out.clock, calm.clock);
    assert_eq!(
        out.icons.iter().find(|i| i.0 == Route::Battery),
        calm.icons.iter().find(|i| i.0 == Route::Battery)
    );
    h.hover = None;
    h.tray_until = 600;
    assert_eq!(tray_inline(&s, &d, &h, 599), 3);
    assert_eq!(tray_inline(&s, &d, &h, 600), 0);
    s.options.insert("bar_tray".into(), "off".into());
    assert_eq!(tray_inline(&s, &d, &h, 0), 0);
    Ok(())
}
#[test]
fn status_icons_without_room_go_to_the_tray() -> Result<()> {
    let s = Settings::default();
    let d = Data::fixture(false);
    let h = Interaction::default();
    let p = arrange(1440, &s, &d, Time::SAMPLE, &h, 0, |t, _| {
        t.len() as u32 * 55
    })?;
    assert!(p.hidden(&s).is_empty());
    // At 340 DIP the battery fits on battery power. The separate 10 DIP
    // AC bolt needs 345 DIP total. Below that, all four move to More.
    let narrow = |width, data: &Data| {
        arrange(width, &s, data, Time::SAMPLE, &h, 0, |t, _| {
            t.len() as u32 * 55
        })
    };
    let plugged = narrow(340, &d)?;
    assert_eq!(plugged.hidden(&s), s.indicators);
    assert!(plugged.rect(Route::Tray).is_some());
    let exact = narrow(345, &d)?;
    assert_eq!(
        exact.hidden(&s),
        [Route::Sound, Route::Wifi, Route::Bluetooth]
    );
    assert!(exact.rect(Route::Battery).is_some());
    let mut unplugged = d;
    unplugged.ac = false;
    unplugged.charging = false;
    let p = narrow(340, &unplugged)?;
    assert_eq!(p.hidden(&s), [Route::Sound, Route::Wifi, Route::Bluetooth]);
    assert!(p.icons.iter().any(|(r, _)| *r == Route::Tray));
    Ok(())
}

#[test]
fn island_large_reserves_neighbors_at_two_hundred_percent() -> Result<()> {
    let mut settings = Settings::default();
    let h = Interaction {
        activities: activities::Deck::preview("friday", 0),
        ..Default::default()
    };
    let layout = |width, s: &Settings| {
        arrange(
            width,
            s,
            &Data::default(),
            Time::SAMPLE,
            &h,
            0,
            |text, _| text.chars().count() as u32 * 7,
        )
    };
    let normal = layout(2880 / 2, &settings)?.music.w;
    settings.live.friday.large = true;
    assert!(layout(2880 / 2, &settings)?.music.w > normal);
    for w in [320, 540, 2880 / 2] {
        let p = layout(w, &settings)?;
        if p.music.w > 0 {
            assert!(p.music.end() + GAP <= p.right.x);
        }
    }
    Ok(())
}

#[test]
fn focus_card_has_somewhere_to_hang() {
    for separate in ["one", "separate"] {
        let s = config::settings([("bar_status".to_owned(), separate.to_owned())].into());
        let h0 = Interaction::default();
        let p = arrange(1440, &s, &Data::default(), Time::SAMPLE, &h0, 0, |t, _| {
            t.len() as u32 * 7
        })
        .expect("bar");
        let mut h = Interaction::default();
        h.open_focus();
        h.open_focus();
        assert_eq!(h.card, Some(Route::Focus), "asking twice never closes it");
        assert!(anchor(&p, Route::Focus).is_some(), "{separate}");
    }
}

#[test]
fn a_second_click_on_the_song_pill_closes_the_card() {
    let mut h = Interaction::default();
    let s = Settings::default();
    h.enter(Some(Route::Song), 0);
    h.click(&s, Route::Song);
    assert!(h.song_card(1000));
    h.click(&s, Route::Song);
    assert!(!h.song_card(1001));
}
#[test]
fn pinned_apps_come_first_and_an_empty_tray_has_no_chevron() -> Result<()> {
    let icon = |exe: &str| glass_sys::controls::tray::Icon {
        key: exe.into(),
        tip: String::new(),
        exe: exe.into(),
        image: None,
        inverted: None,
    };
    let mut s = Settings::default();
    s.options.insert("tray_pins".into(), "two.exe".into());
    let icons = tray_sorted(&s, vec![icon("one.exe"), icon("Two.exe")]);
    assert_eq!(icons[0].exe, "Two.exe");
    assert_eq!(tray_kept(&s, &icons), 2);
    s.tray = true;
    let p = arrange(
        1440,
        &s,
        &Data::fixture(false),
        Time::SAMPLE,
        &Interaction::default(),
        0,
        |t, _| t.len() as u32 * 8,
    )?;
    assert!(p.rect(Route::Tray).is_none());
    Ok(())
}
#[test]
fn a_tray_apps_own_window_ends_the_hold_at_once() {
    let mut h = Interaction {
        tray_menu: Some(("app".into(), 0)),
        ..Default::default()
    };
    h.tray_opened(|| false);
    assert!(h.tray_menu.is_some());
    h.tray_opened(|| true);
    assert!(h.tray_menu.is_none());
    h.tray_opened(|| panic!("nothing held, nothing asked"));
}

#[test]
fn an_icons_own_menu_leaves_the_tray_page_open() {
    let mut h = Interaction {
        card: Some(Route::Tray),
        ..Default::default()
    };
    h.tray_clicked("app".into(), true, 0);
    assert_eq!(h.card, Some(Route::Tray));
    h.tray_clicked("app".into(), false, 0);
    assert_eq!(h.card, None, "a left click closes More icons as before");
    h.card = Some(Route::Wifi);
    h.tray_clicked("app".into(), true, 1);
    assert_eq!(h.card, None);
}

/// Passed before and after: the capsule was lost to the panel's focus loss on the press
/// (fixed in glass-ui), not to the toggle.
#[test]
fn closing_the_tray_page_by_its_chevron_keeps_the_bubble_under_the_pointer() {
    let s = Settings::default();
    let mut h = Interaction {
        card: Some(Route::Tray),
        hover: Some(Route::Tray),
        ..Default::default()
    };
    h.click(&s, Route::Tray);
    assert_eq!(h.card, None);
    assert!(tray_revealed(&h, 1_000_000));
}
#[test]
fn a_focus_mode_has_its_icon_before_the_status_icons() -> Result<()> {
    let measure = |t: &str, _: bool| t.chars().count() as u32 * 7;
    let h = Interaction::default();
    let at = |width: u32, s: &Settings, focus| {
        let d = Data {
            focus,
            ..Data::fixture(true)
        };
        arrange(width, s, &d, Time::SAMPLE, &h, 0, measure)
    };
    let mut dropped = 0;
    for bubbles in ["0", "1"] {
        for compact in ["", "compact"] {
            for status in ["one", "separate"] {
                let s = config::settings(
                    [
                        ("bar_bubbles".to_owned(), bubbles.to_owned()),
                        ("bar_size".to_owned(), compact.to_owned()),
                        ("bar_status".to_owned(), status.to_owned()),
                    ]
                    .into(),
                );
                let off = at(1440, &s, None)?;
                assert!(off.rect(Route::Focus).is_none());
                for mode in 0..4 {
                    let on = at(1440, &s, Some(mode))?;
                    let cell = on.rect(Route::Focus).ok_or("no icon")?;
                    assert_eq!(
                        anchor(&on, Route::Focus),
                        Some(cell),
                        "the card hangs there"
                    );
                    assert_eq!(on.at(cell.x + cell.w / 2, cell.y + 5), Some(Route::Focus));
                    // It grows to the left: the other icons, their pill and the clock stay.
                    for route in s.indicators.iter().chain([&Route::Center, &Route::Clock]) {
                        assert_eq!(on.rect(*route), off.rect(*route), "{route:?}");
                    }
                    assert!(
                        cell.end()
                            <= on
                                .icons
                                .iter()
                                .find(|i| s.indicators.contains(&i.0))
                                .ok_or("icons")?
                                .1
                                .x
                    );
                    assert!(on.right.x < off.right.x && on.music.end() + GAP <= on.right.x);
                }
                // No room: Focus goes before a status icon does.
                for width in 320..700 {
                    let (Ok(on), Ok(off)) = (at(width, &s, Some(1)), at(width, &s, None)) else {
                        continue;
                    };
                    let count = |p: &Placement| p.icons.iter().filter(|i| i.0.status()).count();
                    assert_eq!(count(&on), count(&off), "{width}");
                }
                // Nor does it bring out the chevron of a tray that comes out on hover
                // (wide text: a bar this narrow has no room for it).
                let wide = |t: &str, _: bool| t.chars().count() as u32 * 34;
                let mut s = s.clone();
                s.options.insert("bar_tray".into(), "hover".into());
                for width in 320..700 {
                    let at = |focus| {
                        let d = Data {
                            focus,
                            overflow: true,
                            ..Data::fixture(true)
                        };
                        arrange(width, &s, &d, Time::SAMPLE, &h, 0, wide)
                    };
                    let (Ok(on), Ok(off)) = (at(Some(1)), at(None)) else {
                        continue;
                    };
                    if on.rect(Route::Focus).is_none() {
                        assert!(on.icons == off.icons, "{width}");
                        dropped += 1;
                    }
                }
            }
        }
    }
    assert!(dropped > 0);
    Ok(())
}
#[test]
fn grab_has_its_button_only_when_installed_and_is_the_first_to_go() -> Result<()> {
    let measure = |t: &str, _: bool| t.chars().count() as u32 * 7;
    let h = Interaction::default();
    let mut dropped = 0;
    for bubbles in ["0", "1"] {
        for status in ["one", "separate"] {
            let s = config::settings(
                [
                    ("bar_bubbles".to_owned(), bubbles.to_owned()),
                    ("bar_status".to_owned(), status.to_owned()),
                ]
                .into(),
            );
            let at = |width, focus, grab| {
                let d = Data {
                    focus,
                    grab,
                    ..Data::fixture(true)
                };
                arrange(width, &s, &d, Time::SAMPLE, &h, 0, measure)
            };
            for focus in [None, Some(1)] {
                let (off, on) = (at(1440, focus, false)?, at(1440, focus, true)?);
                assert!(off.rect(Route::Grab).is_none());
                let cell = on.rect(Route::Grab).ok_or("no button")?;
                assert_eq!(on.at(cell.x + cell.w / 2, cell.y + 5), Some(Route::Grab));
                // It sits on the left after the logo and Search, before the app's name.
                let app = on.rect(Route::App).ok_or("no app")?;
                for before in [Route::Logo, Route::Search] {
                    assert!(on.rect(before).is_none_or(|b| b.end() <= cell.x));
                }
                assert!(cell.end() <= app.x);
                assert_eq!(off.rect(Route::App).map(|a| a.x), Some(cell.x));
                // The right side never knows about it.
                assert!(on.icons == off.icons && on.right == off.right);
                assert_eq!(on.status, off.status);
                // No room: Grab goes, and then the bar is the one without it.
                for width in 320..700 {
                    let (Ok(on), Ok(off)) = (at(width, focus, true), at(width, focus, false))
                    else {
                        continue;
                    };
                    assert!(on.icons == off.icons && on.right == off.right, "{width}");
                    if on.rect(Route::Grab).is_none() {
                        assert!(on.hit == off.hit && on.left == off.left, "{width}");
                        dropped += 1;
                    }
                }
            }
        }
    }
    assert!(dropped > 0);
    Ok(())
}
