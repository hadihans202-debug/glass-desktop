//! Bar settings can be read from an isolated V2 profile or supplied to fixture renders.
use crate::*;
use glass_sys::{preview, tint::AppLook};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
type Values = BTreeMap<String, String>;
const KEYS: &str = "oled_protection bar_logo bar_search bar_status bar_cc bar_style islands bar_spacing bar_size bar_maximised bar_fullscreen bar_winkey bar_clock clock_date clock_seconds bar_24h bar_month bar_day bar_year bar_weekday bar_ampm bar_date_first bar_island_look bar_light bar_outlined bar_bubbles bar_album bar_bare bar_colour bar_light_follow bar_sound bar_scroll bar_wifi bar_bt bar_battery bar_battery_text battery_pct bar_battery_pct_at bar_battery_low bar_charge_anim bar_app_icon bar_app bar_left app_menus bar_tray bar_song bar_detail privacy_dots glass_colour glass_material iphone_style anim reduce_motion anim_live_fps bar_icon_wifi bar_icon_bt bar_icon_sound bar_battery_style cc_layout logo_essentials cal_week tray_pins tray_hidden power_warnings presenter_auto hold_to_shut_down";
const ISLAND_KEYS: &str = "companion_position bar_idle island_song_icon island_song_colour island_song_details music_bars_sound pause_on_headphones_out live_style live_glow live_tint live_order live_music live_call live_recording live_friday friday_on friday_large_island friday_captions live_privacy live_timer live_stopwatch live_download steam_downloads live_copy live_charging live_battery live_calendar live_bluetooth live_earbuds live_focus live_game live_copied live_shelf live_port live_rain live_vpn live_hotspot ai_status bar_app_glass ai_ask phone_send shelf_shots friday_look friday_listen friday_think friday_speak_look friday_down friday_answer friday_ask key_friday lyrics lyrics_order lyrics_folder lyrics_custom_url live_battery_fill mirror_chip speak_key speak_language live_speak prompter_auto spotlight_clips spotlight_clips_clear";
pub fn island_key(key: &str) -> bool {
    ISLAND_KEYS.split_whitespace().any(|k| k == key)
        || key
            .strip_prefix("lyrics_offset_")
            .is_some_and(|id| id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        || ["lyrics_src_", "lyrics_off_"]
            .iter()
            .any(|prefix| key.starts_with(prefix))
            && key.len() < 64
            && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn legacy_key(key: &str) -> bool {
    KEYS.split_whitespace().any(|k| k == key)
        || key.starts_with("anim_")
            && key.len() < 64
            && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn known(key: &str) -> bool {
    legacy_key(key) || island_key(key)
}
// Older profiles predate these keys. Only fill holes, in memory, including on V2 reload.
// Never copy owner URLs or local paths into a newly created V2 file.
pub fn island_defaults(path: &Path, values: &mut Values) {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path) else {
        return;
    };
    let mut text = String::new();
    if file.take(1_048_577).read_to_string(&mut text).is_err() || text.len() > 1_048_576 {
        return;
    }
    let mut defaults = Values::new();
    for (k, v) in text
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|l| l.split_once('='))
    {
        let key = k.trim().to_ascii_lowercase();
        if (island_key(&key) || key == "lyrics_script" && Path::new(v.trim()).is_absolute())
            && !values.contains_key(&key)
        {
            defaults.insert(key, v.trim().to_owned());
        }
    }
    values.extend(defaults);
}
pub fn overrides(args: &[String]) -> Result<Values> {
    let mut map = Values::new();
    for pair in args.chunks(2) {
        if pair.len() != 2 || pair[0] != "--set" {
            return Err("unknown option".into());
        }
        let (k, v) = pair[1].split_once('=').ok_or("unknown option")?;
        if !known(k) && k != "live_fixture"
            || v.is_empty()
            || v.len() > 64
            || !v
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err("unknown option".into());
        }
        map.insert(k.into(), v.into());
    }
    Ok(map)
}
pub use glass_core::{glass_color as color, glass_fill};
const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
type Looks = BTreeMap<String, AppLook>;
/// `bar_app_glass`, as Settings writes it: base64 of UTF-8 lines `app_key|clear|solid|hidden`.
/// Bad lines are skipped.
pub(crate) fn app_glass(value: &str) -> Looks {
    let (mut bytes, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for c in value.bytes().take_while(|&c| c != b'=') {
        let Some(v) = B64.iter().position(|&x| x == c) else {
            return Looks::new();
        };
        (acc, bits) = (acc << 6 | v as u32, bits + 6);
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits) as u8);
        }
    }
    String::from_utf8(bytes)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (app, look) = line.trim().rsplit_once('|')?;
            let look = match look {
                "clear" => AppLook::Clear,
                "solid" => AppLook::Solid,
                "hidden" => AppLook::Hidden,
                _ => return None,
            };
            (!app.is_empty()).then(|| (app.to_owned(), look))
        })
        .collect()
}
/// The value to save; `Same` entries are left out.
pub(crate) fn app_glass_value(looks: &Looks) -> String {
    let text: String = looks
        .iter()
        .filter_map(|(app, look)| {
            let word = match look {
                AppLook::Same => return None,
                AppLook::Clear => "clear",
                AppLook::Solid => "solid",
                AppLook::Hidden => "hidden",
            };
            Some(format!("{app}|{word}\n"))
        })
        .collect();
    let mut out = String::new();
    for c in text.as_bytes().chunks(3) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= c.len() {
                B64[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}
#[test]
fn app_looks_round_trip_and_skip_bad_lines() {
    let looks = Looks::from([
        ("chrome.exe".to_owned(), AppLook::Clear),
        ("Calc!App".to_owned(), AppLook::Hidden),
        ("x.exe".to_owned(), AppLook::Same),
    ]);
    let back = app_glass(&app_glass_value(&looks));
    assert_eq!(back.len(), 2);
    assert_eq!(back.get("chrome.exe"), Some(&AppLook::Clear));
    assert_eq!(back.get("Calc!App"), Some(&AppLook::Hidden));
    // "a|bright", "|clear", "noline"
    assert!(app_glass("YXxicmlnaHQKfGNsZWFyCm5vbGluZQ==").is_empty());
    assert!(app_glass("not base64!").is_empty() && app_glass("").is_empty());
    for key in ["bar_app_glass", "ai_ask", "phone_send", "shelf_shots"] {
        assert!(island_key(key), "{key}");
    }
}
/// The ONE island look: `bar_island_look`, else (old files) the first old tick key set, else the
/// old light colour. Stale tick keys never add a second look.
pub fn island_look<'a>(get: &dyn Fn(&str) -> &'a str) -> &'a str {
    let look = get("bar_island_look");
    if !look.is_empty() {
        return look;
    }
    for (key, name) in [
        ("bar_light", "light"),
        ("bar_outlined", "outlined"),
        ("bar_bubbles", "bubbles"),
        ("bar_album", "album"),
        ("bar_bare", "bare"),
    ] {
        if matches!(get(key), "1" | "true" | "on") {
            return name;
        }
    }
    if get("bar_colour") == "light" {
        "light"
    } else {
        ""
    }
}
pub fn settings(values: Values) -> Settings {
    let get = |key: &str| values.get(key).map_or("", String::as_str);
    let on = |key: &str, default: bool| match get(key) {
        "1" | "true" | "on" => true,
        "0" | "false" | "off" => false,
        _ => default,
    };
    let preset = get("bar_clock");
    let full = preset == "full" || preset.is_empty() && on("clock_date", true);
    let length = |key: &str, default: bool| match get(key) {
        "off" => Length::Off,
        "long" => Length::Long,
        "short" => Length::Short,
        _ if default => Length::Short,
        _ => Length::Off,
    };
    let clock = Clock {
        weekday: length("bar_weekday", full || preset == "day"),
        month: length("bar_month", full),
        day: on("bar_day", full),
        year: on("bar_year", false),
        seconds: on("clock_seconds", false),
        h24: on("bar_24h", get("bar_24h").is_empty() && preview::clock_24h()),
        ampm: on("bar_ampm", false),
        date_first: on("bar_date_first", true),
    };
    let indicators = [
        ("bar_sound", Route::Sound),
        ("bar_wifi", Route::Wifi),
        ("bar_bt", Route::Bluetooth),
        ("bar_battery", Route::Battery),
    ]
    .into_iter()
    .filter_map(|(k, r)| on(k, true).then_some(r))
    .collect();
    let looks = match island_look(&get) {
        "light" => LIGHT,
        "outlined" => OUTLINE,
        "bubbles" => BUBBLES,
        "album" => ALBUM,
        "bare" => BARE,
        _ => 0,
    };
    let separate = match get("bar_status") {
        "one" => false,
        "separate" => true,
        _ => on("bar_cc", false),
    };
    Settings {
        looks,
        clock,
        indicators,
        separate,
        compact: get("bar_size") == "compact",
        spacing: match get("bar_spacing") {
            "tight" => Spacing::Tight,
            "gap" | "float" => Spacing::Gap,
            _ => Spacing::Flush,
        },
        style: match get("bar_style") {
            "auto" => Style::Automatic,
            "full" => Style::Full,
            "" if get("islands") == "0" => Style::Full,
            _ => Style::Islands,
        },
        melt: get("bar_maximised") == "melt",
        charge: match get("bar_charge_anim") {
            "shimmer" => Charge::Shimmer,
            "none" => Charge::None,
            _ => Charge::Pulse,
        },
        percent: match get("bar_battery_text") {
            "icon" => BatteryText::Icon,
            "low" => BatteryText::Low,
            "both" | "text" => BatteryText::Both,
            _ if on("battery_pct", separate) => BatteryText::Both,
            _ => BatteryText::Icon,
        },
        inside: get("bar_battery_pct_at") == "inside",
        low: on("bar_battery_low", true),
        logo: on("bar_logo", false),
        search: on("bar_search", false),
        app: on("bar_app", true),
        app_icon: get("bar_app_icon") != "off",
        mono: !matches!(get("bar_app_icon"), "colour" | "color" | "original"),
        wifi_bars: get("bar_icon_wifi") == "bars",
        battery_style: match get("bar_battery_style") {
            "outline" => BatteryStyle::Outline,
            "solid" => BatteryStyle::Solid,
            "slim" => BatteryStyle::Slim,
            _ => BatteryStyle::Segments,
        },
        bt_badge: get("bar_icon_bt") == "badge",
        sound_bars: get("bar_icon_sound") == "bars",
        menus: matches!(get("bar_left"), "" | "menus") && on("app_menus", true),
        tray: matches!(get("bar_tray"), "always" | "hover"),
        privacy: on("privacy_dots", true),
        song: on("bar_song", true),
        detail: on("bar_detail", false),
        fps: if get("anim_live_fps").parse::<u32>().is_ok_and(|f| f < 30) {
            15
        } else {
            30
        },
        animations: on("anim", true),
        reduce: on("reduce_motion", false),
        wallpaper: 0,
        tone: None,
        wash: color(get("glass_colour")),
        frosted: get("glass_material") == "frosted",
        squircle: on("iphone_style", false),
        live: activities::Options::from_values(&values),
        lyrics: lyrics::Options::from_values(&values),
        options: values,
    }
    .followed()
}
/// The bar is solid black (Settings > OLED protection).
pub fn black(values: &Values) -> bool {
    values
        .get("oled_protection")
        .is_some_and(|v| !matches!(v.as_str(), "0" | "off" | "false"))
}
impl Settings {
    /// Settings > Menu Bar "Light pills follow light or dark mode" (V1 MenuBar.Look): the
    /// light look turns back to the dark pills while Windows is dark. Re-run on a theme change.
    pub fn follow_theme(&mut self, windows_light: bool) {
        let get = |key: &str| self.options.get(key).map_or("", String::as_str);
        let picked = island_look(&get) == "light";
        let light =
            picked && (windows_light || !matches!(get("bar_light_follow"), "1" | "true" | "on"));
        if light {
            self.looks |= LIGHT
        } else {
            self.looks &= !LIGHT
        }
        self.live.light = light;
    }
    /// These settings for a surface in one tone: its light or dark plates and their ink.
    pub fn toned(&self, tone: glass_ui::Tone) -> Self {
        let mut s = self.clone();
        s.tone = Some(tone);
        s.live.light = tone == glass_ui::Tone::Light;
        if s.live.light {
            s.looks |= LIGHT
        } else {
            s.looks &= !LIGHT
        }
        s
    }
    /// The theme read only when the follow switch is on (no registry read otherwise).
    fn followed(mut self) -> Self {
        if self
            .options
            .get("bar_light_follow")
            .is_some_and(|v| matches!(v.as_str(), "1" | "true" | "on"))
        {
            self.follow_theme(glass_ui::Tone::windows() == glass_ui::Tone::Light)
        }
        self
    }
}
#[test]
fn light_pills_follow_windows_when_asked() {
    let pick = |pairs: &[(&str, &str)]| {
        settings(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
    };
    let mut s = pick(&[("bar_light", "1"), ("bar_light_follow", "1")]);
    s.follow_theme(false);
    assert!(!s.enabled(LIGHT) && !s.live.light);
    s.follow_theme(true);
    assert!(s.enabled(LIGHT) && s.live.light);
    // Without the switch the light pills stay light in dark mode; a dark pick stays dark.
    let mut s = pick(&[("bar_light", "1")]);
    s.follow_theme(false);
    assert!(s.enabled(LIGHT));
    let mut s = pick(&[("bar_light_follow", "1")]);
    s.follow_theme(true);
    assert!(!s.enabled(LIGHT));
}
// A single pending value per preference. File I/O never runs in the input loop.
struct Preferences {
    latest: Arc<Mutex<Values>>,
    signal: Option<std::sync::mpsc::SyncSender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Preferences {
    fn new(path: PathBuf) -> std::io::Result<Self> {
        let latest = Arc::new(Mutex::new(Values::new()));
        let pending = latest.clone();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::Builder::new()
            .name("panel-preferences".into())
            .spawn(move || {
                let mut open = true;
                while open {
                    open = rx.recv().is_ok();
                    // A copy: a change stays pending until it is on disk, so one that could not
                    // be written goes out with the next save or when the shell ends.
                    let Ok(changes) = pending.lock().map(|p| p.clone()) else {
                        return;
                    };
                    if changes.is_empty() {
                        continue;
                    }
                    let done = || {
                        if let Ok(mut p) = pending.lock() {
                            p.retain(|k, v| changes.get(k) != Some(v))
                        }
                    };
                    // A single publish avoids exposing a partially applied batch.
                    // Keep the retry on this worker, bounded even during shutdown.
                    for attempt in 0..6 {
                        let save = glass_core::Settings::open(&path, None).and_then(|mut file| {
                            file.set_many(changes.iter().map(|(k, v)| (k.as_str(), v.as_str())))
                        });
                        match save {
                            Ok(()) => {
                                done();
                                break;
                            }
                            // No retry can write this value.
                            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
                                done();
                                let _ =
                                    glass_core::log(&path, glass_core::Event::SettingsUnavailable);
                                break;
                            }
                            Err(_) if attempt == 5 => {
                                let _ =
                                    glass_core::log(&path, glass_core::Event::SettingsUnavailable);
                                break;
                            }
                            Err(_) => std::thread::sleep(std::time::Duration::from_millis(
                                40 * (attempt + 1),
                            )),
                        }
                    }
                }
            })?;
        Ok(Self {
            latest,
            signal: Some(tx),
            worker: Some(worker),
        })
    }
    fn save(&self, k: &str, v: String) {
        if let Ok(mut latest) = self.latest.lock()
            && let Some(tx) = &self.signal
        {
            latest.insert(k.into(), v);
            let _ = tx.try_send(());
        }
    }
}
impl Drop for Preferences {
    fn drop(&mut self) {
        self.signal.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
/// Hands a re-read to the bar; true when it must be woken.
fn hand_over(read: Result<(Settings, Vec<String>)>, slot: &Mutex<Option<Settings>>) -> bool {
    // A failed read (a locked or half-written file) changes nothing: defaults would replace the
    // owner's bar, and the next pin would save over their lists.
    let Ok((s, _)) = read else {
        return false;
    };
    slot.lock().is_ok_and(|mut slot| slot.replace(s).is_none())
}
#[test]
fn a_failed_settings_read_keeps_the_last_good_values() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-badread-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("glass-v2-settings.txt");
    // Not UTF-8: the read fails the way a locked or half-written file does.
    let bad: &[u8] = b"tray_pins=a\n\xff\xfe\n";
    std::fs::write(&file, bad)?;
    assert!(read(&dir, None, &Values::new()).is_err());
    let slot = Mutex::new(None);
    assert!(!hand_over(read(&dir, None, &Values::new()), &slot));
    assert!(slot.lock().is_ok_and(|s| s.is_none()));
    assert_eq!(std::fs::read(&file)?, bad);
    std::fs::write(&file, "bar_cc=1\n")?;
    assert!(hand_over(read(&dir, None, &Values::new()), &slot));
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
pub struct Profile {
    prefs: Preferences,
    _watch: preview::Changes,
    rx: Arc<Mutex<Option<Settings>>>,
    pub initial: Settings,
    pub games: Vec<String>,
}
fn read(dir: &Path, base: Option<&Path>, overrides: &Values) -> Result<(Settings, Vec<String>)> {
    let source = glass_core::Settings::open_selected(dir, base, |key| {
        legacy_key(key) || key == "games_manual"
    })?;
    let mut values = source.selected(known);
    // Kept when empty too, or a removed script would be refilled from V1's file below.
    if let Some(script) = source.get("lyrics_script") {
        values.insert("lyrics_script".into(), script.trim().to_owned());
    }
    if let Some(path) = base {
        island_defaults(path, &mut values);
    }
    values.extend(
        overrides
            .iter()
            .filter(|(k, _)| known(k) || k.as_str() == "live_fixture")
            .map(|(k, v)| (k.clone(), v.clone())),
    );
    // Neither network permission nor hardware control may come from V1 or --set.
    // Toast ownership and filters are local to V2, never imported or overridden by CLI.
    for key in activities::TOAST_KEYS
        .iter()
        .copied()
        .chain(["toast_owner"])
    {
        if let Some(value) = source.get(key) {
            values.insert(key.to_owned(), value.to_owned());
        }
    }
    if let Some(v @ ("0" | "1")) = source.get("lyrics_network") {
        values.insert("lyrics_network".into(), v.into());
    }
    // "1" turns writes on in a preview, "0" off in the shell (panels::live).
    if let Some(v @ ("0" | "1")) = source.get("live_controls") {
        values.insert("live_controls".into(), v.into());
    }
    let games = glass_core::decode(source.get("games_manual").unwrap_or_default(), 3)
        .into_iter()
        .filter_map(|row| row.into_iter().next())
        .collect();
    // Profiles predating OLED care opt in without writing a preference.
    values
        .entry("oled_protection".into())
        .or_insert_with(|| "1".into());
    Ok((settings(values), games))
}
impl Profile {
    pub fn open(overrides: Values) -> Result<Self> {
        let dir = std::env::var_os("GLASS_V2_PREVIEW_DIR")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join(r"GlassV2\Pilot"))
            })
            .ok_or("no profile")?;
        let original =
            PathBuf::from(r"C:\Program Files\G14 Tools\ModePicker\Glass\glass-settings.txt");
        if !dir.is_absolute() || original.parent() == Some(dir.as_path()) {
            return Err("unsafe directory".into());
        }
        let (initial, games) = read(
            &dir,
            original.is_file().then_some(original.as_path()),
            &overrides,
        )?;
        let rx = Arc::new(Mutex::new(None));
        let tx = rx.clone();
        let path = dir.clone();
        let wake = preview::wake();
        let watch = preview::Changes::new(&dir, move || {
            let new = read(
                &path,
                original.is_file().then_some(original.as_path()),
                &overrides,
            );
            if hand_over(new, &tx) {
                wake()
            }
        })?;
        Ok(Self {
            initial,
            games,
            _watch: watch,
            prefs: Preferences::new(dir)?,
            rx,
        })
    }
    pub fn save_layout(&self, layout: String) {
        self.prefs.save("cc_layout", layout)
    }
    /// V1's tray choices (`tray_pins`, `tray_hidden`), from [`crate::tray_pin`].
    pub fn save_tray(&self, (pins, hidden): (String, String)) {
        self.prefs.save("tray_pins", pins);
        self.prefs.save("tray_hidden", hidden)
    }
    pub fn save_essentials(&self, value: bool) {
        self.prefs
            .save("logo_essentials", u8::from(value).to_string())
    }
    /// V1's per-song lyric timing (`lyrics_offset_<hash>`, seconds).
    pub fn save_lyric_offset(&self, (key, seconds): (String, String)) {
        self.prefs.save(&key, seconds)
    }
    pub(crate) fn save_app_glass(&self, value: String) {
        self.prefs.save("bar_app_glass", value)
    }
    pub fn save_week(&self, week: bool) {
        self.prefs.save("cal_week", u8::from(week).to_string())
    }
    pub fn take(&self) -> Option<Settings> {
        let mut s = self.rx.lock().ok()?.take()?;
        // A choice still on its way to the file is newer than what was read from it.
        if let Ok(pending) = self.prefs.latest.lock() {
            s.options
                .extend(pending.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        Some(s)
    }
}
pub(crate) use glass_core::{linear, luminance};
fn readable(rgb: u32, light: bool) -> u32 {
    if rgb == 0 {
        return 0;
    }
    let y = luminance(rgb);
    let channel = |n| {
        let mut v = linear(rgb, n);
        if light && y < 0.6 {
            v += (1. - v) * (0.6 - y) / (1. - y)
        }
        if !light && y > 0.1 {
            v *= 0.1 / y
        }
        let s = if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        };
        ((s * 255.).round() as u32) << n
    };
    channel(16) | channel(8) | channel(0)
}
impl Settings {
    pub fn bar_wash(&self) -> u32 {
        let raw = match self.options.get("bar_colour").map(String::as_str) {
            Some("glass") => self.wash,
            Some("wallpaper") => self.wallpaper,
            _ => 0,
        };
        if self.wallpaper != 0 && !self.enabled(LIGHT) && !self.enabled(BARE) {
            raw
        } else {
            readable(raw, self.enabled(LIGHT) && !self.enabled(BARE))
        }
    }
    pub fn menu_wash(&self, r: Route) -> u32 {
        if self
            .options
            .get("glass_colour")
            .is_some_and(|v| v == "permenu")
        {
            match r {
                Route::Battery => color("mint"),
                Route::Wifi | Route::Bluetooth => color("ocean"),
                Route::Sound => color("lavender"),
                Route::Center => color("graphite"),
                Route::Clock => color("ruby"),
                Route::Focus => 0x5e5ce6,
                _ => 0,
            }
        } else {
            self.wash
        }
    }
    pub fn palette(&mut self, d: &Data, accent: u32) {
        // Runs on every theme change (preview.rs epoch): the light pills follow it.
        *self = std::mem::take(self).followed();
        self.wallpaper = accent & 0xffffff;
        self.wash = match self.options.get("glass_colour").map(String::as_str) {
            Some("wallpaper") => accent & 0xffffff,
            Some("perapp") => d.logo.as_ref().map_or(0, |image| {
                let mut sum = [0u64; 3];
                let mut n = 0u64;
                for pixel in image
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[3] > 200)
                {
                    n += 1;
                    for (count, &value) in sum.iter_mut().zip(pixel) {
                        *count += u64::from(value)
                    }
                }
                let [b, g, r] = sum.map(|v| (v / n.max(1)) as u32);
                (r << 16) | (g << 8) | b
            }),
            _ => self.wash,
        }
    }
}
#[test]
fn palette_and_player() {
    let mut s = settings(Values::from([("glass_colour".into(), "wallpaper".into())]));
    s.palette(&Data::default(), 0xff123456);
    assert_eq!(s.wash, 0x123456);
    let mut player = draw::Player::default();
    player.action(860);
    player.action(862);
    player.action(864);
    assert!(
        player.repeat == glass_sys::controls::RepeatMode::All && player.toggle && player.shuffle
    );
    player.seek_fraction(0.5, 120);
    assert_eq!(player.seek, Some(60));
    player.seek_fraction(-0.1, 120);
    assert_eq!(player.seek, Some(0));
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imported() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "bar-import-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir)?;
        let copy = dir.join("fixture");
        let body = "bar_cc=1\nbar_island_look=bubbles\nbar_bt=0\nbar_icon_wifi=bars\nbar_24h=1\nanim_live_fps=15\nlive_controls=1\ncc_layout=sound:w\nlyrics_network=1\nlyrics_src_folder=0\nlyrics_offset_deadbeef=0.5\nlyrics_script=forbidden\nlive_style=glow\nlive_stopwatch=0\nai_status=0\npause_on_headphones_out=0\nunrelated=fixture\n";
        std::fs::write(&copy, body)?;
        let (s, _) = read(&dir, Some(&copy), &Values::new())?;
        assert!(
            s.separate
                && s.clock.h24
                && s.enabled(BUBBLES)
                && s.wifi_bars
                && !s.indicators.contains(&Route::Bluetooth)
        );
        assert_eq!(s.fps, 15);
        assert_eq!(s.options["live_style"], "glow");
        assert_eq!(s.options["live_stopwatch"], "0");
        assert_eq!(s.options["pause_on_headphones_out"], "0");
        assert_eq!(s.options["ai_status"], "0");
        assert_eq!(s.options["lyrics_offset_deadbeef"], "0.5");
        assert!(!s.options.contains_key("lyrics_script"));
        assert!(overrides(&["--set".into(), "lyrics_script=x.exe".into()]).is_err());
        let mut imported = Values::new();
        std::fs::write(&copy, body.replace("forbidden", r"C:\Fixture\lyrics.py"))?;
        island_defaults(&copy, &mut imported);
        assert!(imported.contains_key("lyrics_script"));
        std::fs::write(&copy, body)?;
        assert!(!s.options.contains_key("lyrics_network"));
        assert!(overrides(&["--set".into(), "lyrics_network=1".into()]).is_err());
        assert!(!s.options.contains_key("live_controls"));
        assert!(overrides(&["--set".into(), "live_controls=1".into()]).is_err());
        let prefs = Preferences::new(dir.clone())?;
        for value in ["sound:s", "sound:w", "display:w"] {
            prefs.save("cc_layout", value.into())
        }
        prefs.save("cal_week", "1".into());
        prefs.save("lyrics_network", "1".into());
        prefs.save("live_style", "plain".into());
        drop(prefs);
        let (stored, _) = read(&dir, Some(&copy), &Values::new())?;
        assert_eq!(stored.options["live_style"], "plain");
        assert!(
            !std::fs::read_to_string(dir.join("glass-v2-settings.txt"))?
                .contains("lyrics_src_folder")
        );
        assert_eq!(stored.options["cc_layout"], "display:w");
        assert_eq!(stored.options["cal_week"], "1");
        assert_eq!(stored.options["lyrics_network"], "1");
        assert_eq!(stored.options["lyrics_src_folder"], "0");
        glass_core::Settings::open(&dir, None)?.set("live_controls", "1")?;
        assert_eq!(
            read(&dir, None, &Values::new())?.0.options["live_controls"],
            "1"
        );
        let config = dir.join("glass-v2-settings.txt");
        assert!(!std::fs::read_to_string(&config)?.contains("unrelated"));
        let map = overrides(&[
            "--set".into(),
            "bar_status=one".into(),
            "--set".into(),
            "bar_island_look=album".into(),
            "--set".into(),
            "anim_press_speed=1.5".into(),
        ])?;
        let (s, _) = read(&dir, None, &map)?;
        // One look only: the override replaces the imported bubbles.
        assert!(!s.separate && s.enabled(ALBUM) && !s.enabled(BUBBLES));
        assert_eq!(
            animations::resolve(&s, &Data::default(), glass_ui::Preset::Default, "press").speed,
            1.5
        );
        assert_eq!(std::fs::read_to_string(&copy)?, body);
        assert!(overrides(&["--set".into(), "unknown=1".into()]).is_err());
        std::fs::remove_file(copy)?;
        std::fs::remove_file(config.with_extension("lock"))?;
        std::fs::remove_file(config)?;
        // A transient sharing violation can leave a diagnostic even after
        // the retried batch succeeded. Only remove this fixture's own log.
        let log = dir.join("glass-v2.log");
        if log.exists() {
            std::fs::remove_file(log)?;
        }
        std::fs::remove_dir(dir)?;
        Ok(())
    }
}
/// Control Center > Edit, as the shell saves it and a restart reads it.
#[test]
fn an_edited_layout_comes_back_after_a_restart() -> Result<()> {
    use control_center::{
        grid::{Edit, Tile},
        ui::Action,
    };
    let dir = std::env::temp_dir().join(format!("glass-layout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("glass-v2-settings.txt"),
        "cc_layout=conn:s,focus:s,power:s,display:w\n",
    )?;
    let start = || -> Result<control_center::state::State> {
        let s = read(&dir, None, &Values::new())?.0;
        Ok(panels::initial(&s, Time::SAMPLE))
    };
    let mut cc = start()?;
    assert!(cc.grid.contains(Tile::Presenter), "the new tile is offered");
    for (tile, edit) in [
        (Tile::Presenter, Edit::Remove),
        (Tile::Night, Edit::Add),
        (Tile::Display, Edit::Move(-1)),
    ] {
        cc.dispatch(Action::Change(tile, edit), 0, |_| false);
        let prefs = Preferences::new(dir.clone())?;
        prefs.save("cc_layout", cc.grid.text());
        drop(prefs);
        assert!(start()?.grid == cc.grid);
    }
    assert!(!start()?.grid.contains(Tile::Presenter), "removed for good");
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
#[test]
fn a_change_that_could_not_be_written_is_not_forgotten() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-unsaved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("glass-v2-settings.txt");
    std::fs::write(&file, "half a li")?;
    let prefs = Preferences::new(dir.clone())?;
    prefs.save("cc_layout", "sound:w".into());
    let start = std::time::Instant::now();
    while !dir.join("glass-v2.log").exists() {
        assert!(start.elapsed().as_secs() < 10, "the failure is logged");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    std::fs::write(&file, "bar_cc=1\n")?;
    prefs.save("cal_week", "1".into());
    drop(prefs);
    let s = read(&dir, None, &Values::new())?.0;
    assert_eq!(s.options["cc_layout"], "sound:w");
    assert_eq!(s.options["cal_week"], "1");
    assert_eq!(s.options["bar_cc"], "1");
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
#[test]
fn scroll_and_steam_switches_reach_the_bar() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-switches-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("glass-v2-settings.txt"),
        "bar_scroll=0\nsteam_downloads=0\n",
    )?;
    let (s, _) = read(&dir, None, &Values::new())?;
    for key in ["bar_scroll", "steam_downloads"] {
        assert_eq!(s.options.get(key).map(String::as_str), Some("0"), "{key}");
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
#[test]
fn a_removed_lyrics_script_stays_removed() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let v1 = dir.join("v1.txt");
    std::fs::write(&v1, "lyrics_script=C:\\Fixture\\lyrics.py\n")?;
    std::fs::write(dir.join("glass-v2-settings.txt"), "lyrics_script=\n")?;
    let (s, _) = read(&dir, Some(&v1), &Values::new())?;
    assert_eq!(s.options.get("lyrics_script").map(String::as_str), Some(""));
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
#[test]
fn the_windows_key_switch_is_a_bar_setting() {
    assert!(legacy_key("bar_winkey"));
}
