//! Read-only, explicitly selected live widget sources. No live reads in picture fixtures.
use crate::{desktop::Fullscreen, pilot_data, preview, status};
use std::{
    collections::HashMap,
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Weak, mpsc},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Devices::{Bluetooth::*, Enumeration::DeviceInformation},
    Foundation::{IPropertyValue, TypedEventHandler},
    Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback,
    },
    Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::{Com::CoTaskMemFree, SystemInformation::*, Threading::GetSystemTimes, Time::*},
        UI::Shell::*,
    },
    core::{Interface, h},
};

/// UTC seconds and the forecast site's own civil offset. Never use the PC's
/// timezone to decide when the second city's sun sets.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Forecast {
    pub offset: i64,
    pub hourly_offsets: Vec<i64>,
    pub reported: Option<i64>,
    pub days: Vec<(i64, i64)>,
    /// Date in the forecast city's civil calendar (days since epoch), high, low, weather code.
    pub outlook: Vec<(i64, i32, i32, i32)>,
    pub hours: Vec<(i64, i32, i32)>,
    pub daylight: Option<bool>,
    pub cover: u8,
    pub current: Option<i32>,
}
#[derive(Default, Clone)]
pub struct Song {
    pub source: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub stamp: i64,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub rate: f64,
    pub playing: bool,
}
#[derive(Clone, Default)]
pub struct Snapshot {
    pub forecast: [Forecast; 2],
    pub song: Song,
    pub weather: [Vec<String>; 2],
    pub clocks: Vec<String>,
    pub devices: Vec<String>,
    pub system: Vec<String>,
    pub usage: Vec<String>,
    pub music: Vec<String>,
    pub cover: Option<pilot_data::Image>,
    pub tint: Option<u32>,
    pub photo: Option<pilot_data::Image>,
    pub stacks: Vec<(&'static str, usize)>,
    pub recent: Vec<Recent>,
}
/// A file for the Recent files widget: newest first, with its own icon or thumbnail.
#[derive(Clone)]
pub struct Recent {
    pub group: &'static str,
    pub path: String,
    pub name: String,
    /// Unix seconds of the newer of created and modified.
    pub at: i64,
    pub folder: bool,
    pub icon: Option<pilot_data::Image>,
}

/// Dropping this subscription interrupts the wait without joining a busy worker.
pub struct Feed {
    rx: mpsc::Receiver<Snapshot>,
    _stop: Arc<mpsc::SyncSender<()>>,
}
impl Feed {
    pub fn try_recv(&self) -> Result<Snapshot, mpsc::TryRecvError> {
        let first = self.rx.try_recv()?;
        Ok(self.rx.try_iter().last().unwrap_or(first))
    }
}

fn value<'a>(settings: &'a str, key: &str) -> Option<&'a str> {
    settings
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
        .next_back()
}
pub fn choose_photo(owner: isize) -> mpsc::Receiver<Option<String>> {
    let (tx, rx) = mpsc::channel();
    let wake = crate::preview::wake();
    std::thread::spawn(move || {
        use windows::Win32::System::Com::*;
        // SAFETY: this worker exclusively owns the STA and all dialog interfaces.
        let path = unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() {
                let result = photo_dialog(owner);
                CoUninitialize();
                result
            } else {
                None
            }
        };
        if tx.send(path).is_ok() {
            wake()
        }
    });
    rx
}
fn photo_dialog(owner: isize) -> Option<String> {
    use windows::{
        Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        core::w,
    };
    // SAFETY: the filter and title have static storage. The shell allocates the
    // selected path and we copy it before freeing its task memory, even on error.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.SetTitle(w!("Choose a widget photo")).ok()?;
        dialog
            .SetOptions(
                dialog.GetOptions().ok()?
                    | FOS_FORCEFILESYSTEM
                    | FOS_FILEMUSTEXIST
                    | FOS_NOCHANGEDIR
                    | FOS_DONTADDTORECENT
                    | FOS_NODEREFERENCELINKS,
            )
            .ok()?;
        dialog
            .SetFileTypes(&[Common::COMDLG_FILTERSPEC {
                pszName: w!("Photos"),
                pszSpec: w!("*.png;*.jpg;*.jpeg;*.webp;*.heic;*.bmp"),
            }])
            .ok()?;
        let owner = windows::Win32::Foundation::HWND(owner as _);
        if !windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(owner)).as_bool() {
            return None;
        }
        dialog.Show(Some(owner)).ok()?;
        let raw = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let path = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        let path = path.ok()?;
        allowed_photo(Path::new(&path)).then_some(path)
    }
}
fn allowed_photo(path: &Path) -> bool {
    let drive = matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)));
    drive
        && path.is_absolute()
        && matches!(
            path.extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("png" | "jpg" | "jpeg" | "webp" | "heic" | "bmp")
        )
}
type PhotoKey = (PathBuf, SystemTime);
fn photo_key() -> Option<PhotoKey> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"GlassV2\Notifications");
    let settings = fs::read_to_string(dir.join("glass-v2-settings.txt")).ok()?;
    let path = Path::new(value(&settings, "widget_photo")?);
    if !allowed_photo(path) {
        return None;
    }
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file()
        || meta.file_attributes() & (0x400 | 0x1000) != 0
        || meta.len() > 32 * 1024 * 1024
    {
        return None;
    }
    Some((path.to_owned(), meta.modified().ok()?))
}
fn update_photo(
    previous: &mut Option<PhotoKey>,
    image: &mut Option<pilot_data::Image>,
    key: Option<PhotoKey>,
    load: impl FnOnce(&Path) -> Option<pilot_data::Image>,
) {
    if key == *previous && image.is_some() {
        return;
    }
    *image = key.as_ref().and_then(|(path, _)| load(path));
    *previous = key;
}

fn music_rows(fields: [String; 3], state: Option<Playback>) -> Vec<String> {
    let mut rows: Vec<_> = fields
        .into_iter()
        .map(|v| {
            v.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(160)
                .collect::<String>()
        })
        .filter(|v| !v.is_empty())
        .collect();
    if !rows.is_empty()
        && let Some(label) = match state {
            Some(Playback::Playing) => Some("Playing"),
            Some(Playback::Paused) => Some("Paused"),
            Some(Playback::Stopped) => Some("Stopped"),
            _ => None,
        }
    {
        rows.push(label.into())
    }
    rows
}

