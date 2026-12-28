//! The window's own V2 settings file, with writes mirrored to the V2 parts that read them.
//! V1's glass-settings.txt is only ever read, once, when the V2 file is first created.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};
type Values = BTreeMap<String, String>;
pub const FILE: &str = "glass-v2-settings.txt";
/// Writes wait this long so a drag's many values become one write.
const COALESCE: Duration = Duration::from_millis(80);
// Keys each V2 part reads from its own profile (bar/src/config.rs, glass-core/src/dock.rs,
// bar/src/center/mod.rs). A mirror is written only if that part's file already exists.
const PILOT: &str = "oled_protection bar_logo bar_search bar_status bar_cc bar_style islands bar_spacing bar_size bar_maximised bar_fullscreen bar_winkey bar_clock clock_date clock_seconds bar_24h bar_month bar_day bar_year bar_weekday bar_ampm bar_date_first bar_island_look bar_light bar_outlined bar_bubbles bar_album bar_bare bar_colour bar_light_follow bar_sound bar_scroll bar_wifi bar_bt bar_battery bar_battery_text battery_pct bar_battery_pct_at bar_battery_low bar_charge_anim bar_app_icon bar_app bar_left app_menus bar_tray bar_song bar_detail privacy_dots glass_colour glass_material iphone_style anim reduce_motion anim_live_fps bar_icon_wifi bar_icon_bt bar_icon_sound bar_battery_style cc_layout cal_week bar_idle island_song_icon island_song_colour island_song_details music_bars_sound pause_on_headphones_out live_style live_glow live_tint live_order live_music live_call live_recording live_friday live_privacy live_timer live_stopwatch live_download steam_downloads live_copy live_charging live_battery live_calendar live_bluetooth live_earbuds live_focus live_game live_copied live_shelf live_port live_rain live_vpn live_hotspot ai_status bar_app_glass ai_ask phone_send shelf_shots friday_look friday_listen friday_think friday_speak_look friday_down friday_answer friday_ask key_friday lyrics live_controls lyrics_network lyrics_order lyrics_folder lyrics_script lyrics_custom_url power_warnings presenter_auto google_calendar hold_to_shut_down live_battery_fill mirror_chip speak_key speak_language live_speak prompter_auto spotlight_clips spotlight_clips_clear";
const DOCK: &str = "dock_size dock_position magnify icon_color icon_color_dock_download glass_colour glass_material stack_sort anim anim_layout anim_layout_speed anim_layout_style anim_dock_magnify anim_dock_launch anim_dock_squash anim_minimize anim_minimize_dive anim_bell anim_download anim_dock_progress anim_trash anim_glass_colour anim_glass_colour_speed reduce_motion anim_follow_windows anim_battery_simple dock_fixed_apps dock_fixed_mission dock_fixed_games dock_fixed_downloads dock_fixed_control dock_fixed_trash dock_file_drop";
const NOTIFY: &str = "dnd focus";
const SHELL: &str = "velvet_wallpaper velvet_motion velvet_battery velvet_theme velvet_accent wall_scene depth_motion depth_clock depth_box window_weather oled_rest flash_guard gfx_free_game hide_taskbar minimize_fx key_spotlight key_apps key_mission key_forcequit key_control key_center key_grab key_prompter key_pin key_pill corner_tl corner_tr corner_bl corner_br wallpaper_click desktop_menu desktop_stacks";
/// Shown, never saved: Grab is installed, so its key has a row.
pub const GRAB: &str = "grab_installed";
const HUD: &str = "key_f6 screenshot_thumb";
// Read live from the shared file by the Notification Center (bar/src/center/mod.rs `reload`).
const CENTER: &str = "focus focus_sched_work focus_sched_sleep focus_sched_dnd focus_sched_gaming banner_secs notify_preview login_code_chip message_time_chip dim_widgets clock_rests_on_battery";
// Read from this file by the desktop widgets (glass-sys widget_data.rs, every minute) and
// Spotlight (glass/src/search.rs, each time it opens).
const WIDGETS: &str = "screen_time stacks_shortcuts";
const SPOTLIGHT: &str = "spotlight_web spotlight_rates spotlight_friday spotlight_windows spotlight_reminders spotlight_note spotlight_winsettings spotlight_laptop";
// The Games window's own file (games-window model.rs `Prefs`), read each time it opens.
const GAMES: &str = "games_sort games_showhidden games_moments games_profiles";
// Asked of the shell in the P10 notes (p10-w2-wiring.md, "M3 asks"); written now, acted on once wired.
const ASKED: &str = "keep_awake";
pub fn targets(key: &str) -> [(&'static str, bool); 4] {
    let has = |list: &str| list.split_whitespace().any(|k| k == key);
    [
        (
            "Pilot",
            has(PILOT) || key.starts_with("anim_") || key.starts_with("lyrics_src_"),
        ),
        ("Dock", has(DOCK)),
        ("Notifications", has(NOTIFY)),
        ("Games", has(GAMES)),
    ]
}
/// What a V2 part does with a key today: live, at its next start, or not read yet.
pub fn status(key: &str) -> &'static str {
    let has = |list: &str| list.split_whitespace().any(|k| k == key);
    match key {
        // glass-sys tint.rs switches: the shell polls them, the HUD restarts, ModePicker reads
        // them as it opens a window.
        "solid_glass" | "saver_glass" | "icon_color" | "icon_color_dock_download" => {
            return "live (within a second or two)";
        }
        // The shell's 2 s loop (glass/src/eyes.rs).
        "eye_breaks" => return "live (within a second or two)",
        // glass-sys memory.rs `keep`: the shell's parked screens look every 2 s (glass main.rs).
        "memory" => return "live (within a second or two)",
        // glass-sys live/sky.rs reads the weather for it; both panels ask as they open.
        "glass_fog" => return "live (next panel opens)",
        // glass-sys file_tools: asked each time a list of actions is made.
        "file_tools" => return "live (next menu)",
        // Settings window itself (apply.rs).
        glass_sys::spotify::auth::CLIENT_TARGET => return "live (connect in player queue)",
        "autostart" => return "live (sign-in task)",
        // Settings window itself: the keyboard (lib.rs) and the city lookup.
        "keyboard_light" => return "live (the keyboard itself)",
        "weather_search" => return "live (desktop widgets, next minute)",
        // Priority rows: the stored key is `live_order`.
        k if k.starts_with("prio_") => return "live (bar reloads)",
        // The Dock re-reads its motion keys when the file changes.
        "anim_dock_squash" | "anim_minimize_dive" | "dock_sound_marks" => {
            return "live (Dock, at once)";
        }
        // hud/src/lib.rs `Click`, re-read once a second.
        "volume_click" => return "live (next volume change)",
        // glass-sys muted_talk.rs: asked again each time the settings are saved.
        "mute_nudge" => return "live (at once)",
        // glass-sys sounds.rs: read before each sound.
        "glass_sounds" => return "live (at once)",
        // glass-sys file_tools/lift.rs: asked as a picture is held.
        "lift_subject" => return "live (next picture)",
        // desktop-extras prompter.rs reads them as it opens.
        "prompter_speed" | "prompter_size" => return "live (next teleprompter)",
        // glass-ui liquid.rs `press_light_on`.
        "press_light" => return "live (next click)",
        // desktop-extras cli.rs `shell_corners`: appearance.rs once a second, What's New at start.
        "appearance" | "appearance_battery" => return "live (shell, within a second)",
        "whats_new" => return "next shell start",
        // glass-ui liquid.rs `highlights`.
        "highlights" => return "live (next glass panel open)",
        // glass-sys tint.rs: posted to every Glass process while dragging, then read from here.
        crate::LIQUID => return "live (every open surface)",
        _ => {}
    }
    // Read straight from this file by `GlassV2.exe --shell` (glass/src/main.rs) and its HUD.
    if has(SHELL) {
        return "live (shell reloads)";
    }
    if has(HUD) {
        return "live (HUD restarts)";
    }
    // hud/src/lib.rs: mode and timer read at each Ctrl+Shift+5, the key at the next window change.
    if matches!(key, "key_shot" | "shot_mode" | "shot_timer") {
        return "live (next screenshot)";
    }
    if has(CENTER) {
        return "live (Notification Center reloads)";
    }
    if has(WIDGETS) {
        return "live (desktop widgets, next minute)";
    }
    if has(SPOTLIGHT) {
        return "live (next Spotlight open)";
    }
    if key == crate::facts::CALENDAR {
        return "live (Credential Manager, next calendar refresh)";
    }
    if has(ASKED) {
        return "live (bar reloads)";
    }
    match targets(key) {
        [(_, true), ..] => "live (bar reloads)",
        [_, (_, true), ..] if key == "reduce_motion" || key.starts_with("anim") => {
            "live (Dock, at once)"
        }
        [_, (_, true), ..] => "Dock restart",
        [_, _, (_, true), _] => "Notification Center restart",
        [.., (_, true)] => "live (next Games open)",
        _ => "not read by V2 yet",
    }
}
pub fn parse(text: &str) -> Values {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            (!k.trim().is_empty()).then(|| (k.trim().to_lowercase(), v.trim().to_owned()))
        })
        .collect()
}
/// A file we must not rewrite: not UTF-8, NUL bytes, or a line that isn't a setting.
pub fn corrupt(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return true;
    };
    text.contains('\0')
        || text
            .trim_start_matches('\u{feff}')
            .lines()
            .any(|l| !l.trim().is_empty() && !l.starts_with('#') && !l.contains('='))
}
/// Our own file: glass-core re-reads it, keeps unknown keys and replaces it atomically.
fn write_own(dir: &Path, edits: &[(&str, &str)]) -> std::io::Result<()> {
    match std::fs::read(dir.join(FILE)) {
        Ok(bytes) if corrupt(&bytes) => return Err(std::io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    glass_core::Settings::open(dir, None)?.set_many(edits.iter().copied())
}
/// The component may be saving its own layout at the same time.
fn mirror(dir: &Path, edits: &[(&str, &str)]) -> std::io::Result<()> {
    glass_core::Settings::merge_existing(dir, edits)
}
/// A test's own temp folder.
#[cfg(test)]
struct Temp(PathBuf);
#[cfg(test)]
impl Temp {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }
}
#[cfg(test)]
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[test]
fn a_test_folder_starts_empty_and_leaves_nothing() -> std::io::Result<()> {
    let path = Temp::new("glass-temp").0.clone();
    std::fs::create_dir_all(&path)?;
    std::fs::write(path.join(FILE), "broken")?;
    let dir = Temp::new("glass-temp");
    assert!(!dir.0.exists(), "a stopped run's leftover");
    std::fs::create_dir_all(&dir.0)?;
    drop(dir);
    assert!(!path.exists(), "left behind");
    Ok(())
}
#[test]
fn do_not_disturb_ends_an_old_timed_focus() -> std::io::Result<()> {
    let temp = Temp::new("glass-dnd");
    let root = temp.0.clone();
    std::fs::create_dir_all(Store::dir(&root))?;
    std::fs::write(
        Store::dir(&root).join(FILE),
        "focus=work\r\nfocus_until=638000000000000000\r\nfocus_auto=game\r\n",
    )?;
    let mut s = Store::open(&root, None)?;
    s.set("dnd", "1");
    drop(s);
    let own = parse(&std::fs::read_to_string(Store::dir(&root).join(FILE))?);
    let keys = ["dnd", "focus", "focus_until", "focus_auto"];
    assert_eq!(keys.map(|k| own[k].as_str()), ["1", "", "", ""]);
    Ok(())
}
#[test]
fn component_writes_share_one_lock() -> std::io::Result<()> {
    let temp = Temp::new("glass-mirror");
    let dir = temp.0.clone();
    let file = dir.join(FILE);
    mirror(&dir, &[("focus", "off")])?;
    assert!(!file.exists());
    let mut owner = glass_core::Settings::open(&dir, None)?;
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let other = scope.spawn(|| {
            barrier.wait();
            mirror(&dir, &[("focus", "work")])
        });
        barrier.wait();
        owner.set("cc_layout", "saved")?;
        other.join().expect("mirror writer")
    })?;
    let saved = parse(&std::fs::read_to_string(&file)?);
    assert_eq!(saved["focus"], "work");
    assert_eq!(saved["cc_layout"], "saved");
    owner.set("keep_awake", "hour")?;
    assert!(owner.get("keep_awake_until").is_some());
    owner.set("keep_awake", "off")?;
    assert!(owner.get("keep_awake_until").is_none());
    std::fs::write(&file, "broken")?;
    assert!(mirror(&dir, &[("focus", "off")]).is_err());
    assert_eq!(std::fs::read_to_string(&file)?, "broken");
    Ok(())
}
/// A later mirror can fail after another component already accepted a change.
/// Retry only unfinished edits. Replaying a successful write would undo a
/// newer edit made in that component while we waited.
fn flush(
    home: &Path,
    batch: &Values,
    writes: &AtomicUsize,
    done: &mut [Values; 5],
) -> std::io::Result<()> {
    let mut failure = None;
    for (i, part) in ["Settings", "Pilot", "Dock", "Notifications", "Games"]
        .into_iter()
        .enumerate()
    {
        let edits: Vec<_> = batch
            .iter()
            .filter(|(k, v)| done[i].get(*k) != Some(*v) && (i == 0 || targets(k)[i - 1].1))
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        if edits.is_empty() {
            continue;
        }
        if i == 0 {
            write_own(&Store::dir(home), &edits)?;
            writes.fetch_add(1, Ordering::Relaxed);
        } else if let Err(e) = mirror(&home.join(part), &edits) {
            failure = Some(e);
            continue;
        }
        done[i].extend(edits.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())));
    }
    if let Some(error) = failure {
        return Err(error);
    }
    *done = Default::default();
    Ok(())
}