// Timeline notifications only update the anchor. Never decode cover art on a seek.
fn anchor(s: &windows::Media::Control::GlobalSystemMediaTransportControlsSession, song: &mut Song) {
    if let Ok(info) = s.GetPlaybackInfo() {
        song.playing = info.PlaybackStatus().ok() == Some(Playback::Playing);
        song.rate = info
            .PlaybackRate()
            .and_then(|v| v.Value())
            .ok()
            .filter(|r| r.is_finite() && *r > 0.)
            .unwrap_or(1.);
    }
    if let Ok(t) = s.GetTimelineProperties() {
        let start = t.StartTime().map_or(0, |x| x.Duration);
        let ms = |v: i64| v.saturating_sub(start).max(0) as u64 / 10_000;
        song.position_ms = t.Position().map_or(0, |v| ms(v.Duration));
        song.duration_ms = t.EndTime().map_or(0, |v| ms(v.Duration));
        song.stamp = t.LastUpdatedTime().map_or(0, |v| v.UniversalTime);
    }
}
// Callbacks signal only.
// Weak senders ensure a registration cannot keep a dropped feed alive.
type Signal = Weak<mpsc::SyncSender<()>>;
#[derive(Default)]
struct MediaEvents(Vec<Box<dyn FnOnce()>>);
impl Drop for MediaEvents {
    fn drop(&mut self) {
        for revoke in self.0.drain(..) {
            revoke()
        }
    }
}
fn music(
    manager: &Manager,
    signal: &Signal,
    events: &mut MediaEvents,
    data: &mut Snapshot,
    timeline: &Arc<std::sync::atomic::AtomicBool>,
    metadata: &Arc<std::sync::atomic::AtomicBool>,
) -> Vec<String> {
    data.song = Song::default();
    data.cover = None;
    data.tint = None;
    *events = MediaEvents::default();
    macro_rules! listen {
        ($source:expr,$subscribe:ident,$cancel:ident) => {{
            let changed = signal.clone();
            let flag = metadata.clone();
            let source = $source.clone();
            if let Ok(token) = source.$subscribe(&TypedEventHandler::new(move |_, _| {
                flag.store(true, std::sync::atomic::Ordering::Release);
                if let Some(tx) = changed.upgrade() {
                    let _ = tx.try_send(());
                }
                Ok(())
            })) {
                events.0.push(Box::new(move || {
                    let _ = source.$cancel(token);
                }));
            }
        }};
    }
    listen!(manager, CurrentSessionChanged, RemoveCurrentSessionChanged);
    listen!(manager, SessionsChanged, RemoveSessionsChanged);
    // Any app starting or pausing can change which session plays (status::session).
    if let Ok(all) = manager.GetSessions() {
        for i in 0..all.Size().unwrap_or(0) {
            if let Ok(each) = all.GetAt(i) {
                listen!(each, PlaybackInfoChanged, RemovePlaybackInfoChanged);
            }
        }
    }
    let Ok(s) = status::session(manager) else {
        return Vec::new();
    };
    listen!(s, MediaPropertiesChanged, RemoveMediaPropertiesChanged);
    let Ok(p) = pilot_data::Track::read(&s) else {
        return Vec::new();
    };
    let flag = timeline.clone();
    let tx = signal.clone();
    let session = s.clone();
    if let Ok(token) = s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
        flag.store(true, std::sync::atomic::Ordering::Release);
        if let Some(tx) = tx.upgrade() {
            let _ = tx.try_send(());
        }
        Ok(())
    })) {
        events.0.push(Box::new(move || {
            let _ = session.RemoveTimelinePropertiesChanged(token);
        }));
    }
    data.song = Song {
        source: s
            .SourceAppUserModelId()
            .unwrap_or_default()
            .to_string_lossy(),
        title: p.title.clone(),
        artist: p.artist.clone(),
        album: p.album.clone(),
        ..Default::default()
    };
    anchor(&s, &mut data.song);
    data.cover = p.artwork;
    data.tint = p.accent;
    music_rows(
        [p.title, p.artist, p.album],
        s.GetPlaybackInfo().and_then(|v| v.PlaybackStatus()).ok(),
    )
}

fn city_zone(city: &str) -> Option<&'static str> {
    Some(match city {
        "Dubai" => "Arabian Standard Time",
        "London" => "GMT Standard Time",
        "New York" | "Toronto" => "Eastern Standard Time",
        "Los Angeles" => "Pacific Standard Time",
        "Chicago" => "Central Standard Time",
        "Riyadh" => "Arab Standard Time",
        "Istanbul" => "Turkey Standard Time",
        "Paris" => "Romance Standard Time",
        "Berlin" => "W. Europe Standard Time",
        "Delhi" => "India Standard Time",
        "Singapore" => "Singapore Standard Time",
        "Tokyo" => "Tokyo Standard Time",
        "Sydney" => "AUS Eastern Standard Time",
        "Beijing" => "China Standard Time",
        "Karachi" => "Pakistan Standard Time",
        _ => return None,
    })
}
fn clocks(cities: &str, local: SYSTEMTIME) -> Vec<String> {
    let wanted: Vec<_> = cities
        .split('|')
        .filter_map(|c| Some((c, city_zone(c)?)))
        .take(16)
        .collect();
    let mut readings = HashMap::new();
    // SAFETY: all structures are owned for the call. Windows applies the zone's current DST rules.
    unsafe {
        let utc = GetSystemTime();
        for i in 0..512 {
            let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
            if EnumDynamicTimeZoneInformation(i, &mut zone) != 0 {
                break;
            }
            let len = zone
                .TimeZoneKeyName
                .iter()
                .position(|n| *n == 0)
                .unwrap_or(zone.TimeZoneKeyName.len());
            let key = String::from_utf16_lossy(&zone.TimeZoneKeyName[..len]);
            if wanted.iter().any(|(_, z)| *z == key) {
                let mut time = SYSTEMTIME::default();
                if SystemTimeToTzSpecificLocalTimeEx(Some(&zone), &utc, &mut time).is_ok() {
                    readings.insert(key, time);
                }
            }
        }
    }
    let date = |t: &SYSTEMTIME| (t.wYear, t.wMonth, t.wDay);
    wanted
        .into_iter()
        .filter_map(|(city, key)| {
            let t = readings.get(key)?;
            let suffix = match date(t).cmp(&date(&local)) {
                std::cmp::Ordering::Less => " −1d",
                std::cmp::Ordering::Greater => " +1d",
                _ => "",
            };
            Some(format!("{city}  {:02}:{:02}{suffix}", t.wHour, t.wMinute))
        })
        .collect()
}

fn usage(settings: &str, local: SYSTEMTIME) -> Vec<String> {
    if matches!(value(settings, "screen_time"), Some("0" | "false" | "off")) {
        return vec!["Screen Time off".into()];
    }
    let mut rows = value(settings, "screentime").unwrap_or_default().split('|');
    let today = format!("{:04}-{:02}-{:02}", local.wYear, local.wMonth, local.wDay);
    if rows.next() != Some(today.as_str()) {
        return vec!["No activity today".into()];
    }
    let mut data: Vec<_> = rows
        .take(30)
        .filter_map(|row| {
            let (name, n) = row.rsplit_once('*')?;
            let n = n.parse::<f64>().ok()?;
            (!name.is_empty() && (0.0..=86400.0).contains(&n)).then_some((n as u32, name))
        })
        .collect();
    data.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    let span = |secs: u32| match secs / 60 {
        0 => "<1 min".to_owned(),
        n @ 1..=59 => format!("{n} min"),
        n => format!("{} h {} min", n / 60, n % 60),
    };
    let total = data.iter().map(|(n, _)| n).sum();
    let mut lines = vec![format!("{} today", span(total))];
    lines.extend(
        data.into_iter()
            .filter(|(n, _)| *n >= 60)
            .take(4)
            .map(|(n, name)| format!("{name}  {}", span(n))),
    );
    lines
}

/// (idle, total) processor time since start; two reads give the load in between.
pub fn cpu_ticks() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = Default::default();
    // SAFETY: GetSystemTimes writes three local FILETIME values.
    unsafe {
        GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()?;
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}
fn system(previous: &mut Option<(u64, u64)>) -> Vec<String> {
    let mut rows = Vec::new();
    if let Some((idle, total)) = cpu_ticks()
        && let Some((i, t)) = previous.replace((idle, total))
        && total > t
    {
        let busy = (total - t).saturating_sub(idle.saturating_sub(i));
        rows.push(format!(
            "CPU  {:.0}%",
            100. * busy as f64 / (total - t) as f64
        ));
    }
    let mut info = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the local buffer advertises its full size.
    if unsafe { GlobalMemoryStatusEx(&mut info) }.is_ok() {
        rows.push(format!("Memory  {}%", info.dwMemoryLoad));
        rows.push(format!(
            "{:.1} GB available",
            info.ullAvailPhys as f64 / 1073741824.
        ));
    }
    if let Ok(power) = status::power() {
        rows.push(
            match (power.saver, power.ac) {
                (true, _) => "Energy saver",
                (_, Some(true)) => "Plugged in",
                (_, Some(false)) => "On battery",
                _ => "Power unavailable",
            }
            .into(),
        );
    }
    rows
}

fn devices() -> Vec<String> {
    let mut rows = Vec::new();
    if let Ok(power) = status::power()
        && let Some(percent) = power.percent
    {
        rows.push(format!(
            "Laptop  {percent}%{}",
            if power.charging == Some(true) {
                " · Charging"
            } else {
                ""
            }
        ));
    }
    // Request the V1 battery device property explicitly. An endpoint may expose
    // connection state alone, in which case we never invent a percentage.
    let battery = h!("{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2");
    let on = BluetoothConnectionStatus::Connected;
    for filter in [
        BluetoothDevice::GetDeviceSelectorFromConnectionStatus(on),
        BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(on),
    ] {
        let Ok(items) = filter.and_then(|f| {
            DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(
                &f,
                Some(&vec![battery.clone()].into()),
            )
            .and_then(|op| op.join())
            .or_else(|_| DeviceInformation::FindAllAsyncAqsFilter(&f)?.join())
        }) else {
            continue;
        };
        for i in 0..items.Size().unwrap_or(0).min(32) {
            let Ok(item) = items.GetAt(i) else { continue };
            let Ok(name) = item.Name() else { continue };
            if name.is_empty() {
                continue;
            }
            let level = item
                .Properties()
                .and_then(|p| p.Lookup(battery)?.cast::<IPropertyValue>()?.GetUInt8())
                .ok()
                .filter(|n| *n <= 100);
            let label = if let Some(n) = level {
                format!("{name}  {n}%")
            } else {
                format!("{name} · Connected")
            };
            if !rows.contains(&label) {
                rows.push(label)
            }
        }
    }
    rows
}