#[test]
fn retry_keeps_later_component_edits() -> std::io::Result<()> {
    let temp = Temp::new("glass-retry");
    let root = temp.0.clone();
    let mut notifications = glass_core::Settings::open(&root.join("Notifications"), None)?;
    let games = root.join("Games").join(FILE);
    std::fs::create_dir_all(root.join("Games"))?;
    std::fs::write(&games, "broken")?;
    let mut edits = Values::from([
        ("focus".into(), "work".into()),
        ("games_sort".into(), "recent".into()),
    ]);
    let mut done = Default::default();
    let writes = AtomicUsize::new(0);
    assert!(flush(&root, &edits, &writes, &mut done).is_err());
    assert_eq!(
        parse(&std::fs::read_to_string(
            root.join("Notifications").join(FILE)
        )?)["focus"],
        "work"
    );
    notifications.set("focus", "sleep")?;
    edits.insert("games_sort".into(), "name".into());
    std::fs::write(&games, "games_sort=old")?;
    flush(&root, &edits, &writes, &mut done)?;
    assert_eq!(
        parse(&std::fs::read_to_string(
            root.join("Notifications").join(FILE)
        )?)["focus"],
        "sleep"
    );
    assert_eq!(
        parse(&std::fs::read_to_string(&games)?)["games_sort"],
        "name"
    );
    Ok(())
}
/// Older profiles spell some choices differently; fill holes, in memory only, with what the
/// bar really shows for them (bar/src/config.rs `settings`).
fn legacy(v: &mut Values) {
    let get = |k: &str| v.get(k).map_or("", String::as_str);
    let on = |k: &str, def: bool| match get(k) {
        "1" | "true" | "on" => true,
        "0" | "false" | "off" => false,
        _ => def,
    };
    let preset = get("bar_clock");
    let full = preset == "full" || preset.is_empty() && on("clock_date", true);
    let length = |yes: bool| if yes { "short" } else { "off" };
    let flag = |yes: bool| if yes { "1" } else { "0" };
    let separate = on("bar_cc", false);
    let look = get("bar_island_look");
    let mut fill = vec![
        ("bar_weekday", length(full || preset == "day")),
        ("bar_month", length(full)),
        ("bar_day", flag(full)),
        ("bar_status", if separate { "separate" } else { "one" }),
        ("bar_24h", flag(glass_sys::preview::clock_24h())),
        (
            "bar_battery_text",
            if on("battery_pct", separate) {
                "both"
            } else {
                "icon"
            },
        ),
    ];
    if get("islands") == "0" {
        fill.push(("bar_style", "full"));
    }
    // One look now: an empty choice takes the first old tick key that is on (bar config.rs `island_look`).
    if look.is_empty() {
        let old = ["light", "outlined", "bubbles", "album", "bare"]
            .into_iter()
            .find(|n| {
                on(&format!("bar_{n}"), false) || *n == "light" && get("bar_colour") == "light"
            });
        fill.push(("bar_island_look", old.unwrap_or("default")));
    }
    for (k, val) in fill {
        v.entry(k.into()).or_insert_with(|| val.into());
    }
}
/// What a fresh profile shows for a key whose default is not the catalogue's (the Windows clock).
pub fn profile_default(key: &str) -> Option<String> {
    let mut v = Values::new();
    legacy(&mut v);
    v.remove(key)
}
/// The island and lyrics keys the bar reads from its own file and, for holes, from V1's
/// (bar/src/config.rs): the window shows the same, or one click would overwrite them.
fn island(values: &mut Values, root: &Path, v1: Option<&Path>) {
    let ours = |k: &str| {
        k == "lyrics_script"
            || bar::config::island_key(k) && (k.starts_with("live_") || k.starts_with("lyrics"))
    };
    if let Ok(text) = std::fs::read_to_string(root.join("Pilot").join(FILE)) {
        values.retain(|k, _| !ours(k));
        values.extend(parse(&text).into_iter().filter(|(k, _)| ours(k)));
    }
    if let Some(v1) = v1 {
        let mut filled = values.clone();
        bar::config::island_defaults(v1, &mut filled);
        values.extend(filled.into_iter().filter(|(k, _)| ours(k)));
    }
}
/// The Focus choice shows Do Not Disturb (`dnd=1`) as one of the modes.
fn shown_focus(v: &mut Values) {
    if v.get("dnd").is_some_and(|d| d == "1") {
        v.insert("focus".into(), "dnd".into());
    } else if v.get("focus").is_some_and(|f| f == "dnd") {
        v.insert("focus".into(), String::new());
    }
}
pub struct Store {
    root: PathBuf,
    v1: Option<PathBuf>,
    pub values: Values,
    latest: Arc<Mutex<Values>>,
    signal: Option<mpsc::SyncSender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
    /// Set while any change is unsaved after a failed write; cleared by the next success.
    pub failed: Arc<AtomicBool>,
    pub writes: Arc<AtomicUsize>,
    pub corrupt: bool,
    /// Computed text for read-only rows (facts.rs): shown, never written.
    shown: Values,
}
impl Store {
    /// The settings in `text`, to look at only: no file, no import, no writer.
    pub fn peek(text: &str) -> Self {
        Self {
            root: PathBuf::new(),
            v1: None,
            values: parse(text),
            latest: Default::default(),
            signal: None,
            worker: None,
            failed: Default::default(),
            writes: Default::default(),
            corrupt: false,
            shown: Values::new(),
        }
    }
    /// Read the existing profile without invoking import or starting a disk writer.
    #[cfg(test)]
    pub fn read_only(root: &Path) -> Self {
        let mut store = Self::peek("");
        store.root = root.to_owned();
        assert!(
            store.reload() && !store.corrupt && !store.values.is_empty(),
            "No readable Glass profile"
        );
        store
    }
    pub fn dir(root: &Path) -> PathBuf {
        root.join("Settings")
    }
    /// `root` is the V2 profile folder (`%LOCALAPPDATA%\GlassV2`). `v1` is read, never written.
    pub fn open(root: &Path, v1: Option<&Path>) -> std::io::Result<Self> {
        let dir = Self::dir(root);
        let path = dir.join(FILE);
        let corrupt = std::fs::read(&path).is_ok_and(|b| corrupt(&b));
        if !corrupt
            && let Err(e) = glass_core::Settings::open_selected(&dir, v1, crate::catalog::known)
            && e.kind() != std::io::ErrorKind::InvalidData
        {
            return Err(e);
        }
        let latest = Arc::new(Mutex::new(Values::new()));
        let failed = Arc::new(AtomicBool::new(corrupt));
        let writes = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::sync_channel::<()>(1);
        let (pending, fail, count, home) = (
            latest.clone(),
            failed.clone(),
            writes.clone(),
            root.to_owned(),
        );
        let worker = std::thread::Builder::new()
            .name("settings-writer".into())
            .spawn(move || {
                let mut backoff: Option<Duration> = None;
                let mut last_tries = 0;
                let mut done = Default::default();
                loop {
                    let closing = match backoff {
                        None => rx.recv().is_err(),
                        Some(wait) => matches!(
                            rx.recv_timeout(wait),
                            Err(mpsc::RecvTimeoutError::Disconnected)
                        ),
                    };
                    if !closing {
                        std::thread::sleep(COALESCE);
                    }
                    // A copy: values stay pending (and win on reload) until they are on disk.
                    let Ok(batch) = pending.lock().map(|p| p.clone()) else {
                        return;
                    };
                    if batch.is_empty() {
                        backoff = None;
                        if closing {
                            return;
                        }
                        continue;
                    }
                    if flush(&home, &batch, &count, &mut done).is_ok() {
                        if let Ok(mut p) = pending.lock() {
                            p.retain(|k, v| batch.get(k) != Some(v));
                        }
                        fail.store(false, Ordering::Relaxed);
                        backoff = None;
                    } else {
                        fail.store(true, Ordering::Relaxed);
                        let next = backoff.map_or(Duration::from_millis(200), |d| d * 2);
                        backoff = Some(next.min(Duration::from_secs(5)));
                        if closing {
                            last_tries += 1;
                            // ~3 s: antivirus can hold a fresh file briefly; giving up loses the last change.
                            if last_tries >= 15 {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(200));
                        }
                    }
                }
            })?;
        let mut store = Self {
            root: root.to_owned(),
            v1: v1.map(Path::to_owned),
            values: Values::new(),
            latest,
            signal: Some(tx),
            worker: Some(worker),
            failed,
            writes,
            corrupt,
            shown: Values::new(),
        };
        store.reload();
        if glass_sys::companion::installed().is_some() {
            store.show(GRAB, "1".into());
        }
        Ok(store)
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }
    pub fn on(&self, key: &str, def: bool) -> bool {
        match self.get(key) {
            Some("1" | "true" | "on") => true,
            Some("0" | "false" | "off") => false,
            _ => def,
        }
    }
    /// Text for a read-only row, kept across reloads; never written to a file.
    pub fn show(&mut self, key: &str, value: String) {
        self.values.insert(key.into(), value.clone());
        self.shown.insert(key.into(), value);
    }
    /// Applies in memory now; the file follows on the writer thread, coalesced.
    /// Focus is stored as V1 (and Control Center) do: Do Not Disturb is `dnd=1` with `focus` empty,
    /// another mode `focus=<mode>`, with no end time.
    pub fn retry(&self) {
        if let Some(tx) = &self.signal {
            let _ = tx.try_send(());
        }
    }
    pub fn set(&mut self, key: &str, value: &str) {
        // Turning Do Not Disturb on is picking that mode: an old end time must not end it.
        let (key, value) = match (key, value) {
            ("dnd", "1") => ("focus", "dnd"),
            other => other,
        };
        if key == "focus" {
            self.put("dnd", if value == "dnd" { "1" } else { "0" });
            self.put("focus", if value == "dnd" { "" } else { value });
            self.put("focus_until", "");
            // A mode picked here is manual: drop V1's "only while a game runs" marker.
            self.put("focus_auto", "");
            // The Focus tile's icon turns on the one used last.
            if !value.is_empty() {
                self.put("focus_last", value);
            }
        } else {
            self.put(key, value);
        }
        shown_focus(&mut self.values);
    }
    fn put(&mut self, key: &str, value: &str) {
        self.values.insert(key.into(), value.into());
        if self.corrupt {
            return;
        }
        if let Ok(mut l) = self.latest.lock()
            && let Some(tx) = &self.signal
        {
            l.insert(key.into(), value.into());
            let _ = tx.try_send(());
        }
    }
    /// (Re-)read our file, the keys other parts own in theirs, and older spellings.
    /// Unsaved values still win. Returns whether anything shown changed.
    pub fn reload(&mut self) -> bool {
        // Taken before the file is read: the writer drops a value once it is on disk, and one
        // dropped between the two would come back as the old one (a clicked page turned back).
        let unsaved = self.latest.lock().map(|l| l.clone()).unwrap_or_default();
        // A locked or unreadable file keeps what we already show.
        let bytes = match std::fs::read(Self::dir(&self.root).join(FILE)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
            Err(_) => return false,
        };
        self.corrupt = corrupt(&bytes);
        if self.corrupt {
            self.failed.store(true, Ordering::Relaxed);
        }
        let mut values = parse(&String::from_utf8_lossy(&bytes));
        for (part, keys) in [
            ("Pilot", &["cc_layout", "cal_week"][..]),
            ("Notifications", &["dnd", "focus"]),
            (
                "Games",
                &[
                    "games_sort",
                    "games_showhidden",
                    "games_moments",
                    "games_profiles",
                ],
            ),
        ] {
            if let Ok(text) = std::fs::read_to_string(self.root.join(part).join(FILE)) {
                let theirs = parse(&text);
                for k in keys {
                    if let Some(v) = theirs.get(*k) {
                        values.insert((*k).into(), v.clone());
                    }
                }
            }
        }
        island(&mut values, &self.root, self.v1.as_deref());
        legacy(&mut values);
        values.extend(self.shown.clone());
        values.extend(unsaved);
        shown_focus(&mut values);
        let changed = values != self.values;
        self.values = values;
        changed
    }
}
impl Drop for Store {
    fn drop(&mut self) {
        // Closing the channel lets the writer finish the last batch.
        self.signal.take();
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
#[test]
fn file_rules_and_coalescing() -> std::io::Result<()> {
    let temp = Temp::new("p7-settings-test");
    let root = temp.0.clone();
    std::fs::create_dir_all(root.join("Pilot"))?;
    let v1 = root.join("v1.txt");
    let original =
        "\u{feff}bar_light=1\r\ndock_size=60\r\nweather_city=Private Town\r\nprivate_key=x\r\n";
    std::fs::write(&v1, original)?;
    std::fs::write(root.join("Pilot").join(FILE), "cc_layout=keep\r\n")?;
    let own = Store::dir(&root).join(FILE);
    {
        let mut s = Store::open(&root, Some(&v1))?;
        // Imported read-only: known keys only, V1 untouched.
        assert_eq!(s.get("dock_size"), Some("60"));
        assert!(s.get("private_key").is_none());
        assert_eq!(std::fs::read_to_string(&v1)?, original);
        // An unknown key written by someone else survives our writes.
        std::fs::write(&own, std::fs::read_to_string(&own)? + "future_key=7\r\n")?;
        for v in 36..=72 {
            s.set("dock_size", &v.to_string());
        }
        s.set("bar_light", "0");
        s.set("oled_protection", "0");
        s.set("velvet_wallpaper", "1");
        s.set("velvet_motion", "73");
        s.set("velvet_battery", "still");
        s.set("velvet_theme", "0");
        s.set("velvet_accent", "1");
    }
    let text = std::fs::read_to_string(&own)?;
    let saved = parse(&text);
    assert_eq!(saved["dock_size"], "72");
    assert_eq!(saved["future_key"], "7");
    assert_eq!(saved["bar_light"], "0");
    // Mirrors: the bar's existing file gets its key; a missing Dock profile is not created.
    let pilot = parse(&std::fs::read_to_string(root.join("Pilot").join(FILE))?);
    assert_eq!(
        (pilot["bar_light"].as_str(), pilot["cc_layout"].as_str()),
        ("0", "keep")
    );
    assert_eq!(pilot["oled_protection"], "0");
    assert_eq!(saved["oled_protection"], "0");
    for (key, value) in [
        ("velvet_wallpaper", "1"),
        ("velvet_motion", "73"),
        ("velvet_battery", "still"),
        ("velvet_theme", "0"),
        ("velvet_accent", "1"),
    ] {
        assert_eq!(saved[key], value);
        assert!(!pilot.contains_key(key));
    }
    assert!(!root.join("Dock").exists());
    // Coalescing: 37 drag values plus one switch became at most a handful of writes.
    {
        let mut s = Store::open(&root, None)?;
        let writes = s.writes.clone();
        for v in 0..200 {
            s.set("live_glow", &(v % 29).to_string());
        }
        drop(s);
        assert!(
            writes.load(Ordering::Relaxed) <= 3,
            "{}",
            writes.load(Ordering::Relaxed)
        );
    }
    // A locked file: the change stays pending, the note shows, and it lands once the lock goes.
    {
        use std::os::windows::fs::OpenOptionsExt;
        let mut s = Store::open(&root, None)?;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&own)?;
        s.set("bar_year", "1");
        std::thread::sleep(Duration::from_millis(700));
        assert!(s.failed.load(Ordering::Relaxed));
        assert!(!s.reload() && s.get("bar_year") == Some("1"));
        drop(lock);
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!s.failed.load(Ordering::Relaxed));
        assert_eq!(parse(&std::fs::read_to_string(&own)?)["bar_year"], "1");
    }
    // A corrupt file is never overwritten.
    let bad = b"bar_light=1\r\nthis is not a setting\r\n".to_vec();
    std::fs::write(&own, &bad)?;
    {
        let mut s = Store::open(&root, None)?;
        assert!(s.corrupt);
        s.set("bar_light", "0");
    }
    assert_eq!(std::fs::read(&own)?, bad);
    std::fs::write(&own, [b'a', b'=', 0xff])?;
    assert!(Store::open(&root, None)?.corrupt);
    assert!(write_own(&Store::dir(&root), &[("a", "b")]).is_err());
    assert_eq!(std::fs::read(&own)?, [b'a', b'=', 0xff]);
    Ok(())
}
/// The folder watch wakes the window while the writer is still replacing the file.
#[test]
fn a_reload_during_the_write_keeps_the_new_value() -> std::io::Result<()> {
    let temp = Temp::new("glass-reload-race");
    let root = temp.0.clone();
    std::fs::create_dir_all(Store::dir(&root))?;
    // A long file: reading it takes long enough for the writer to finish in between.
    let mut file = "settings_page=Old\r\n".to_owned();
    for i in 0..5000 {
        file += &format!("filler_{i}=1\r\n");
    }
    std::fs::write(Store::dir(&root).join(FILE), file)?;
    let mut s = Store::open(&root, None)?;
    for n in 0..20 {
        let page = format!("Page {n}");
        s.set("settings_page", &page);
        let end = std::time::Instant::now() + COALESCE + Duration::from_millis(60);
        while std::time::Instant::now() < end {
            s.reload();
            assert_eq!(s.get("settings_page"), Some(&*page), "write {n}");
        }
    }
    Ok(())
}
#[test]
fn focus_is_stored_as_v1_and_control_center() -> std::io::Result<()> {
    let temp = Temp::new("m3-focus-test");
    let root = temp.0.clone();
    std::fs::create_dir_all(root.join("Notifications"))?;
    let nc = root.join("Notifications").join(FILE);
    std::fs::write(&nc, "dnd=0\r\n")?;
    std::fs::create_dir_all(Store::dir(&root))?;
    std::fs::write(
        Store::dir(&root).join(FILE),
        "focus_until=638000000000000000\r\n",
    )?;
    let read = |p: &Path| std::fs::read_to_string(p).map(|t| parse(&t));
    {
        let mut s = Store::open(&root, None)?;
        s.set("focus", "dnd");
        // Do Not Disturb shows as a Focus mode and is dnd=1 with no mode.
        assert_eq!((s.get("focus"), s.get("dnd")), (Some("dnd"), Some("1")));
        s.set("dnd", "0");
        assert_eq!(s.get("focus"), Some(""));
        s.set("focus", "work");
        s.show("about_log", "3 KB".into());
    }
    let own = read(&Store::dir(&root).join(FILE))?;
    assert_eq!(
        (&own["focus"][..], &own["dnd"][..], &own["focus_until"][..]),
        ("work", "0", "")
    );
    assert_eq!(own["focus_last"], "work");
    assert!(
        !own.contains_key("about_log"),
        "shown text is never written"
    );
    // Control Center's own file gets the same mode, and its change shows on reload.
    let theirs = read(&nc)?;
    assert_eq!((&theirs["focus"][..], &theirs["dnd"][..]), ("work", "0"));
    std::fs::write(&nc, "dnd=1\r\nfocus=\r\n")?;
    let mut s = Store::open(&root, None)?;
    s.show("about_log", "3 KB".into());
    s.reload();
    assert_eq!(
        (s.get("focus"), s.get("about_log")),
        (Some("dnd"), Some("3 KB"))
    );
    // The new pages' keys are live.
    for k in [
        "focus",
        "focus_sched_sleep",
        "keep_awake",
        crate::facts::CALENDAR,
    ] {
        assert!(!crate::catalog::soon(k), "{k}: {}", status(k));
    }
    // Games keys go to the Games window's own file; widget and Spotlight keys stay here.
    assert!(targets("games_sort")[3].1 && !targets("games_sort")[0].1);
    assert_eq!(status("games_showhidden"), "live (next Games open)");
    assert_eq!(status("games_moments"), "live (next Games open)");
    assert_eq!(status("screen_time"), "live (desktop widgets, next minute)");
    assert_eq!(status("live_game"), "live (bar reloads)");
    drop(s);
    Ok(())
}
#[test]
fn no_dock_motion_switch_asks_for_a_dock_restart() {
    for key in DOCK
        .split_whitespace()
        .filter(|k| k.starts_with("anim") || *k == "reduce_motion")
    {
        assert_ne!(status(key), "Dock restart", "{key}");
    }
}
#[test]
fn island_rows_show_what_the_bar_uses() -> std::io::Result<()> {
    let temp = Temp::new("glass-island");
    let root = temp.0.clone();
    std::fs::create_dir_all(root.join("Pilot"))?;
    std::fs::create_dir_all(Store::dir(&root))?;
    // Settings' own file is a stale one-time import.
    std::fs::write(
        Store::dir(&root).join(FILE),
        "live_order=call\r\nlive_vpn=1\r\n",
    )?;
    std::fs::write(root.join("Pilot").join(FILE), "live_call=0\r\n")?;
    let v1 = root.join("v1.txt");
    std::fs::write(
        &v1,
        "live_order=music,call\r\nlyrics_src_genius=0\r\nlive_call=1\r\n",
    )?;
    let mut s = Store::open(&root, Some(&v1))?;
    assert_eq!(s.get("live_order"), Some("music,call"));
    assert_eq!(s.get("lyrics_src_genius"), Some("0"));
    assert_eq!(s.get("live_call"), Some("0"), "the bar's own file wins");
    assert_eq!(s.get("live_vpn"), None, "the bar never saw it");
    for key in [
        "lyrics_order",
        "lyrics_folder",
        "lyrics_script",
        "lyrics_custom_url",
        "lyrics_src_genius",
    ] {
        assert!(targets(key)[0].1, "{key}");
        assert_eq!(status(key), "live (bar reloads)");
    }
    s.set("lyrics_src_genius", "1");
    drop(s);
    let pilot = parse(&std::fs::read_to_string(root.join("Pilot").join(FILE))?);
    assert_eq!(pilot["lyrics_src_genius"], "1");
    Ok(())
}