const KINDS: [(&str, &str); 7] = [
    (
        "Images",
        "jpg jpeg jfif png gif bmp webp heic heif avif tif tiff svg ico raw dng cr2 nef arw",
    ),
    (
        "Documents",
        "pdf doc docx dot dotx xls xlsx xlsm csv ppt pptx odt ods odp rtf txt md epub one xps",
    ),
    ("Videos", "mp4 mkv mov avi wmv webm m4v flv mpg mpeg 3gp ts"),
    ("Audio", "mp3 wav flac aac m4a ogg opus wma aiff mid"),
    ("Archives", "zip rar 7z tar gz tgz bz2 xz zst iso cab"),
    ("Installers", "exe msi msix msixbundle appx appxbundle"),
    ("Shortcuts", "lnk url website appref-ms"),
];
fn kind(path: &Path, is_dir: bool) -> &'static str {
    if is_dir {
        return "Folders";
    }
    let extension = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default();
    KINDS
        .iter()
        .find(|(_, list)| {
            list.split_whitespace()
                .any(|x| extension.eq_ignore_ascii_case(x))
        })
        .map_or("Other", |(label, _)| *label)
}
fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    // SAFETY: copy the task-allocated shell path before releasing it once.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = p.to_string();
        CoTaskMemFree(Some(p.0.cast()));
        path.ok().map(PathBuf::from)
    }
}
/// Names a browser or copy is still writing.
fn partial(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "desktop.ini"
        || [
            ".crdownload",
            ".part",
            ".partial",
            ".download",
            ".tmp",
            ".opdownload",
        ]
        .iter()
        .any(|e| lower.ends_with(e))
}
fn pile(
    path: &Path,
    folder: bool,
    downloads: bool,
    age: i64,
    shortcuts: bool,
) -> Option<&'static str> {
    if downloads {
        return (!folder && age < 7 * 86400).then_some("Downloads");
    }
    let group = kind(path, folder);
    (group != "Shortcuts" || shortcuts).then_some(group)
}
/// V1 scrubs through the newest twelve in each pile.
pub const STACK_PREVIEWS: usize = 12;
/// One pass over the folders for counts and preview candidates.
fn recent(
    shortcuts: bool,
    stacks: &mut Vec<(&'static str, usize)>,
    pictures: &mut HashMap<(String, i64), Option<pilot_data::Image>>,
) -> Vec<Recent> {
    let mut found = Vec::new();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    for folder in [
        &FOLDERID_Desktop,
        &FOLDERID_PublicDesktop,
        &FOLDERID_Downloads,
    ] {
        let Some(dir) = known_folder(folder) else {
            continue;
        };
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(4096).flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if meta.file_attributes() & 6 != 0 || partial(&name) {
                continue;
            }
            let path = entry.path();
            let newest = meta.creation_time().max(meta.last_write_time());
            // 100 ns since 1601 to Unix seconds.
            let at = (newest / 10_000_000) as i64 - 11_644_473_600;
            if let Some(group) = pile(
                &path,
                meta.is_dir(),
                folder == &FOLDERID_Downloads,
                now - at,
                shortcuts,
            ) {
                found.push((at, name, path, meta.is_dir(), group));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found.dedup_by(|a, b| a.2 == b.2);
    let mut counts = HashMap::new();
    found.retain(|f| {
        let n = counts.entry(f.4).or_insert(0usize);
        *n += 1;
        *n <= STACK_PREVIEWS
    });
    *stacks = std::iter::once("Downloads")
        .chain(KINDS.iter().map(|k| k.0))
        .chain(["Folders", "Other"])
        .filter_map(|name| Some((name, *counts.get(name)?)))
        .collect();
    // Bound shell thumbnail work even when every pile is full.
    pictures.retain(|(path, at), _| {
        found
            .iter()
            .any(|f| f.0 == *at && f.2.to_str() == Some(path))
    });
    // Cached entries cost no Shell calls. Fill additional piles on subsequent
    // snapshots instead of permanently excluding all but the newest group.
    let mut budget = STACK_PREVIEWS;
    found
        .into_iter()
        .map(|(at, name, path, folder, group)| {
            let text = path.to_string_lossy().into_owned();
            let key = (text.clone(), at);
            let icon = if let Some(existing) = pictures.get(&key) {
                existing.clone()
            } else if budget == 0 {
                None
            } else {
                budget -= 1;
                pictures
                    .entry(key)
                    .or_insert_with(|| {
                        pilot_data::file_preview(&path, 64)
                            .or_else(|_| pilot_data::icon(&text))
                            .ok()
                    })
                    .clone()
            };
            Recent {
                group,
                path: text,
                name,
                at,
                folder,
                icon,
            }
        })
        .collect()
}
/// V1 widget menu destinations. Only these fixed shell targets can be launched.
#[derive(Clone, Copy)]
pub enum WidgetLink {
    Calendar,
    Clock,
    Weather,
    Date,
    Battery,
    Bluetooth,
    Desktop,
    Downloads,
}
impl WidgetLink {
    pub fn open(self) -> bool {
        open_target(match self {
            Self::Calendar => "ms-actioncenter:",
            Self::Clock => "ms-clock:",
            Self::Weather => "msnweather:",
            Self::Date => "ms-settings:dateandtime",
            Self::Battery => "ms-settings:batterysaver",
            Self::Bluetooth => "ms-settings:bluetooth",
            Self::Downloads => {
                return known_folder(&FOLDERID_Downloads)
                    .is_some_and(|dir| open_path(&dir.to_string_lossy()));
            }
            Self::Desktop => {
                return known_folder(&FOLDERID_Desktop)
                    .is_some_and(|dir| open_path(&dir.to_string_lossy()));
            }
        })
    }
}
/// Open a file or folder with its default app (a double click in Explorer).
pub fn open_path(path: &str) -> bool {
    if !Path::new(path).is_absolute() || path.contains('\0') {
        return false;
    }
    open_target(path)
}
fn open_target(path: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    // SAFETY: the terminated path lives through the call; the shell opens it itself.
    unsafe {
        ShellExecuteW(
            None,
            windows::core::w!("open"),
            &windows::core::HSTRING::from(path),
            None,
            windows::core::PCWSTR::null(),
            SW_SHOWNORMAL,
        )
        .0 as usize
            > 32
    }
}
/// The pointer in screen pixels (a dragged window follows this, not client coordinates
/// that move with it).
pub fn pointer() -> Option<[i32; 2]> {
    let mut p = windows::Win32::Foundation::POINT::default();
    // SAFETY: writes one stack value.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p).ok()? };
    Some([p.x, p.y])
}
/// Move our own window to a screen position, nothing else (no resize, z-order or focus).
pub fn move_to(owner: isize, x: i32, y: i32) {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
    // SAFETY: the handle is one of this process's hosts; the call only moves it.
    unsafe {
        let _ = SetWindowPos(
            HWND(owner as _),
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

/// A location requested by the weather menu, rounded to forecast precision.
#[derive(Clone)]
pub struct City {
    pub name: String,
    pub lat: String,
    pub lon: String,
}
fn city(name: &str, lat: f64, lon: f64) -> Option<City> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 256
        || name.chars().any(char::is_control)
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lon)
    {
        return None;
    }
    Some(City {
        name: name.to_string(),
        lat: format!("{lat:.2}"),
        lon: format!("{lon:.2}"),
    })
}
fn city_result(body: &str) -> Option<City> {
    let reply = serde_json::from_str::<serde_json::Value>(body).ok()?;
    let item = &reply["results"][0];
    city(
        item["name"].as_str()?,
        item["latitude"].as_f64()?,
        item["longitude"].as_f64()?,
    )
}
fn city_path(query: &str) -> Option<String> {
    use std::fmt::Write;
    let query = query.trim();
    if query.is_empty() || query.len() > 256 {
        return None;
    }
    let mut path = String::from("/v1/search?count=1&language=en&name=");
    for b in query.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            path.push(char::from(b))
        } else {
            write!(path, "%{b:02X}").ok()?;
        }
    }
    Some(path)
}
/// Called only by a clicked menu action. Start the Windows permission request
/// on the UI thread; all waits and the optional city search run off it.
pub fn lookup_city(
    query: Option<String>,
    wake: impl FnOnce() + Send + 'static,
) -> mpsc::Receiver<Option<City>> {
    use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
    let access = if query.is_none() {
        Geolocator::RequestAccessAsync().ok()
    } else {
        None
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let lookup = || {
            if let Some(query) = query {
                return city_result(&crate::agenda::https_get(
                    "geocoding-api.open-meteo.com",
                    &city_path(&query)?,
                )?);
            }
            let _com = status::Worker::new().ok()?;
            if access?.join().ok()? != GeolocationAccessStatus::Allowed {
                return None;
            }
            let pos = Geolocator::new()
                .ok()?
                .GetGeopositionAsync()
                .ok()?
                .join()
                .ok()?;
            let point = pos.Coordinate().ok()?.Point().ok()?.Position().ok()?;
            city("My Location", point.Latitude, point.Longitude)
        };
        if tx.send(lookup()).is_ok() {
            wake();
        }
    });
    rx
}
fn forecast_path(lat: &str, lon: &str) -> Option<String> {
    let lat = lat.parse::<f64>().ok()?;
    let lon = lon.parse::<f64>().ok()?;
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    Some(format!(
        "/v1/forecast?latitude={lat:.2}&longitude={lon:.2}&current=temperature_2m,weather_code,apparent_temperature,cloud_cover,is_day&hourly=temperature_2m,weather_code&daily=sunrise,sunset,weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=5&timeformat=unixtime"
    ))
}
/// (code, mm x 100, unix time low, unix time high) of the last report, for the processes that
/// do not read the weather themselves.
static REPORT: std::sync::OnceLock<Option<crate::rest::Board>> = std::sync::OnceLock::new();
fn sky_board() -> Option<&'static crate::rest::Board> {
    crate::rest::Board::shared(&REPORT, "Sky")
}
/// A report older than this says nothing about now.
const STALE: i64 = 45 * 60;
pub(crate) fn keep_sky(code: i32, mm: f64, at: i64, temp_c: i32) {
    if let Some(b) = sky_board() {
        let mut values = [0; crate::rest::CELLS];
        values[..5].copy_from_slice(&[
            code,
            (mm * 100.) as i32,
            at as i32,
            (at >> 32) as i32,
            temp_c,
        ]);
        b.write(values);
    }
}
fn sky_recent(values: [i32; crate::rest::CELLS], now: i64) -> Option<(i32, f64)> {
    let [code, mm, low, high, ..] = values;
    let at = i64::from(high) << 32 | i64::from(low as u32);
    (at > 0 && now.saturating_sub(at) < STALE).then(|| (code, f64::from(mm) / 100.))
}
pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
/// The weather in the first weather city as last read: (WMO code, rain in mm now). None without
/// a report from the last 45 minutes (no city, weather not wanted, or no island running).
pub fn sky_now() -> Option<(i32, f64)> {
    sky_recent(sky_board()?.read(), unix_now())
}
#[test]
fn the_report_is_told_for_45_minutes() {
    let mut values = [0; crate::rest::CELLS];
    values[..4].copy_from_slice(&[61, 80, 1000, 0]);
    assert_eq!(sky_recent(values, 1000 + STALE - 1), Some((61, 0.8)));
    assert_eq!(sky_recent(values, 1000 + STALE), None);
    assert_eq!(sky_recent([0; crate::rest::CELLS], 100), None);
    assert!(!fog_in(values, 1000 + STALE), "an old report is no weather");
    assert!(fog_in(values, 1000), "rain");
    values[0] = 0;
    values[4] = 12;
    assert!(!fog_in(values, 1000));
    assert!(!fog_in([0; crate::rest::CELLS], 100), "no report, no fog");
    keep_sky(73, 0.3, unix_now(), -2);
    assert_eq!(sky_now(), Some((73, 0.3)));
    assert!(fog_now());
}
/// Weather that fogs a window: rain or snow, fog, or 5 °C and colder.
pub fn foggy(code: i32, temp_c: f64) -> bool {
    wet(code) != 0 || matches!(code, 45 | 48) || temp_c <= 5.
}
fn fog_in(values: [i32; crate::rest::CELLS], now: i64) -> bool {
    sky_recent(values, now).is_some_and(|(code, _)| foggy(code, f64::from(values[4])))
}
/// [`foggy`] for the last weather report; false without one from the last 45 minutes.
pub fn fog_now() -> bool {
    sky_board().is_some_and(|b| fog_in(b.read(), unix_now()))
}
#[test]
fn fog_on_wet_misty_or_cold_days() {
    for (code, temp, fog) in [
        (0, 20., false),
        (3, 6., false),
        (3, 5., true),
        (0, -10., true),
        (45, 18., true),
        (48, 18., true),
        (61, 18., true),
        (73, 1., true),
        (95, 25., true),
    ] {
        assert_eq!(foggy(code, temp), fog, "{code} {temp}");
    }
}
/// What falls in a WMO weather code: 0 nothing, 1 rain, 2 snow.
pub fn wet(code: i32) -> u8 {
    match code {
        71..=77 | 85 | 86 => 2,
        51..=67 | 80..=82 | 95..=99 => 1,
        _ => 0,
    }
}
#[test]
fn rain_and_snow_codes() {
    assert_eq!([3, 61, 73, 85, 95].map(wet), [0, 1, 2, 2, 1]);
}
pub fn weather_condition(code: i32) -> &'static str {
    match code {
        0 => "Clear",
        1 => "Mainly clear",
        2 => "Partly cloudy",
        3 => "Overcast",
        45 | 48 => "Fog",
        51..=57 => "Drizzle",
        61..=67 => "Rain",
        71..=77 | 85 | 86 => "Snow",
        80..=82 => "Showers",
        95..=99 => "Thunderstorms",
        _ => "Weather",
    }
}
fn weather_rows(city: &str, body: &str) -> Option<Vec<String>> {
    let json = serde_json::from_str::<serde_json::Value>(body).ok()?;
    let current = &json["current"];
    let t = current["temperature_2m"].as_f64()?;
    let code = current["weather_code"].as_f64()?;
    let condition = weather_condition(code as i32);
    let mut rows = vec![city.to_owned(), format!("{t:.0}°  {condition}")];
    if let Some(daily) = json.get("daily") {
        let number = |key: &str| daily[key][0].as_f64();
        if let (Some(high), Some(low)) =
            (number("temperature_2m_max"), number("temperature_2m_min"))
        {
            rows.push(format!("H {high:.0}°   L {low:.0}°"));
        }
        if let Some(chance) = number("precipitation_probability_max") {
            rows.push(format!("Precipitation  {chance:.0}%"));
        }
    }
    if let Some(feels) = current["apparent_temperature"].as_f64() {
        rows.push(format!("Feels like {feels:.0}°"))
    }
    Some(rows)
}

fn forecast(body: &str) -> Option<Forecast> {
    let j = serde_json::from_str::<serde_json::Value>(body).ok()?;
    let current = &j["current"];
    let daily = &j["daily"];
    let hourly = &j["hourly"];
    let days = (0..2)
        .filter_map(|i: usize| {
            let rise = daily["sunrise"][i].as_i64()?;
            let set = daily["sunset"][i].as_i64()?;
            (rise > 0 && set > rise && set.saturating_sub(rise) <= 86400).then_some((rise, set))
        })
        .collect();
    let hours: Vec<_> = (0..48)
        .filter_map(|i: usize| {
            let time = hourly["time"][i].as_i64()?;
            let t = hourly["temperature_2m"][i].as_f64()?;
            let code = hourly["weather_code"][i].as_i64()?;
            (time > 0 && (-120.0..=80.0).contains(&t)).then_some((
                time,
                t.round() as i32,
                code as i32,
            ))
        })
        .collect();
    let offset = j["utc_offset_seconds"].as_i64()?.clamp(-43200, 50400);
    let outlook = (1..5)
        .filter_map(|i: usize| {
            // Local midnights can move by an hour across a DST boundary.
            let date = daily["time"][i]
                .as_i64()?
                .checked_add(offset + 43_200)?
                .div_euclid(86400);
            let high = daily["temperature_2m_max"][i].as_f64()?;
            let low = daily["temperature_2m_min"][i].as_f64()?;
            let code = daily["weather_code"][i].as_i64()?;
            ((-120.0..=80.0).contains(&high)
                && (-120.0..=high).contains(&low)
                && (0..=99).contains(&code))
            .then_some((date, high.round() as i32, low.round() as i32, code as i32))
        })
        .collect();
    Some(Forecast {
        outlook,
        hourly_offsets: j["timezone"].as_str().map_or_else(Vec::new, |zone| {
            crate::agenda::civil_offsets(zone, &hours, offset)
        }),
        reported: current["time"].as_i64(),
        days,
        hours,
        current: current["weather_code"].as_i64().map(|v| v as i32),
        offset,
        daylight: current["is_day"].as_i64().map(|x| x == 1),
        cover: current["cloud_cover"].as_u64().unwrap_or_default().min(100) as u8,
    })
}
fn weather(settings: &str, suffix: &str, rows: &mut Vec<String>, sky: &mut Forecast) -> bool {
    let get = |key: &str| value(settings, &format!("weather_{key}{suffix}")).unwrap_or_default();
    let city = get("city");
    if city.is_empty() {
        *sky = Forecast::default();
        rows.clear();
        return true;
    }
    if rows.first().is_none_or(|x| x != city) {
        *sky = Forecast::default();
        *rows = vec![city.to_owned(), "Weather unavailable".to_owned()]
    }
    let Some(path) = forecast_path(get("lat"), get("lon")) else {
        return true;
    };
    // The only transmitted values are validated coordinates. The public endpoint needs no key.
    if let Some(body) = crate::agenda::https_get("api.open-meteo.com", &path)
        && let Some(report) = weather_rows(city, &body)
    {
        *sky = forecast(&body).unwrap_or_default();
        *rows = report;
        return true;
    }
    false
}

/// The local calendar date (year, month, day) of a UTC stamp, with DST for that date.
pub fn local_date(stamp: i64) -> Option<(i32, u32, u32)> {
    let utc = FILETIME {
        dwLowDateTime: stamp as u32,
        dwHighDateTime: (stamp >> 32) as u32,
    };
    let mut time = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: conversion writes only the two stack values.
    unsafe {
        FileTimeToSystemTime(&utc, &mut time).ok()?;
        SystemTimeToTzSpecificLocalTimeEx(None, &time, &mut local).ok()?;
    }
    Some((local.wYear.into(), local.wMonth.into(), local.wDay.into()))
}
pub fn local_time(stamp: i64) -> String {
    hour_minute(stamp).map_or(String::new(), |(h, m)| format!("{h:02}:{m:02}"))
}
/// `local_time` in the user's 24 or 12 hour style (empty on failure).
pub fn local_clock(stamp: i64, h24: bool) -> String {
    hour_minute(stamp).map_or(String::new(), |(h, m)| clock_text(h, m, h24))
}
fn hour_minute(stamp: i64) -> Option<(u16, u16)> {
    let utc = FILETIME {
        dwLowDateTime: stamp as u32,
        dwHighDateTime: (stamp >> 32) as u32,
    };
    let mut time = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: conversion writes only the two stack values. Use DST for the event date.
    unsafe {
        FileTimeToSystemTime(&utc, &mut time).ok()?;
        SystemTimeToTzSpecificLocalTimeEx(None, &time, &mut local).ok()?;
    }
    Some((local.wHour, local.wMinute))
}
#[test]
fn a_stamp_is_written_in_the_users_clock_style() {
    // 2026-12-28 12:00 UTC.
    let stamp = 134_429_760_000_000_000;
    let (h, m) = hour_minute(stamp).expect("a time");
    assert_eq!(local_clock(stamp, true), local_time(stamp));
    assert_eq!(local_clock(stamp, false), clock_text(h, m, false));
    assert!(local_clock(stamp, false).ends_with('M'));
    assert_eq!(local_clock(i64::MIN, false), "");
}
/// A time of day as the user's clock setting writes it (`preview::clock_24h`).
pub fn clock_text(hour: u16, minute: u16, h24: bool) -> String {
    if h24 {
        return format!("{hour:02}:{minute:02}");
    }
    let half = if hour < 12 { "AM" } else { "PM" };
    format!("{}:{minute:02} {half}", (hour + 11) % 12 + 1)
}
#[test]
fn a_time_is_written_either_way() {
    assert_eq!(clock_text(17, 32, true), "17:32");
    assert_eq!(clock_text(17, 32, false), "5:32 PM");
    assert_eq!(clock_text(0, 5, false), "12:05 AM");
    assert_eq!(clock_text(12, 0, false), "12:00 PM");
}
fn boundary(now: Duration, seconds: u64) -> Duration {
    Duration::from_secs(seconds - now.as_secs() % seconds)
        - Duration::from_nanos(u64::from(now.subsec_nanos()))
}

/// Live preview only. Runtime selection uses V2 widget names rather than V1 setting names.
pub fn start_selected(wake: impl Fn() + Send + 'static, enabled: &[&str]) -> Feed {
    let (tx, rx) = mpsc::sync_channel(2);
    let (stop, closed) = mpsc::sync_channel(1);
    let stop = Arc::new(stop);
    let signal = Arc::downgrade(&stop);
    let [
        weather_on,
        world,
        batteries,
        stats,
        usage_on,
        photo,
        stacks_on,
        music_on,
    ] = [
        "weather", "clocks", "devices", "system", "usage", "photo", "stacks", "music",
    ]
    .map(|k| enabled.contains(&k));
    if ![
        weather_on, world, batteries, stats, usage_on, photo, stacks_on, music_on,
    ]
    .contains(&true)
    {
        return Feed { rx, _stop: stop };
    }
    crate::named("widgets", move || {
        let Ok(_com) = status::Worker::new() else {
            return;
        };
        let mut data = Snapshot::default();
        let mut photo_stamp = None;
        let mut pictures = HashMap::new();
        let mut media_events = MediaEvents::default();
        let mut manager = None;
        let metadata = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let timeline = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut fullscreen = Fullscreen::default();
        let mut previous = None;
        let mut minute = None;
        let mut weather_due = [Instant::now(); 2];
        let wall = || {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
        };
        loop {
            if signal.strong_count() == 0 {
                return;
            }
            if !fullscreen.active(&[]).unwrap_or(true) {
                let key = wall().as_secs() / 60;
                if music_on
                    && (metadata.swap(false, std::sync::atomic::Ordering::AcqRel)
                        || minute != Some(key))
                {
                    if manager.is_none() {
                        manager = status::media().ok();
                    }
                    data.music = manager
                        .as_ref()
                        .map(|m| {
                            music(
                                m,
                                &signal,
                                &mut media_events,
                                &mut data,
                                &timeline,
                                &metadata,
                            )
                        })
                        .unwrap_or_default();
                }
                if timeline.swap(false, std::sync::atomic::Ordering::AcqRel)
                    && let Some(s) = manager.as_ref().and_then(|m| status::session(m).ok())
                    && s.SourceAppUserModelId()
                        .is_ok_and(|id| id.to_string_lossy() == data.song.source)
                {
                    anchor(&s, &mut data.song);
                }
                if stats {
                    data.system = system(&mut previous)
                }
                if minute != Some(key) {
                    minute = Some(key);
                    let settings = if world || weather_on || usage_on || stacks_on {
                        crate::settings_text()
                    } else {
                        String::new()
                    };
                    let local = preview::time();
                    if world {
                        data.clocks =
                            clocks(value(&settings, "world_cities").unwrap_or("Dubai"), local);
                    }
                    if usage_on {
                        // The recorder's line comes last: it wins over an old imported one.
                        let today = crate::screentime::text();
                        data.usage = usage(&format!("{settings}\n{today}"), local);
                    }
                    if batteries {
                        data.devices = devices();
                    }
                    if photo {
                        update_photo(&mut photo_stamp, &mut data.photo, photo_key(), |path| {
                            pilot_data::file_preview(path, 256).ok()
                        });
                    }
                    if stacks_on {
                        let shortcuts = matches!(
                            value(&settings, "stacks_shortcuts"),
                            Some("1" | "on" | "true")
                        );
                        data.recent = recent(shortcuts, &mut data.stacks, &mut pictures);
                    }
                    if weather_on {
                        // Deliver local data before a weather request can block on a slow connection.
                        if weather_due.iter().any(|d| Instant::now() >= *d)
                            && tx.try_send(data.clone()).is_ok()
                        {
                            wake()
                        }
                        for (i, due) in weather_due.iter_mut().enumerate() {
                            if Instant::now() < *due {
                                continue;
                            }
                            if signal.strong_count() == 0 {
                                return;
                            }
                            let ok = weather(
                                &settings,
                                if i == 0 { "" } else { "2" },
                                &mut data.weather[i],
                                &mut data.forecast[i],
                            );
                            *due =
                                Instant::now() + Duration::from_secs(if ok { 1800 } else { 120 });
                        }
                    }
                }
                match tx.try_send(data.clone()) {
                    Ok(()) => wake(),
                    Err(mpsc::TrySendError::Full(_)) if music_on => {
                        // A seek or pause must not disappear behind a burst of timeline changes.
                        // The bounded send unblocks on the next UI drain or receiver drop.
                        if tx.send(data.clone()).is_err() {
                            return;
                        }
                        wake();
                    }
                    Err(mpsc::TrySendError::Full(_)) => {}
                    Err(mpsc::TrySendError::Disconnected(_)) => return,
                }
            }
            match closed.recv_timeout(boundary(wall(), if stats { 5 } else { 60 })) {
                Ok(()) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    });
    Feed { rx, _stop: stop }
}

/// Detect desktop layering loss without mistaking an ordinary covering app
/// for the desktop. Only query a single point on the widget, never its content.
pub fn behind_desktop(owner: isize) -> bool {
    use windows::Win32::{
        Foundation::{HWND, POINT, RECT},
        UI::WindowsAndMessaging::*,
    };
    let hwnd = HWND(owner as _);
    let mut r = RECT::default();
    // SAFETY: borrowed HWNDs for read-only queries, stack-backed class buffer.
    unsafe {
        if GetWindowRect(hwnd, &mut r).is_err() {
            return false;
        }
        let point = POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        let root = GetAncestor(WindowFromPoint(point), GA_ROOT);
        if root.is_invalid() || root == hwnd {
            return false;
        }
        let mut class = [0u16; 16];
        let n = GetClassNameW(root, &mut class).max(0) as usize;
        matches!(
            String::from_utf16_lossy(&class[..n]).as_ref(),
            "WorkerW" | "Progman"
        )
    }
}
// Check only the widget bounds. Never capture pixels, titles or application names.
pub fn covered(owner: isize) -> bool {
    use windows::Win32::{
        Foundation::{HWND, POINT, RECT},
        UI::WindowsAndMessaging::*,
    };
    let hwnd = HWND(owner as _);
    let mut r = RECT::default();
    // SAFETY: window handles are borrowed for queries only. Failure leaves timers enabled.
    unsafe {
        if GetWindowRect(hwnd, &mut r).is_err() {
            return false;
        }
        [r.left + 6, (r.left + r.right) / 2, r.right - 6]
            .into_iter()
            .all(|x| {
                [r.top + 6, (r.top + r.bottom) / 2, r.bottom - 6]
                    .into_iter()
                    .all(|y| {
                        let h = WindowFromPoint(POINT { x, y });
                        !h.is_invalid() && h != hwnd && !IsChild(hwnd, h).as_bool()
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn photo_identity_survives_ticks_but_not_new_files() {
        let mut stamp = None;
        let mut image = None;
        let load = |_: &Path| {
            Some(pilot_data::Image {
                width: 1,
                height: 1,
                pixels: vec![0, 0, 0, 255].into(),
            })
        };
        let key =
            |name: &str, secs| Some((PathBuf::from(name), UNIX_EPOCH + Duration::from_secs(secs)));
        update_photo(&mut stamp, &mut image, key("a.png", 0), load);
        let first = image.as_ref().expect("image").pixels.clone();
        update_photo(&mut stamp, &mut image, key("a.png", 0), |_| {
            panic!("reloaded unchanged image")
        });
        assert!(Arc::ptr_eq(&first, &image.as_ref().expect("image").pixels));
        update_photo(&mut stamp, &mut image, key("a.png", 1), load);
        let second = image.as_ref().expect("image").pixels.clone();
        assert!(!Arc::ptr_eq(&first, &second));
        update_photo(&mut stamp, &mut image, key("b.png", 1), load);
        assert!(!Arc::ptr_eq(
            &second,
            &image.as_ref().expect("image").pixels
        ));
        update_photo(&mut stamp, &mut image, None, load);
        assert!(image.is_none());
    }
    #[test]
    fn local_image_paths_only() {
        assert!(allowed_photo(Path::new(r"C:\Fixture\a.JPEG")));
        for invalid in [
            r"\\server\share\a.png",
            "a.gif",
            r"C:\Fixture\a.lnk",
            r"C:\Fixture\a.png.exe",
        ] {
            assert!(!allowed_photo(Path::new(invalid)))
        }
    }
    #[test]
    fn metadata_has_no_empty_lines() {
        assert_eq!(
            music_rows(
                ["Sky\nArc".into(), String::new(), "Field".into()],
                Some(Playback::Paused)
            ),
            ["Sky Arc", "Field", "Paused"]
        );
        assert!(music_rows(Default::default(), Some(Playback::Playing)).is_empty());
    }
    #[test]
    fn no_widgets_means_no_worker() {
        let feed = start_selected(|| panic!("unexpected wake"), &[]);
        assert!(matches!(
            feed.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }
    #[test]
    fn aligns_without_drift() {
        assert_eq!(
            boundary(Duration::from_millis(59472), 60),
            Duration::from_millis(528)
        );
        assert_eq!(boundary(Duration::from_secs(60), 5), Duration::from_secs(5));
    }
    #[test]
    fn recent_skips_partial_downloads_and_dates_are_local() {
        for name in ["a.crdownload", "B.PART", "desktop.ini", "x.tmp"] {
            assert!(partial(name), "{name}");
        }
        assert!(!partial("report.pdf"));
        // 2026-12-17 12:00 UTC is the 17th everywhere but far-east zones; the year and month hold.
        let stamp = (1_797_508_800 + 11_644_473_600) * 10_000_000;
        let (y, m, _) = local_date(stamp).expect("date");
        assert_eq!((y, m), (2026, 12));
    }
    #[test]
    fn stacks_by_type() {
        let p = Path::new("sample.txt");
        assert_eq!(
            pile(p, false, true, 7 * 86400 - 1, false),
            Some("Downloads")
        );
        assert_eq!(pile(p, false, true, 7 * 86400, false), None);
        assert_eq!(pile(p, true, true, 0, false), None);
        assert_eq!(pile(p, false, false, 8 * 86400, false), Some("Documents"));
        assert_eq!(pile(Path::new("a.lnk"), false, false, 0, false), None);
        assert_eq!(kind(Path::new("a.JpG"), false), "Images");
        assert_eq!(kind(Path::new("b.txt"), true), "Folders");
        assert_eq!(kind(Path::new("c.lnk"), false), "Shortcuts");
        assert_eq!(kind(Path::new("d"), false), "Other");
    }
    #[test]
    fn two_cities_and_calendar_day() {
        let input = "weather_city=A\nweather_city2=B\nworld_cities=Dubai|London\nscreentime=2026-02-03|One*3600|Two*120|Three*NaN";
        assert_eq!(value(input, "weather_city2"), Some("B"));
        assert_eq!(city_zone("London"), Some("GMT Standard Time"));
        let mut local = SYSTEMTIME {
            wYear: 2026,
            wMonth: 2,
            wDay: 3,
            ..Default::default()
        };
        assert_eq!(
            usage(input, local),
            ["1 h 2 min today", "One  1 h 0 min", "Two  2 min"]
        );
        local.wDay = 4;
        assert_eq!(usage(input, local), ["No activity today"]);
        // The recorder's own line comes after an old imported one and wins.
        let both = format!("{input}\nscreentime=2026-02-04|Three*120\n");
        assert_eq!(usage(&both, local), ["2 min today", "Three  2 min"]);
    }
    #[test]
    fn city_search_and_outlook_are_bounded() {
        assert!(city_path("A & B").expect("city").ends_with("A%20%26%20B"));
        assert!(city_path("  ").is_none());
        assert!(
            city_result(r#"{"results":[{"name":"Example","latitude":91,"longitude":42}]}"#)
                .is_none()
        );
        let item =
            city_result(r#"{"results":[{"name":"Example","latitude":5.456,"longitude":42}]}"#)
                .expect("valid");
        assert_eq!(
            (item.name.as_str(), item.lat.as_str(), item.lon.as_str()),
            ("Example", "5.46", "42.00")
        );
        let sky=forecast(r#"{"utc_offset_seconds":7200,"daily":{"time":[0,79200,165600],"temperature_2m_max":[0,16.6,null],"temperature_2m_min":[0,8,9],"weather_code":[0,61,63]}}"#).expect("outlook");
        assert_eq!(sky.outlook, [(1, 17, 8, 61)]);
    }
    #[test]
    fn coordinates_are_numeric_only() {
        assert!(forecast_path("0.5", "-180").is_some());
        for invalid in ["NaN", "0&extra=1", "91", ""] {
            assert!(forecast_path(invalid, "0").is_none())
        }
    }
    #[test]
    #[ignore = "explicit public forecast connectivity check"]
    fn public_solar_feed() {
        let mut rows = Vec::new();
        let mut sky = Forecast::default();
        assert!(weather(
            "weather_city=Example\nweather_lat=52.52\nweather_lon=13.405",
            "",
            &mut rows,
            &mut sky
        ));
        assert_eq!(sky.days.len(), 2);
        assert!(sky.hours.len() >= 23 && sky.current.is_some() && rows.len() >= 3);
    }
    #[test]
    fn solar_feed() {
        let path = forecast_path("52.5278", "-13.404").expect("valid");
        assert!(path.contains("latitude=52.53&longitude=-13.40&"));
        let hours = [(1711843200, 0, 0), (1711846800, 0, 0)];
        assert_eq!(
            crate::agenda::civil_offsets("Europe/Berlin", &hours, 0),
            [3600, 7200]
        );
        let f=forecast(r#"{"utc_offset_seconds":18000,"current":{"is_day":0,"cloud_cover":83,"weather_code":63},"daily":{"sunrise":[100,86500],"sunset":[47000,133400]},"hourly":{"time":[3600,7200],"temperature_2m":[10.7,null],"weather_code":[63,0]}}"#).expect("solar");
        assert_eq!(f.days, [(100, 47000), (86500, 133400)]);
        assert_eq!(f.hours, [(3600, 11, 63)]);
        assert_eq!(
            (f.daylight, f.offset, f.cover, f.current),
            (Some(false), 18000, 83, Some(63))
        );
    }
    #[test]
    fn synthetic_forecast() {
        let body = r#"{"current":{"temperature_2m":12,"weather_code":3},"daily":{"temperature_2m_max":[16],"temperature_2m_min":[5]}}"#;
        assert_eq!(
            weather_rows("Vale", body).expect("forecast"),
            ["Vale", "12°  Overcast", "H 16°   L 5°"]
        );
        assert!(weather_rows("Vale", "{}").is_none());
    }
}
