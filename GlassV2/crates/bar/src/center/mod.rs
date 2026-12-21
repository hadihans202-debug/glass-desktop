//! Separate preview session. Only explicit live mode subscribes to Windows.
mod budget;
pub use budget::{budget, offscreen_frames};
mod cue;
mod gallery;
pub mod grid;
mod list;
mod reminders;
mod widgets;
use super::Result;
use glass_sys::{
    desktop::{self, Fullscreen, WindowEvents},
    notifications::{self as feed, Card, Id},
    preview,
};
use glass_ui::{Done, Event, Host, Input, Kind, Material, Motion, Node, Paint, Preset, Role, Ui};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    path::Path,
    time::{Duration, Instant},
};
type Parts = Vec<(u32, u32, Node)>;
const WHITE: u32 = 0xfffafbff;
const MUTED: u32 = 0xffdee2eb;
const BLUE: u32 = 0xff8acaff;
const WIDTH: u32 = 356;
fn rect(w: u32, h: u32, color: u32, r: f32) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: color,
            radius: r,
            border: None,
        },
    )?
    .continuous(true))
}
thread_local! {static FINISH:std::cell::Cell<(u32,bool,u32)>=const{std::cell::Cell::new((0,false,0))};}
fn light() -> bool {
    glass_core::luminance(FINISH.get().2) > 0.32
}
fn ink(color: u32) -> u32 {
    if light() {
        match color {
            WHITE => 0xff151d2a,
            MUTED => 0xff414958,
            BLUE => 0xff075cad,
            _ => color,
        }
    } else {
        color
    }
}
fn panel_tone(appearance: &str, apps_light: bool) -> u32 {
    let light = match appearance {
        "light" => true,
        "dark" => false,
        _ => apps_light,
    };
    if light { 0xcccccc } else { 0x182233 }
}
#[test]
fn bright_wallpaper_does_not_force_white_notification_cards() {
    let mut o = Options::default();
    o.values.insert("glass_colour".into(), "wallpaper".into());
    for (choice, system, expected) in [
        ("dark", true, false),
        ("light", false, true),
        ("auto", false, false),
        ("", true, true),
    ] {
        let wallpaper = if expected { 0x101010 } else { 0xfafafa };
        configure(&o, (wallpaper, panel_tone(choice, system)));
        assert_eq!(light(), expected);
        assert_eq!(FINISH.get().0, wallpaper);
    }
}
fn current_finish(o: &Options) -> (u32, u32) {
    (
        preview::glass_tone(),
        panel_tone(o.get("appearance"), glass_sys::theme::apps_light()),
    )
}
fn configure(o: &Options, (wallpaper, tone): (u32, u32)) {
    let wash = match o.get("glass_colour") {
        "wallpaper" => wallpaper,
        "permenu" => glass_core::glass_color("graphite"),
        key => glass_core::glass_color(key),
    };
    FINISH.set((wash, o.get("glass_material") == "frosted", tone));
}
fn glass(w: u32, h: u32, key: usize) -> Result<Node> {
    let (wash, frosted, tone) = FINISH.get();
    let tint = glass_core::glass_fill(wash, tone, frosted);
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: tint,
            radius: 22.,
            border: Some(0x75ffffff),
        },
    )?
    .keyed(key)
    .continuous(true)
    .readable_tint()
    .material(Material {
        squircle: true,
        wash,
        frosted,
        active: true,
    })
    .transparent())
}
fn text(ui: &Ui, s: &str, n: f32, w: u32, color: u32) -> Result<Node> {
    Ok(ui.label(
        s,
        n,
        if color == WHITE { 600 } else { 450 },
        w,
        false,
        ink(color),
    )?)
}
fn chip(ui: &Ui, s: &str, w: u32, id: usize, on: bool) -> Result<Node> {
    let label =
        text(ui, s, 12., w - 10, if on { 0xffffffff } else { WHITE })?.keyed((1usize << 54) + id);
    let (a, b) = label.size();
    Ok(rect(
        w,
        28,
        if on {
            0xff1667c6
        } else if light() {
            0x18152336
        } else {
            0x25ffffff
        },
        14.,
    )?
    .keyed(id)
    .with_children(vec![((w - a) / 2, (28 - b) / 2, label)])?)
}
fn lines(ui: &Ui, s: &str, size: f32, width: u32, ink: u32) -> Result<Vec<Node>> {
    let mut out = Vec::new();
    for line in s.lines() {
        let mut rest = line.trim();
        while !rest.is_empty() {
            let ends: Vec<_> = rest
                .char_indices()
                .skip(1)
                .map(|(i, _)| i)
                .chain([rest.len()])
                .take(width as usize)
                .collect();
            let (mut lo, mut hi) = (0, ends.len());
            while lo + 1 < hi {
                let mid = (lo + hi) / 2;
                if text(ui, &rest[..ends[mid]], size, 8192, ink)?.size().0 <= width {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            let n = ends[lo];
            let mut end = n;
            if n < rest.len() {
                end = rest[..n]
                    .rfind(char::is_whitespace)
                    .filter(|x| *x > 0)
                    .unwrap_or(n);
            }
            out.push(text(ui, &rest[..end], size, width, ink)?);
            rest = rest[end..].trim_start();
        }
    }
    Ok(out)
}
fn ago(at: i64) -> String {
    if at < feed::today() {
        return if at >= feed::yesterday() {
            "Yesterday".into()
        } else {
            format!(
                "{}d",
                ((feed::today() - at) / (86400 * feed::SECOND) + 1).max(2)
            )
        };
    }
    let seconds = (feed::now() - at).max(0) / feed::SECOND;
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),

        _ => format!("{}d", seconds / 86400),
    }
}
fn chat_card(n: &Card) -> bool {
    feed::actions::chat(&n.app) && !(n.body.is_empty() && n.title == "Notification")
}
fn note_fill(light: bool, mix: f32) -> u32 {
    let (base, liquid) = if light {
        (0xaaffffff_u32, 0x36ffffff_u32)
    } else {
        (0x24ffffff, 0x3544536d)
    };
    [0, 8, 16, 24].into_iter().fold(0, |out, n| {
        let a = ((base >> n) & 255) as f32;
        let b = ((liquid >> n) & 255) as f32;
        out | (((a + (b - a) * mix).round() as u32) << n)
    })
}
#[test]
fn notification_glass_keeps_the_wallpaper_under_the_card() {
    for (light, original) in [(true, 0xaaffffff), (false, 0x24ffffff)] {
        assert_eq!(note_fill(light, 0.), original);
        assert!(note_fill(light, 1.) >> 24 < 60);
        assert_eq!(glass_core::luminance(note_fill(light, 1.)) > 0.5, light);
    }
}
fn message(ui: &Ui, n: &Card, w: u32, id: usize, hover: bool) -> Result<Node> {
    let logo = if let Some(i) = &n.icon {
        Node::leaf(
            20,
            20,
            Paint::Image {
                width: i.width,
                height: i.height,
                bgra: i.pixels.clone(),
            },
        )?
    } else {
        let k = (n.id.0 % 5) as usize;
        rect(
            20,
            20,
            [0xff337de4, 0xff9973e7, 0xff23846b, 0xffbd6836, 0xffb74778][k],
            6.,
        )?
        .with_children(vec![(
            4,
            4,
            ui.symbol(
                ['\u{e8bd}', '\u{e787}', '\u{eb9f}', '\u{e706}', '\u{e8b7}'][k],
                12.,
                WHITE,
            )?
            .keyed(id + 10),
        )])?
    };
    let mut parts: Parts = vec![
        (
            14,
            12,
            rect(20, 22, 0x650a1226, 6.)?
                .keyed(id + 9)
                .with_children(vec![(0, 0, logo), (0, 0, glass_ui::face_light(20, false)?)])?,
        ),
        (
            42,
            13,
            text(ui, &n.name.replace(['\n', '\r'], " "), 12., w - 206, WHITE)?.keyed(id + 8),
        ),
    ];
    let stamp = text(ui, &ago(n.id.1), 11., 68, MUTED)?;
    parts.push((
        w - 16 - stamp.size().0 - if hover || id != 10 { 29 } else { 0 },
        14,
        stamp.keyed(id + 11),
    ));
    if hover {
        parts.push((w - 38, 7, chip(ui, "×", 26, id + 1, false)?));
    }
    let mut y = 40;
    for (s, size, color) in [(&n.title, 15., WHITE), (&n.body, 13., MUTED)] {
        for line in lines(
            ui,
            s,
            size,
            if id != 10 && color == WHITE {
                w - 82
            } else {
                w - 32
            },
            color,
        )?
        .into_iter()
        .take(150)
        {
            let h = line.size().1;
            parts.push((16, y, line.keyed((1usize << 55) + id * 4096 + y as usize)));
            y += h + 2;
        }
    }
    if id != 10 && chat_card(n) {
        parts.push((16, y + 6, chip(ui, "Reply in app", 122, id + 2, false)?));
        y += 34;
    }
    if hover && id == 10 && !n.buttons.is_empty() {
        let more = n.buttons.len() > 2;
        let bw = if more { 130 } else { 154 };
        for (i, b) in n.buttons.iter().take(2).enumerate() {
            parts.push((
                16 + i as u32 * (bw + 8),
                y + 6,
                chip(ui, &b.label, bw, id + 2 + i, i == 0)?,
            ))
        }
        if more {
            parts.push((
                w - 56,
                y + 6,
                chip(ui, "…", 40, 14, false)?.accessible("More actions", Role::Button),
            ))
        }
        y += 34
    }
    Ok(Node::leaf(
        w,
        y + 14,
        Paint::Rect {
            argb: if id == 10 {
                0x16ffffff
            } else {
                note_fill(light(), glass_ui::optical_mix())
            },
            radius: 16.,
            border: Some(0x52ffffff),
        },
    )?
    .continuous(true)
    .keyed(id)
    // A card opens (or folds its deck) on click: a button, so it presses at 0.97.
    .accessible(
        if n.title.is_empty() {
            &n.name
        } else {
            &n.title
        },
        Role::Button,
    )
    .with_children(parts)?)
}
fn schedule(rule: &str, day: usize, min: u16) -> bool {
    let p: Vec<_> = rule.split('|').collect();
    if p.len() != 4 || p[0] != "1" || p[1].len() != 7 {
        return false;
    }
    let (Ok(a), Ok(b)) = (p[2].parse::<u16>(), p[3].parse::<u16>()) else {
        return false;
    };
    if a >= 1440 || b >= 1440 {
        return false;
    }
    let yesterday = a >= b && min < b;
    let index = (day + if yesterday { 6 } else { 0 }) % 7;
    p[1].as_bytes()[index] == b'1' && (yesterday || min >= a && (a >= b || min < b))
}
#[derive(Default)]
struct Options {
    modified: Option<(std::time::SystemTime, u64)>,
    values: BTreeMap<String, String>,
    games: Vec<String>,
    dnd: bool,
    /// Focus mode set from Control Center (work, gaming, sleep), from the same file as `dnd`.
    focus_mode: String,
    /// When that file last changed: the newer of it and the shared file (Settings) holds Focus.
    own_at: Option<std::time::SystemTime>,
}
/// Control Center's Focus (V1 Focus.Set): "dnd" is `dnd=1`, another mode `focus=<mode>`, "" off.
/// The notification center takes it at its next check (within a minute).
/// Settings reads and writes the shared file, so it gets the same Focus (V1 Set also clears
/// the end time and the automatic source).
pub(crate) fn save_focus(mode: &str) {
    timed_focus(mode, 0, false)
}
pub(crate) fn timed_focus(mode: &str, end: i64, extend: bool) {
    let (dnd, focus) = if mode == "dnd" {
        ("1", "")
    } else {
        ("0", mode)
    };
    Options::save("dnd", dnd);
    Options::save("focus", focus);
    if let Ok(mut shared) = glass_core::shared() {
        let until = if end > 0 {
            end.to_string()
        } else {
            String::new()
        };
        let since = if end == 0 {
            String::new()
        } else if extend {
            shared.get("focus_since").unwrap_or_default().to_owned()
        } else {
            control_center::focus::now_ticks().to_string()
        };
        let _ = shared.set_many([
            ("dnd", dnd),
            ("focus", focus),
            ("focus_until", &until),
            ("focus_since", &since),
            ("focus_auto", ""),
        ]);
    }
}
/// The Focus mode on now ("dnd", "work", "gaming", "sleep" or ""), from the newer file.
pub(crate) fn load_focus(s: &mut control_center::state::State) {
    let o = Options::load(true);
    s.focus_mode = o.chosen(false).into();
    s.focus_until = if s.focus_mode.is_empty() {
        0
    } else {
        o.get("focus_until").parse().unwrap_or(0)
    };
    for (i, (mode, _)) in control_center::ui::FOCUS_MODES.iter().enumerate() {
        if let Some(list) = o.values.get(&format!("focus_{mode}")) {
            s.focus_apps.lists[i].clone_from(list);
        }
    }
    s.focus_apps.include_saved();
}
fn incoming(card: &Card) -> bool {
    let text = [
        card.title.trim().to_lowercase(),
        card.body.trim().to_lowercase(),
    ];
    !text.iter().any(|s| s.contains("missed"))
        && text.iter().any(|s| {
            [
                "incoming call",
                "incoming voice call",
                "incoming video call",
            ]
            .iter()
            .any(|p| {
                s.strip_prefix(p)
                    .is_some_and(|r| r.chars().next().is_none_or(|ch| !ch.is_alphanumeric()))
            }) || ["is calling", "is calling you"].iter().any(|p| {
                s.strip_suffix(p)
                    .is_some_and(|r| r.is_empty() || r.ends_with(' '))
            })
        })
}
impl Options {
    fn load(live: bool) -> Self {
        if !live {
            return Self::default();
        }
        let mut s = Self::default();
        s.reload(Self::path());
        for (key, value) in Self::own() {
            match key.as_str() {
                "desktop_layout" | "files_source" => {
                    s.values.insert(key, value);
                }
                "dnd" => s.dnd = value == "1",
                "focus" => s.focus_mode = value,
                _ => {}
            }
        }
        s.own_at = Self::own_at();
        s
    }
    fn own_at() -> Option<std::time::SystemTime> {
        Self::preferences()
            .and_then(|dir| dir.join("glass-v2-settings.txt").metadata().ok())
            .and_then(|m| m.modified().ok())
    }
    fn own() -> Vec<(String, String)> {
        let Some(file) = Self::preferences()
            .and_then(|dir| std::fs::read_to_string(dir.join("glass-v2-settings.txt")).ok())
        else {
            return vec![];
        };
        file.lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.into(), v.into()))
            .collect()
    }
    /// Take Do Not Disturb and Focus as Control Center last set them.
    fn refocus(&mut self) {
        let own = Self::own();
        let get = |k: &str| own.iter().find(|p| p.0 == k).map(|p| p.1.as_str());
        self.dnd = get("dnd") == Some("1");
        self.focus_mode = get("focus").unwrap_or_default().into();
        self.own_at = Self::own_at();
    }
    /// The shared V2 settings file (`glass_core::shared`, which imports V1's once on first open).
    fn path() -> &'static Path {
        static PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
        PATH.get_or_init(|| {
            let _ = glass_core::shared();
            glass_core::settings_dir()
                .unwrap_or_default()
                .join("glass-v2-settings.txt")
        })
    }
    fn widget_style(&self) -> Vec<(String, String)> {
        self.values
            .iter()
            .filter(|(k, _)| {
                k.starts_with("glass_") || matches!(k.as_str(), "dim_widgets" | "oled_protection")
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
    fn reload(&mut self, path: &Path) -> bool {
        let Ok(meta) = path.metadata() else {
            return false;
        };
        let Ok(stamp) = meta.modified() else {
            return false;
        };
        if self.modified == Some((stamp, meta.len())) {
            return false;
        }
        let Ok(raw) = std::fs::read_to_string(path) else {
            return false;
        };
        if raw.is_empty() {
            return false;
        }
        let mut s = Self {
            dnd: self.dnd,
            focus_mode: std::mem::take(&mut self.focus_mode),
            own_at: self.own_at,
            modified: Some((stamp, meta.len())),
            ..Default::default()
        };
        for line in raw.trim_start_matches('\u{feff}').lines() {
            if let Some((k, v)) = line.split_once('=') {
                if k == "games_manual" {
                    s.games = glass_core::decode(v, 3)
                        .into_iter()
                        .filter_map(|r| r.into_iter().next())
                        .collect()
                } else if k.starts_with("notify_pause_")
                    || k.starts_with("live_")
                    || k == "focus"
                    || k.starts_with("glass_")
                    || k.starts_with("focus_")
                    || k.starts_with("widget_")
                    || k == "lyrics"
                    || k.starts_with("lyrics_")
                    || k.starts_with("wsize_")
                    || k.starts_with("pos_")
                    || k.starts_with("anim")
                    || matches!(
                        k,
                        "banner_secs"
                            | "dnd"
                            | "notify_preview"
                            | "dim_widgets"
                            | "oled_protection"
                            | "reduce_motion"
                    )
                {
                    s.values.insert(k.into(), v.into());
                }
            }
        }
        *self = s;
        true
    }
    fn preferences() -> Option<std::path::PathBuf> {
        Some(
            std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
                .join("GlassV2")
                .join("Notifications"),
        )
    }
    fn save(key: &str, value: &str) {
        if let Some(dir) = Self::preferences()
            && let Ok(mut settings) = glass_core::Settings::open(&dir, None)
        {
            let _ = settings.set(key, value);
        }
    }
    fn get(&self, k: &str) -> &str {
        self.values.get(k).map_or("", String::as_str)
    }
    // V1 stores UTC .NET ticks. The Windows feed uses FILETIME ticks.
    const EPOCH: i64 = 504_911_232_000_000_000;
    fn paused(&self, app: &str, at: i64) -> Option<i64> {
        let key = feed::pause_key(app)?;
        let end = self
            .get(&key)
            .parse::<i64>()
            .ok()?
            .checked_sub(Self::EPOCH)?;
        (end > at && end <= 2_650_467_743_999_999_999).then_some(end)
    }
    fn pause(&mut self, app: &str, minutes: Option<u32>, at: i64, live: bool) -> bool {
        let Some(key) = feed::pause_key(app) else {
            return false;
        };
        let value = match minutes {
            None => "0".into(),
            Some(m) => {
                let Some(end) = feed::pause_end(at, m) else {
                    return false;
                };
                (end + Self::EPOCH).to_string()
            }
        };
        if live
            && glass_core::shared()
                .and_then(|mut store| store.set(&key, &value))
                .is_err()
        {
            return false;
        }
        self.values.insert(key, value);
        true
    }
    fn protect(&self, card: &mut Card) {
        if self.get("notify_preview") == "never" {
            let n = std::sync::Arc::make_mut(card);
            n.title = String::from("Notification");
            n.buttons.clear();
            n.body.clear()
        }
    }
    /// Focus as the newer file left it: Control Center's / the NC's own, or the shared one
    /// (Settings; V1's state imported once).
    fn chosen(&self, game: bool) -> &str {
        let shared = if self.get("dnd") == "1" {
            "dnd"
        } else {
            self.get("focus")
        };
        let own = if self.dnd { "dnd" } else { &self.focus_mode };
        if self.own_at > self.modified.map(|m| m.0) && own != shared {
            return own;
        }
        let mode = shared;
        let expiry = self.get("focus_until").parse::<i64>().unwrap_or(0);
        let ended = expiry > 0 && expiry <= control_center::focus::now_ticks();
        // V1 Focus auto: Gaming that a game turned on lasts only while a game runs.
        let auto = mode == "gaming" && self.get("focus_auto") == "game" && !game;
        if ended || auto { "" } else { mode }
    }
    #[cfg(test)]
    fn focus(&self, game: bool) -> bool {
        !self.active_mode(game).is_empty()
    }
    fn active_mode(&self, game: bool) -> &str {
        let chosen = self.chosen(game);
        if !chosen.is_empty() {
            return chosen;
        }
        if game && self.get("focus_sched_gaming") != "0" {
            return "gaming";
        }
        let t = preview::time();
        ["work", "sleep", "dnd"]
            .into_iter()
            .find(|m| {
                schedule(
                    self.get(&format!("focus_sched_{m}")),
                    (t.wDayOfWeek as usize + 6) % 7,
                    t.wHour * 60 + t.wMinute,
                )
            })
            .unwrap_or("")
    }
    fn allowed(&self, mode: &str, card: &Card) -> bool {
        if mode.is_empty() || card.id.0 == u32::MAX {
            return true;
        }
        if card.app.is_empty() {
            return mode != "dnd";
        }
        let list = self
            .values
            .get(&format!("focus_{mode}"))
            .map_or_else(|| control_center::focus::defaults(mode), String::as_str);
        incoming(card)
            || control_center::focus::listed(list, &card.name)
            || control_center::focus::listed(list, &card.app)
    }
    fn motion(&self, key: &str) -> Motion {
        Motion::resolve(
            Preset::Default,
            key,
            |k| self.values.get(k).map(String::as_str),
            glass_ui::windows_motion().unwrap_or(false),
            false,
            false,
        )
    }
    /// Re-read Windows animations, power and the game gate (on each open).
    pub(super) fn fresh(&self, key: &str) -> Motion {
        Motion::current(Preset::Default, key, |k| {
            self.values.get(k).map(String::as_str)
        })
    }
    fn duration(&self) -> Duration {
        Duration::from_secs(
            self.get("banner_secs")
                .parse::<u64>()
                .unwrap_or(6)
                .clamp(1, 60),
        )
    }
}
struct Surface<'a> {
    host: Host<'a>,
    input: Input,
    keys: Vec<usize>,
}
impl<'a> Surface<'a> {
    fn parts(&mut self) -> (&mut Input, &mut Host<'a>, &[usize]) {
        (&mut self.input, &mut self.host, &self.keys)
    }
}
fn type_unit(text: &mut String, high: &mut Option<u16>, c: u16) {
    let prior = high.take();
    if c == 8 {
        text.pop();
        return;
    }
    if (0xd800..=0xdbff).contains(&c) {
        *high = Some(c);
        return;
    }
    let ch = if (0xdc00..=0xdfff).contains(&c) {
        prior.and_then(|v| char::decode_utf16([v, c]).next()?.ok())
    } else {
        char::from_u32(c.into())
    };
    if let Some(ch) = ch
        && !ch.is_control()
        && text.len() + ch.len_utf8() <= 1024
    {
        text.push(ch)
    }
}
#[test]
fn draft_unicode() {
    let mut s = String::new();
    let mut h = None;
    for c in "A🎵".encode_utf16() {
        type_unit(&mut s, &mut h, c)
    }
    assert_eq!(s, "A🎵");
    type_unit(&mut s, &mut h, 8);
    assert_eq!(s, "A");
    assert_eq!(ago(feed::today() - 1), "Yesterday");
}
/// A Windows toast no longer listed. Reminders (no app) are Glass's own, never listed.
fn withdrawn(card: &Card, listed: &[Card]) -> bool {
    !card.app.is_empty() && !listed.iter().any(|c| c.id == card.id)
}
#[test]
fn ended_call_closes_its_banner() {
    let cards = feed::fixtures(2, feed::now());
    assert!(!withdrawn(&cards[0], &cards));
    assert!(withdrawn(&cards[0], &cards[1..]));
    let reminder = Card::new(feed::Note {
        app: String::new(),
        ..(*cards[0]).clone()
    });
    assert!(!withdrawn(&reminder, &[]));
}
// Rotate the displayed bindings together, leaving the shared inbox order intact.
fn advance_actions(card: &mut Card) -> bool {
    if card.buttons.len() <= 2 {
        return false;
    }
    std::sync::Arc::make_mut(card).buttons.rotate_left(2);
    true
}

#[test]
fn overflow_keeps_reply_binding_and_inbox_order() {
    let mut card = timer_card(0);
    assert!(!advance_actions(&mut card));
    for i in 0..3 {
        let mut button = feed::actions::Button::default();
        button.label = i.to_string();
        button.input = (i == 2).then(|| "reply".into());
        std::sync::Arc::make_mut(&mut card).buttons.push(button);
    }
    let inbox = card.clone();
    for expected in ["2", "1", "0"] {
        assert!(advance_actions(&mut card));
        assert_eq!(card.buttons[0].label, expected);
        assert_eq!(card.buttons[0].input.is_some(), expected == "2");
        assert_eq!(inbox.buttons[0].label, "0");
    }
}

struct Banner<'a> {
    // MenuFocus must restore the prior foreground before DestroyWindow.
    reply: Option<(glass_ui::MenuFocus, usize, String)>,
    high: Option<u16>,
    retry_requested: bool,
    sending: Option<(Option<Instant>, std::sync::mpsc::Receiver<bool>)>,
    surface: Surface<'a>,
    card: Card,
    until: Instant,
    held: bool,
    updates: u32,
    deferred: Option<Card>,
}
/// V1 Countdown.Done's note. Its own id range, so it never matches a Windows notification.
fn timer_card(at: i64) -> Card {
    std::sync::Arc::new(feed::Note {
        id: Id(u32::MAX, at),
        app: String::new(),
        icon: None,
        buttons: vec![],
        name: "Timer".into(),
        title: "Timer done".into(),
        body: "Your timer has ended".into(),
    })
}
#[test]
fn timer_banner_is_its_own_note() {
    let c = timer_card(42);
    assert_eq!((c.name.as_str(), c.title.as_str()), ("Timer", "Timer done"));
    assert!(c.id == Id(u32::MAX, 42));
}
fn banner_tree(ui: &Ui, card: &Card, hover: bool) -> Result<Node> {
    let body = message(ui, card, WIDTH, 10, hover)?;
    let h = body.size().1.min(banner_limit());
    let body = if body.size().1 > h {
        body.viewport(h)?.keyed(2)
    } else {
        body
    };
    Ok(glass(WIDTH, h, 1)?.with_children(vec![(0, 0, body)])?)
}
/// Margin around the banner window (no root clip) so the bouncy drop's overshoot
/// (~2 DIP) is drawn instead of cut, without a clear strip in the tree (H-B1-1).
const DROP_ROOM: u16 = 4;
/// Owner pick: banners drop 56 DIP on the bouncy spring and lift out in 250 ms.
const DROP: f32 = -56.;
const LIFT: glass_ui::Appear = glass_ui::Appear {
    ms: 250.,
    offset: [0., -24.],
    ..glass_ui::Appear::EXIT
};
/// The live banner window's tree: the glass (key 1) in a transparent root, so the
/// glass moves on its own layer (drop in, lift out).
fn banner_window(ui: &Ui, card: &Card, hover: bool) -> Result<Node> {
    let tree = banner_tree(ui, card, hover)?;
    let h = tree.size().1;
    Ok(Node::leaf(WIDTH, h, Paint::Empty)?
        .keyed(30)
        .transparent()
        .with_children(vec![(0, 0, tree)])?)
}
/// Swap the reply's Send/Sending/Pending/Retry chip with a crossfade.
fn reply_status(
    ui: &Ui,
    host: &mut Host,
    card: &Card,
    draft: &str,
    word: &str,
    o: &Options,
) -> Result<()> {
    let m = o.motion("banner");
    host.animate_tree(reply_view(ui, card, draft, word)?, m)?;
    let label = (1usize << 54) + 15;
    if host.layer(label).is_ok() {
        host.reveal(label, false, m)?;
    }
    Ok(())
}
fn reply_tree(ui: &Ui, n: &Card, draft: &str) -> Result<Node> {
    reply_view(ui, n, draft, "Send")
}
fn reply_view(ui: &Ui, n: &Card, draft: &str, action: &str) -> Result<Node> {
    let title = text(
        ui,
        if n.title.is_empty() {
            &n.name
        } else {
            &n.title
        },
        14.,
        270,
        WHITE,
    )?
    .keyed(16);
    let context = text(ui, n.body.lines().next().unwrap_or(""), 13., 320, MUTED)?.keyed(20);
    let line = if draft.is_empty() {
        "Write a reply…".into()
    } else {
        let start = draft.char_indices().rev().nth(30).map_or(0, |v| v.0);
        format!("{}│", &draft[start..])
    };
    Ok(glass(WIDTH, 128, 1)?.with_children(vec![
        (18, 14, title),
        (18, 39, context),
        (314, 8, chip(ui, "×", 28, 11, false)?),
        (
            14,
            74,
            rect(248, 38, 0x27ffffff, 16.)?
                .keyed(18)
                .with_children(vec![(11, 9, text(ui, &line, 13., 224, MUTED)?.keyed(19))])?,
        ),
        (270, 79, chip(ui, action, 70, 15, !draft.trim().is_empty())?),
    ])?)
}
fn banner_limit() -> u32 {
    (preview::screen_height() * 100 / preview::display().percent)
        .saturating_sub(220)
        .clamp(184, 720)
}
fn origin(w: u32) -> [i32; 2] {
    let d = preview::display();
    [
        d.pixels - ((w + 16) * d.percent / 100) as i32,
        d.preview_y(38) + (44 * d.percent / 100) as i32,
    ]
}
impl<'a> Banner<'a> {
    fn new(ui: &'a Ui, card: Card, o: &Options) -> Result<Self> {
        let tree = banner_window(ui, &card, false)?;
        let mut host = ui.host(Kind::Bar, &tree, 0, false)?;
        host.exclude_capture()?;
        host.clip_root(false)?;
        host.place(origin(WIDTH), 22., DROP_ROOM)?;
        let mut input = Input::default();
        input.viewport(&host, 0, host.layer(2).is_ok().then_some((2, 10)))?;
        // Drop in from above on the bouncy spring while it fades up.
        let m = o.fresh("banner");
        host.arrive(
            1,
            [0., DROP],
            Motion {
                preset: Preset::Bouncy,
                ..m
            },
        )?;
        if !m.instant && !m.fade {
            host.transition(
                1,
                glass_ui::Appear {
                    scale: 1.,
                    ..glass_ui::Appear::ENTER
                },
                false,
                m,
            )?;
        }
        host.show_inactive()?;
        Ok(Self {
            surface: Surface {
                host,
                input,
                keys: vec![10, 11, 12, 13, 14],
            },
            card,
            until: Instant::now() + o.duration(),
            held: false,
            updates: 0,
            deferred: None,
            reply: None,
            high: None,
            retry_requested: false,
            sending: None,
        })
    }
    fn send(&mut self, button: feed::actions::Button, text: String) {
        if self.sending.is_some() {
            return;
        }
        let app = self.card.app.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = preview::wake();
        self.sending = Some((Some(Instant::now() + Duration::from_secs(10)), rx));
        std::thread::spawn(move || {
            let ok = feed::actions::invoke(&app, button, text);
            let _ = tx.send(ok);
            wake();
        });
    }
    /// Swap the banner for its reply editor at the same place: the editor (a focusable
    /// window: the banner never takes focus) scales in from 0.96 while the banner fades
    /// out over it. Returns the old banner window with the end of its fade.
    fn edit(&mut self, ui: &'a Ui, i: usize, o: &Options) -> Result<(Surface<'a>, Done)> {
        let tree = reply_tree(ui, &self.card, "")?;
        let mut host = ui.host(Kind::Popup, &tree, 0, false)?;
        host.exclude_capture()?;
        host.place(origin(WIDTH), 22., 0)?;
        let m = o.motion("banner");
        host.seed(1, 0.96, 0.)?;
        let focus = host.show_menu()?;
        host.transition(1, glass_ui::Appear::ENTER, false, m)?;
        let mut input = Input::default();
        input.separate_space();
        let mut old = std::mem::replace(
            &mut self.surface,
            Surface {
                host,
                input,
                keys: vec![11, 15],
            },
        );
        let fade = glass_ui::Appear {
            scale: 1.,
            ..glass_ui::Appear::EXIT
        };
        let done = old.host.batched(|h| h.transition(1, fade, true, m))?;
        self.reply = Some((focus, i, String::new()));
        self.held = true;
        Ok((old, done))
    }
    /// Lift and fade out; the window goes when the compositor reports the lift ended.
    /// The reply editor (a focused popup) closes at once.
    fn leave(self, o: &Options) -> Option<(Surface<'a>, Done)> {
        let m = o.motion("banner");
        if m.instant || self.reply.is_some() {
            return None;
        }
        let mut surface = self.surface;
        let done = surface
            .host
            .batched(|h| h.transition(1, LIFT, true, m))
            .ok()?;
        Some((surface, done))
    }
    fn hover(&mut self, ui: &Ui, on: bool, o: &Options) -> Result<()> {
        if self.reply.is_some() {
            return Ok(());
        }
        if self.held != on {
            self.held = on;
            if !on && let Some(latest) = self.deferred.take() {
                self.card = latest;
            }
            self.until = Instant::now() + o.duration();
            self.surface
                .host
                .animate_tree(banner_window(ui, &self.card, on)?, o.motion("banner"))?;
            let h = &self.surface.host;
            self.surface
                .input
                .viewport(h, 0, h.layer(2).is_ok().then_some((2, 10)))?;
        }
        Ok(())
    }
}
fn open(card: &Card, live: bool) {
    if live && !card.app.is_empty() {
        let (id, app) = (card.id, card.app.clone());
        std::thread::spawn(move || {
            if !desktop::game_holds_screen()
                && !feed::actions::open(id, &app)
                && !desktop::game_holds_screen()
            {
                let _ = desktop::dock::launch(&desktop::dock::Identity::App(app));
            }
        });
    }
}
fn clear_suppressed(queue: &mut VecDeque<Card>, suppressed: bool, showing: bool) {
    if suppressed || showing {
        queue.clear();
    }
}
fn protect_pending(
    o: &Options,
    center: &mut list::Center<'_>,
    queue: &mut VecDeque<Card>,
    banner: &mut Option<Banner<'_>>,
) {
    for n in center.cards.iter_mut().chain(queue.iter_mut()) {
        o.protect(n)
    }
    if let Some(b) = banner
        && o.get("notify_preview") == "never"
        && (!b.card.body.is_empty() || b.card.title != "Notification" || !b.card.buttons.is_empty())
    {
        // Redact before the next draw. A newly private alert still gets its
        // generic banner. Unrelated writes leave an existing editor alone.
        o.protect(&mut b.card);
        queue.push_front(b.card.clone());
        *banner = None;
    }
    center.dirty = true;
}
/// ShareX can draw an inactive overlay over the foreground app. Check at startup,
/// on window events and before a delayed restack. While up, bound the wait even
/// when the overlay disappears without a foreground or destroy event.
#[derive(Default)]
pub(crate) struct Capture {
    pub(crate) active: bool,
    next: Option<Instant>,
}
impl Capture {
    pub(crate) fn update(&mut self, changed: bool, detect: impl FnOnce() -> bool) {
        if changed || self.wait().is_zero() {
            self.active = detect();
            // Inactive overlays can appear and disappear without a foreground
            // event. Bound recovery in both directions, even on a quiet desktop.
            self.next = Some(
                Instant::now()
                    + if self.active {
                        Duration::from_millis(100)
                    } else {
                        Duration::from_secs(1)
                    },
            );
        }
    }
    pub(crate) fn wait(&self) -> Duration {
        self.next.map_or(Duration::ZERO, |t| {
            t.saturating_duration_since(Instant::now())
        })
    }
}
#[test]
fn capture_restores_without_a_foreground_change() {
    let mut picker = Capture::default();
    picker.update(false, || false);
    picker.update(false, || panic!("idle"));
    assert!(picker.wait() <= Duration::from_secs(1));
    picker.next = Some(Instant::now());
    picker.update(false, || true);
    assert!(picker.active && picker.wait() <= Duration::from_millis(100));
    picker.update(false, || panic!("no per-frame polling"));
    picker.next = Some(Instant::now());
    picker.update(false, || false);
    assert!(!picker.active);
    picker.update(true, || true);
    assert!(picker.active);
    picker.update(true, || false);
    assert!(!picker.active);
}

// The center owns effective Focus (including schedules and expiry). Pass
// only a known mode index to the bar, never user data or settings text.
static FOCUS_EVENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub(crate) fn take_focus_change() -> Option<&'static str> {
    let i = FOCUS_EVENT
        .swap(0, std::sync::atomic::Ordering::Relaxed)
        .checked_sub(1)?;
    Some(
        control_center::ui::FOCUS_MODES
            .get(i)
            .map_or("Focus off", |m| m.1),
    )
}
fn focus_change(last: &mut Option<usize>, mode: &str, suppressed: bool) -> Option<usize> {
    let modes = control_center::ui::FOCUS_MODES;
    let i = modes
        .iter()
        .position(|m| m.0 == mode)
        .unwrap_or(modes.len());
    let prior = last.replace(i);
    prior.filter(|&old| !suppressed && old != i).map(|_| i)
}
#[test]
fn only_new_visible_focus_changes_announce() {
    let mut last = None;
    assert_eq!(focus_change(&mut last, "", false), None);
    assert!(focus_change(&mut last, "work", false).is_some());
    assert_eq!(focus_change(&mut last, "work", false), None);
    assert!(focus_change(&mut last, "", false).is_some());
    assert_eq!(focus_change(&mut last, "gaming", true), None);
}
pub fn run(live: bool) -> Result<()> {
    let ui = Ui::new()?;
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let Some(mut watch) = preview::Watch::new()? else {
        return Ok(());
    };
    let events = WindowEvents::watch()?;
    let mut generation = events.generation();
    let mut capture = Capture::default();
    let mut fullscreen = Fullscreen::default();
    let changed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _settings = if live {
        let dirty = changed.clone();
        let wake = preview::wake();
        Options::path().parent().and_then(|dir| {
            preview::Changes::new(dir, move || {
                dirty.store(true, std::sync::atomic::Ordering::Release);
                wake();
            })
            .ok()
        })
    } else {
        None
    };
    let mut recheck = Instant::now();
    let mut o = Options::load(live);
    let mut prior_focus = None;
    let mut epoch = glass_ui::preferences_epoch();
    let mut tint = glass_sys::tint::generation();
    let mut tone = if live {
        current_finish(&o)
    } else {
        (0xcccccc, 0xcccccc)
    };
    configure(&o, tone);
    let source = feed::Source::start(!live, preview::wake());
    let mut banner: Option<Banner<'_>> = None;
    // The last banner while it lifts out; the next one waits for it.
    let mut fading: Option<(Surface<'_>, Done)> = None;
    let mut queue: VecDeque<Card> = VecDeque::new();
    // Keep only IDs so a privacy-redacted incoming call remains exempt on
    // later frames, even though its displayed text no longer identifies it.
    let mut calls = HashSet::new();
    let mut center = list::Center::default();
    let mut initial = true;
    let mut current_day = feed::today();
    let mut minute = feed::now() / (60 * feed::SECOND);
    let mut cue = cue::Cue::default();
    let mut board = widgets::Board::new(live, &o)?;
    let mut gallery: Option<gallery::Gallery<'_>> = None;
    let agenda_rx = live.then(|| glass_sys::agenda::start(preview::wake()));
    let mut agenda = cue::Agenda::default();
    if !live {
        agenda.update(cue::sample(feed::now()));
    }
    // In the shell the real bar opens these (clock, hot corner, desktop menu); no preview strip.
    let shell = preview::in_shell();
    let center_key = if shell {
        preview::listen("center")?
    } else {
        None
    };
    let widgets_key = if shell {
        preview::listen("widgets")?
    } else {
        None
    };
    // The island's timer ran out (V1 Countdown.Done): a banner, held while a game or a shared
    // screen hides banners, then shown (V1 waited for the game to end too).
    let timer_key = if shell {
        preview::listen("timer-done")?
    } else {
        None
    };
    let mut timer_due = false;
    let away_wake = std::sync::Arc::new(preview::wake());
    // When a press outside closed the Notification Center: the clock's toggle for that same
    // press (it comes on the button's release) must not open it again.
    let mut away_at: Option<Instant> = None;
    while !watch.stopped() {
        let nc = (center.surface.as_ref())
            .filter(|_| center.showing && live)
            .map(|s| s.host.hwnd().0 as isize);
        let w = away_wake.clone();
        glass_sys::click_away::watch(nc, move || w());
        let mut hosts = Vec::new();
        if let Some(b) = &mut banner {
            hosts.push(b.surface.parts());
        }
        let nc_index = hosts.len();
        if center.showing
            && let Some(s) = &mut center.surface
        {
            hosts.push(s.parts())
        }
        let cue_index = hosts.len();
        if let Some(c) = &mut cue.surface {
            hosts.push(c.parts())
        }
        let gallery_index = hosts.len();
        if let Some(g) = &mut gallery {
            hosts.push(g.s.parts());
        }
        let board_index = hosts.len();
        hosts.extend(board.parts());
        let mut event = Input::pump(&mut hosts)?;
        drop(hosts);
        let current = events.generation();
        let windows_changed = current != generation;
        capture.update(
            windows_changed || board.restack_due() || board.visibility_due(),
            desktop::capture_overlay,
        );
        // Mouse capture delivers a burst of moves. Do not poll the entire desktop,
        // rebuild the agenda or wait on unrelated surfaces for each move.
        if let Some((i, ev @ Event::Drag(..))) = event
            && !capture.active
            && !windows_changed
            && i >= board_index
            && i < board_index + board.hosts.len()
        {
            board.event(i - board_index, ev, &agenda);
            board.drag_preview(&ui);
            continue;
        }
        watch.changed();
        if windows_changed {
            generation = current;
            board.restack_soon();
        }
        let mut repaint = false;
        // The Glass slider moved (the CC's drag wakes this loop with WM_NULL).
        if tint != glass_sys::tint::generation() {
            tint = glass_sys::tint::generation();
            repaint = true;
        }
        if live && epoch != glass_ui::preferences_epoch() {
            epoch = glass_ui::preferences_epoch();
            let next = current_finish(&o);
            repaint |= next != tone;
            tone = next;
        }
        if live
            && (changed.swap(false, std::sync::atomic::Ordering::AcqRel)
                || Instant::now() >= recheck)
        {
            recheck = Instant::now() + Duration::from_secs(60);
            o.refocus();
            let style = o.widget_style();
            if o.reload(Options::path()) {
                center.dirty = true;
                repaint |= style != o.widget_style();
                board.data.player.reload(&o, false);
                protect_pending(&o, &mut center, &mut queue, &mut banner);
            }
            let next = current_finish(&o);
            repaint |= tone != next;
            tone = next;
        }
        if repaint {
            configure(&o, tone);
            board.dirty = true;
            center.dirty = true;
            cue.invalidate();
            if let Some(b) = &mut banner {
                let n = if let Some((_, _, draft)) = &b.reply {
                    reply_view(
                        &ui,
                        &b.card,
                        draft,
                        if b.sending.is_some() {
                            "Sending"
                        } else {
                            "Send"
                        },
                    )?
                } else {
                    banner_window(&ui, &b.card, b.held)?
                };
                b.surface.host.set_tree(n)?;
            }
        }
        // A failed window query (e.g. the front window closing) holds banners this pass instead of ending the loop.
        let blocked = fullscreen.active(&o.games).unwrap_or(true);
        if blocked || capture.active {
            center.hide();
            center.surface = None;
            cue = cue::Cue::default();
            event = None;
        }
        let at = feed::now();
        if let Some(rx) = &agenda_rx
            && let Ok(items) = rx.try_recv()
        {
            agenda.update(items);
            board.reload(&mut agenda);
        }
        let prior = (live
            && matches!(
                event,
                Some((
                    _,
                    Event::Release(_) | Event::Context(_) | Event::Activate(_)
                ))
            ))
        .then(|| board.saved.clone());
        if let Some((i, ev)) = event
            && i >= board_index
        {
            board.event(i - board_index, ev, &agenda);
            event = None;
        }
        board.apply(&mut agenda);
        let hidden = blocked || capture.active || feed::sharing();
        if let Some(g) = &mut gallery {
            let e = if matches!(event,Some((i,_)) if i==gallery_index) {
                event.take().map(|v| v.1)
            } else {
                None
            };
            if hidden || !g.update(&ui, &mut board, &agenda, &o, e)? {
                gallery = None;
                board.edit = false;
                board.dirty = true;
            }
        }
        if prior.is_some_and(|v| v != board.saved) {
            Options::save("desktop_layout", &widgets::encode(&board.saved));
        }
        // A press anywhere outside it (an app, the desktop, the bar's empty gaps) closes it.
        if glass_sys::click_away::pressed() && center.showing {
            center.hide();
            away_at = Some(Instant::now());
        }
        // (usize::MAX: a press from another shell part, handled as the strip's own.)
        if center_key.as_ref().is_some_and(|k| k.requested()) {
            if away_at.is_none_or(|t| t.elapsed() > Duration::from_millis(700)) {
                event = Some((usize::MAX, Event::Activate(0)));
            }
        } else if std::mem::take(&mut board.open_gallery)
            || widgets_key.as_ref().is_some_and(|k| k.requested())
        {
            event = Some((usize::MAX, Event::Activate(16)));
        }
        if let Some((i, ev)) = event
            && (i == cue_index || i == usize::MAX)
        {
            if let Event::Activate(key) = ev {
                if blocked || capture.active || (key == 16 && hidden) {
                    board.tick(&ui, &o, &agenda, true)?;
                    continue;
                }
                if key != 16 && gallery.take().is_some() {
                    board.edit = false;
                    board.dirty = true;
                }
                if key == 16 && !hidden {
                    center.hide();
                    if gallery.is_none() {
                        gallery = Some(gallery::Gallery::open(&ui, &board, &agenda, &o)?);
                    } else {
                        gallery = None;
                        board.edit = false;
                        board.dirty = true;
                    }
                } else if key == 82
                    && live
                    && let Some(item) = agenda.upcoming(at)
                    && item.join.is_some()
                {
                    glass_sys::agenda::join(item);
                } else if center.showing {
                    center.hide()
                } else {
                    center.show(&ui, &o)?;
                }
            }
            event = None;
        }
        if let Some((index, ev)) = event
            && index == nc_index
            && center.showing
        {
            let was = o.dnd;
            center.event(ev, &source, &mut o, live)?;
            if live && was != o.dnd {
                if o.dnd {
                    o.focus_mode.clear();
                }
                save_focus(if o.dnd { "dnd" } else { &o.focus_mode });
                o.own_at = Some(std::time::SystemTime::now());
            }
            event = None;
        }
        board.gallery(gallery.is_some());
        board.tick(&ui, &o, &agenda, hidden)?;
        let today = feed::today();
        let now_minute = at / (60 * feed::SECOND);
        if current_day != today || minute != now_minute {
            minute = now_minute;
            current_day = today;
            center.dirty = true;
        }
        if o.dnd && o.chosen(blocked).is_empty() {
            o.dnd = false;
            center.dirty = true;
        }
        let mode = o.active_mode(blocked);
        if live
            && preview::in_shell()
            && let Some(i) = focus_change(&mut prior_focus, mode, hidden)
        {
            FOCUS_EVENT.store(i + 1, std::sync::atomic::Ordering::Relaxed);
            let _ = preview::ask("focus-change");
        }
        let suppressed = hidden || live && !feed::available();
        if !mode.is_empty() {
            queue.retain(|c| calls.contains(&c.id) || o.allowed(mode, c));
            if banner
                .as_ref()
                .is_some_and(|b| !calls.contains(&b.card.id) && !o.allowed(mode, &b.card))
            {
                banner = None;
            }
        }
        let mut ring = false;
        timer_due |= timer_key.as_ref().is_some_and(|k| k.requested());
        for mut batch in source.rx.try_iter() {
            calls.clear();
            for n in &mut batch.cards {
                if incoming(n) {
                    calls.insert(n.id);
                }
                o.protect(n)
            }
            let mut fresh = batch.fresh;
            if !live && initial {
                initial = false;
                fresh.extend(batch.cards.first().cloned())
            }
            for mut card in fresh {
                if !o.allowed(mode, &card) {
                    center.held.insert(card.id);
                    continue;
                }
                o.protect(&mut card);
                // Pause delivery only. The original batch still reaches the inbox.
                if suppressed || o.paused(&card.app, at).is_some() {
                    continue;
                }
                // Only coalesce the exact Windows identity, never two
                // messages just because they have the same sender or text.
                if let Some(current) = banner
                    .as_mut()
                    .filter(|b| b.card.id == card.id && b.card.app == card.app)
                {
                    if current.reply.is_none() && current.sending.is_none() {
                        current.updates = current.updates.saturating_add(1);
                        let mut card = card;
                        let note = std::sync::Arc::make_mut(&mut card);
                        note.name = format!(
                            "{} · {} updates",
                            note.name,
                            current.updates.saturating_add(1)
                        );
                        if current.held {
                            current.deferred = Some(card);
                            continue;
                        }
                        let surface = &mut current.surface;
                        surface
                            .host
                            .animate_tree(banner_window(&ui, &card, false)?, o.motion("banner"))?;
                        surface.input.viewport(
                            &surface.host,
                            0,
                            surface.host.layer(2).is_ok().then_some((2, 10)),
                        )?;
                        current.card = card;
                    }
                } else if let Some(slot) = queue
                    .iter_mut()
                    .find(|n| n.id == card.id && n.app == card.app)
                {
                    *slot = card;
                } else if queue.len() < 32 {
                    queue.push_back(card);
                    ring = true;
                }
            }
            // A toast Windows took back (a call that ended) takes its banner along (V1 L115).
            if banner
                .as_ref()
                .is_some_and(|b| withdrawn(&b.card, &batch.cards))
            {
                fading = banner.take().and_then(|b| b.leave(&o));
            }
            center.sync(batch.cards, batch.denied);
            if initial && !hidden && batch.denied {
                center.show(&ui, &o)?;
                initial = false
            }
        }
        clear_suppressed(&mut queue, suppressed, center.showing);
        if suppressed || center.showing || gallery.is_some() {
            banner = None;
            fading = None;
        }
        if let Some(b) = &mut banner
            && let Some((deadline, rx)) = b.sending.as_mut()
        {
            match rx.try_recv() {
                Ok(true) => fading = banner.take().and_then(|b| b.leave(&o)),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if deadline.is_some_and(|t| Instant::now() >= t) {
                        *deadline = None;
                        if let Some((_, _, text)) = &b.reply {
                            reply_status(&ui, &mut b.surface.host, &b.card, text, "Retry", &o)?;
                        }
                    }
                }
                _ => {
                    b.sending = None;
                    if b.retry_requested
                        && let Some((_, i, text)) = &b.reply
                    {
                        b.retry_requested = false;
                        b.send(b.card.buttons[*i].clone(), text.clone());
                    } else if let Some((_, _, text)) = &b.reply {
                        reply_status(&ui, &mut b.surface.host, &b.card, text, "Retry", &o)?;
                    }
                }
            }
        }
        if matches!(event, Some((0, Event::Character(13))))
            && banner.as_ref().is_some_and(|b| b.reply.is_some())
        {
            event = Some((0, Event::Activate(15)));
        }

        if let Some(b) = &mut banner {
            match event {
                _ if b.reply.as_ref().is_some_and(|(f, _, _)| f.lost()) => banner = None,
                Some((0, Event::Character(c))) => {
                    if b.sending.is_none()
                        && let Some((_, _, s)) = &mut b.reply
                    {
                        type_unit(s, &mut b.high, c);
                        b.surface.host.set_tree(reply_tree(&ui, &b.card, s)?)?;
                    }
                }
                Some((0, Event::Hover(id))) => b.hover(&ui, id.is_some(), &o)?,
                Some((0, Event::Wheel(_, delta))) => {
                    if let Some(scroll) = b.surface.input.scroller() {
                        scroll.wheel(
                            delta as i32,
                            delta % 120 != 0,
                            b.surface.host.scale(),
                            o.motion("scroll"),
                        )?;
                    }
                }
                Some((0, Event::Activate(id))) => {
                    if id == 10 {
                        if b.card.app.is_empty()
                            && live
                            && let Some(item) = agenda
                                .items
                                .iter()
                                .find(|e| Id(e.id as u32, e.start) == b.card.id)
                        {
                            glass_sys::agenda::join(item);
                        } else {
                            open(&b.card, live)
                        }
                    }
                    if (12..=14).contains(&id)
                        && (!b.held || b.reply.is_some() || b.sending.is_some())
                    {
                        continue;
                    }
                    if id == 14 {
                        if advance_actions(&mut b.card) {
                            b.surface.host.animate_tree(
                                banner_window(&ui, &b.card, true)?,
                                o.motion("banner"),
                            )?;
                        }
                        continue;
                    }
                    if (12..=13).contains(&id)
                        && let Some(action) = b.card.buttons.get(id - 12).cloned()
                    {
                        if action.opens_chat() {
                            open(&b.card, live);
                            fading = banner.take().and_then(|b| b.leave(&o));
                            continue;
                        }
                        if action.input.is_some() {
                            match b.edit(&ui, id - 12, &o) {
                                Ok(old) => fading = Some(old),
                                Err(_) => banner = None,
                            }
                            continue;
                        }
                        if live {
                            b.send(action, String::new());
                            continue;
                        }
                    }
                    if id == 15
                        && let Some((_, i, text)) = &b.reply
                    {
                        // A timeout doesn't imply rejection. Queue a single retry
                        // only if the original invocation eventually fails.
                        if matches!(b.sending, Some((None, _))) && !b.retry_requested {
                            b.retry_requested = true;
                            reply_status(&ui, &mut b.surface.host, &b.card, text, "Pending", &o)?;
                        }
                        if text.trim().is_empty() || b.sending.is_some() {
                            continue;
                        }
                        if live && b.sending.is_none() {
                            reply_status(&ui, &mut b.surface.host, &b.card, text, "Sending", &o)?;
                            b.send(b.card.buttons[*i].clone(), text.clone());
                            continue;
                        }
                    }
                    fading = banner.take().and_then(|b| b.leave(&o));
                }
                Some((0, Event::Close)) => fading = banner.take().and_then(|b| b.leave(&o)),
                _ if !b.held && Instant::now() >= b.until => {
                    fading = banner.take().and_then(|b| b.leave(&o))
                }
                _ => {}
            }
        }
        if fading.as_ref().is_some_and(|(_, done)| done.finished()) {
            fading = None
        }
        // Local clocks do not depend on the Windows notification listener.
        // Leave them pending until the desktop can actually present a card.
        if banner.is_none()
            && fading.is_none()
            && !center.showing
            && gallery.is_none()
            && !suppressed
        {
            let mut pending = if timer_due || mode == "dnd" {
                Vec::new()
            } else {
                agenda.pending(at)
            };
            if timer_due {
                banner = Some(Banner::new(&ui, timer_card(at), &o)?);
                timer_due = false;
                ring = true;
            } else if !pending.is_empty() {
                let mut card = pending[0].2.clone();
                if pending[0].1 {
                    pending.retain(|item| item.1);
                    if pending.len() > 1 {
                        let n = std::sync::Arc::make_mut(&mut card);
                        n.title = format!("{} reminders due", pending.len());
                        n.body = "Open Reminders to review".into();
                    }
                } else {
                    pending.truncate(1);
                }
                o.protect(&mut card);
                banner = Some(Banner::new(&ui, card, &o)?);
                ring = true;
                let ids: Vec<_> = pending.iter().map(|item| item.0).collect();
                agenda.acknowledge(ids.iter().copied());
                if live
                    && pending[0].1
                    && let Some(dir) = board.store.clone()
                {
                    let _ = std::thread::Builder::new()
                        .name("reminder-told".into())
                        .spawn(move || {
                            for _ in 0..3 {
                                if reminders::acknowledge(&dir, &ids).is_ok() {
                                    break;
                                }
                                std::thread::sleep(Duration::from_millis(120));
                            }
                        });
                }
            } else {
                while let Some(card) = queue.pop_front() {
                    if o.paused(&card.app, at).is_none() {
                        banner = Some(Banner::new(&ui, card, &o)?);
                        break;
                    }
                }
            }
        }
        if !hidden && !shell {
            cue.update(&ui, &o, center.cards.len(), agenda.next(at), ring)?;
        }
        let wait = banner
            .as_ref()
            .filter(|b| !b.held)
            .map_or(Duration::from_secs(60), |b| {
                b.until.saturating_duration_since(Instant::now())
            });
        let wait = wait
            .min(banner.as_ref().and_then(|b| b.sending.as_ref()).map_or(
                Duration::from_secs(60),
                |(end, _)| {
                    end.map_or(Duration::from_secs(60), |t| {
                        t.saturating_duration_since(Instant::now())
                    })
                },
            ))
            .min(
                gallery
                    .as_ref()
                    .map_or(Duration::from_secs(60), |g| g.wait()),
            )
            .min(
                fading
                    .as_ref()
                    .map_or(Duration::from_secs(60), |(_, done)| done.left()),
            )
            .min(center.tick(&ui, &o)?)
            .min(capture.wait())
            .min(board.wait())
            .min(agenda.wait(at))
            .min(crate::live::clock(false).1);
        if event.is_none() {
            let mut handles = vec![watch.handle()];
            handles.extend(
                [&center_key, &widgets_key, &timer_key]
                    .into_iter()
                    .flatten()
                    .map(|k| k.signals()[0]),
            );
            Input::wait_events(banner.as_ref().map(|b| &b.surface.host), &handles, wait)?;
        }
    }
    Ok(())
}
fn picture(ui: &Ui, name: &str, tree: &Node) -> Result<()> {
    let (w, h) = tree.size();
    glass_ui::diagnostics::png(
        Path::new(&format!("nc-{name}.png")),
        w * 2,
        h * 2,
        ui.offscreen(tree, 200)?,
    )?;
    Ok(())
}
/// Only self-contained synthetic scenes in this process are eligible for capture.
pub fn comparison(ui: &Ui, bg: u32, m: Material) -> Result<Vec<(&'static str, Node)>> {
    FINISH.set((m.wash, m.frosted, bg));
    let mut c = list::Center::default();
    c.sync(feed::fixtures(36, feed::now()), false);
    let o = Options::default();
    let a = cue::Agenda::default();
    let d = widgets::Data::fixture();
    Ok(vec![
        ("center", c.frame_for_proof(ui, &o)?),
        ("banner", banner_tree(ui, &c.cards[0], true)?),
        (
            "widget",
            widgets::tile(
                ui,
                grid::Tile {
                    kind: 3,
                    size: 1,
                    x: 0,
                    y: 0,
                },
                &d,
                &a,
                false,
                false,
            )?,
        ),
        ("gallery", gallery::preview(ui, &d, &a)?),
    ])
}
pub fn materials() -> Result<()> {
    use glass_ui::diagnostics::{Observer, last_input};
    let tick = last_input()?;
    let ui = Ui::new_proof()?;
    let mut full = Fullscreen::default();
    let mut a = cue::Agenda::default();
    a.update(cue::sample(feed::now()));
    let d = widgets::Data::fixture();
    let mut c = list::Center::default();
    c.sync(feed::fixtures(65, feed::now()), false);
    let mut o = Options::default();
    for (name, base, tint, style) in [
        ("bright", 0xfff7eacc, "clear", "clear"),
        ("dark", 0xff182233, "clear", "clear"),
        ("striped", 0xffc6abff, "rose", "frosted"),
    ] {
        o.values.insert("glass_colour".into(), tint.into());
        o.values.insert("glass_material".into(), style.into());
        configure(&o, (base, base));
        for (label, surface) in [
            ("center", c.frame_for_proof(&ui, &o)?),
            ("banner", banner_tree(&ui, &c.cards[0], true)?),
            ("gallery", gallery::preview(&ui, &d, &a)?),
            (
                "widget",
                widgets::tile(
                    &ui,
                    grid::Tile {
                        kind: 3,
                        size: 1,
                        x: 0,
                        y: 0,
                    },
                    &d,
                    &a,
                    false,
                    false,
                )?,
            ),
        ] {
            if last_input()? != tick || full.active(&[])? {
                return Err("interrupted".into());
            }
            let (w, h) = surface.size();
            let (w, h) = (w + 48, h + 48);
            let mut children = vec![];
            for x in (0..w).step_by(42) {
                let color = if name == "striped" {
                    [base, 0xff39619b, 0xfffcb6a0, 0xff7bc5d1][x as usize / 42 % 4]
                } else {
                    base
                };
                children.push((x, 0, rect((w - x).min(42), h, color, 0.)?));
            }
            children.push((24, 24, surface));
            let tree = Node::leaf(w, h, Paint::Empty)?
                .transparent()
                .with_children(children)?;
            let mut host = ui.host(Kind::Bar, &tree, 0, false)?;
            host.place(origin(w), 0., 0)?;
            host.show_inactive()?;
            let settle = Instant::now();
            while settle.elapsed() < Duration::from_millis(250) {
                Input::pump(&mut [])?;
                Input::wait(&host, Duration::from_millis(12))?;
            }
            let mut observer = Observer::new(&host)?;
            let path = format!("nc-{name}-{label}.png");
            let mut saved = false;
            for i in 0..80 {
                Input::pump(&mut [])?;
                Input::wait(&host, Duration::from_millis(14))?;
                if last_input()? != tick || full.active(&[])? {
                    return Err("interrupted".into());
                }
                if i >= 16 && observer.save_fixture(Path::new(&path))? {
                    saved = true;
                    break;
                }
            }
            if !saved {
                return Err("capture stalled".into());
            }
        }
    }
    Ok(())
}
pub fn proof() -> Result<()> {
    let ui = Ui::new_proof()?;
    let o = Options::default();
    let card = &feed::fixtures(1, feed::now())[0];
    picture(
        &ui,
        "reply",
        &reply_tree(&ui, card, "The lake photo looks good.")?,
    )?;
    picture(&ui, "banner", &banner_tree(&ui, card, true)?)?;
    list::pictures(&ui, &o)?;
    cue::picture_test(&ui, &o)?;
    widgets::pictures(&ui)?;
    gallery::pictures(&ui)?;
    Ok(())
}
#[test]
fn reload_holds_banner() -> Result<()> {
    let path = std::env::temp_dir().join(format!("glass-r16-{}.txt", std::process::id()));
    std::fs::write(&path, "dnd=0")?;
    let mut o = Options::default();
    assert!(o.reload(&path) && !o.focus(false));
    assert!(!o.reload(&path));
    let mut center = list::Center::default();
    center.showing = true;
    let mut queue: VecDeque<_> = feed::fixtures(2, feed::now()).into();
    let style = o.widget_style();
    std::fs::write(&path, "dnd=0\ncc_layout=sample")?;
    assert!(o.reload(&path));
    protect_pending(&o, &mut center, &mut queue, &mut None);
    assert!(center.showing && queue.len() == 2 && !queue[0].body.is_empty());
    clear_suppressed(&mut queue, false, center.showing);
    assert!(queue.is_empty());
    assert_eq!(style, o.widget_style());
    o.values.insert("glass_colour".into(), "rose".into());
    assert_ne!(style, o.widget_style());
    std::fs::write(&path, "dnd=1\nnotify_preview=never")?;
    assert!(o.reload(&path) && o.focus(false) && !o.dnd);
    // Control Center's Focus (its own file, newer) wins over the shared file, and survives a reload.
    let later = |o: &Options| o.modified.map(|m| m.0 + Duration::from_secs(1));
    o.dnd = true;
    std::fs::write(&path, "dnd=0")?;
    assert!(o.reload(&path));
    o.own_at = later(&o);
    assert!(o.focus(false));
    o.dnd = false;
    o.focus_mode = "work".into();
    std::fs::write(&path, "dnd=0\nbanner_secs=4")?;
    assert!(o.reload(&path) && o.focus(false));
    o.focus_mode.clear();
    assert!(!o.focus(false));
    // Settings turned Focus on later (shared file newer): that wins, so CC and Settings agree.
    o.focus_mode = "work".into();
    std::fs::write(&path, "dnd=0\nfocus=sleep")?;
    assert!(o.reload(&path));
    o.own_at = o.modified.map(|m| m.0 - Duration::from_secs(1));
    assert_eq!(o.chosen(false), "sleep");
    // V1's imported state (Gaming that a game turned on) holds banners only while a game runs.
    std::fs::write(
        &path,
        "dnd=0\nfocus=gaming\nfocus_auto=game\nfocus_sched_gaming=0",
    )?;
    assert!(o.reload(&path));
    o.own_at = None;
    assert!(!o.focus(false) && o.focus(true));
    assert_eq!(o.chosen(false), "");
    // Picked by hand (no auto source) it stays on.
    std::fs::write(
        &path,
        "dnd=0\nfocus=gaming\nfocus_auto=\nfocus_sched_gaming=0",
    )?;
    assert!(o.reload(&path) && o.focus(false));
    std::fs::remove_file(path)?;
    Ok(())
}
#[test]
fn private_preview_hides_title_and_body() {
    let mut n = feed::fixtures(1, feed::now()).remove(0);
    let mut o = Options::default();
    o.values.insert("notify_preview".into(), "never".into());
    o.protect(&mut n);
    assert!(n.title == "Notification" && n.body.is_empty() && !n.app.is_empty());
}
#[test]
fn overnight_and_wrap() -> Result<()> {
    assert!(schedule("1|1000000|1380|360", 1, 50));
    assert!(!schedule("1|1000000|1380|360", 1, 360));
    let ui = Ui::new_proof()?;
    let n = &feed::fixtures(1, feed::now())[0];
    let a = banner_tree(&ui, n, false)?;
    let b = banner_tree(&ui, n, true)?;
    assert_eq!(b.size().1 - a.size().1, 34);
    let mut long = n.clone();
    std::sync::Arc::make_mut(&mut long).body = "Long message\n".repeat(60);
    assert_eq!(banner_tree(&ui, &long, true)?.size().1, banner_limit());
    assert_eq!(lines(&ui, "First\nSecond", 13., 280, WHITE)?.len(), 2);
    assert!(lines(&ui, &"W".repeat(100), 13., 280, WHITE)?.len() > 2);
    Ok(())
}
#[test]
fn banner_drops_with_room_and_lifts_out_in_250_ms() -> Result<()> {
    let ui = Ui::new_proof()?;
    let n = &feed::fixtures(1, feed::now())[0];
    let w = banner_window(&ui, n, false)?;
    // No clear strip: the overshoot room is the unclipped window margin.
    assert_eq!(w.size().1, banner_tree(&ui, n, false)?.size().1);
    assert_eq!((DROP, DROP_ROOM), (-56., 4));
    assert_eq!((LIFT.ms, LIFT.offset), (250., [0., -24.]));
    // The lift's end comes from the compositor, not a timer.
    let mut host = ui.host(Kind::Bar, &w, 100, false)?;
    let m = Motion {
        preset: Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let done = host.batched(|h| h.transition(1, LIFT, true, m))?;
    let start = Instant::now();
    while !done.finished() && start.elapsed() < Duration::from_secs(3) {
        Input::pump(&mut [])?;
        Input::wait(&host, done.left().min(Duration::from_millis(20)))?;
    }
    assert!(done.finished() && start.elapsed() < Duration::from_millis(1900));
    Ok(())
}
/// PNGs of the banner mid-drop and the Notification Center rows for the owner (hidden).
#[test]
#[ignore = "writes pictures to the C2_SHOTS folder"]
fn c2_shots() -> Result<()> {
    let Ok(dir) = std::env::var("C2_SHOTS") else {
        return Ok(());
    };
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir)?;
    let ui = Ui::new_proof()?;
    let o = Options::default();
    let n = &feed::fixtures(1, feed::now())[0];
    for (name, at) in [("banner-drop-mid", 60), ("banner-settled", 700)] {
        let mut host = ui.host(Kind::Bar, &banner_window(&ui, n, false)?, 200, false)?;
        host.clip_root(false)?;
        host.place([0, 0], 22., DROP_ROOM)?;
        let m = o.motion("banner");
        host.arrive(
            1,
            [0., DROP],
            Motion {
                preset: Preset::Bouncy,
                ..m
            },
        )?;
        host.transition(
            1,
            glass_ui::Appear {
                scale: 1.,
                ..glass_ui::Appear::ENTER
            },
            false,
            m,
        )?;
        crate::preview::proof_shot(&host, &dir.join(format!("{name}.png")), at)?;
    }
    for (name, at) in [("nc-rows-rising", 150), ("nc-rows", 900)] {
        let mut c = list::Center::timing_fixture(200);
        c.show(&ui, &o)?;
        let s = c.surface.as_ref().ok_or("surface")?;
        crate::preview::proof_shot(&s.host, &dir.join(format!("{name}.png")), at)?;
    }
    Ok(())
}
#[test]
fn game_keeps_banners_in_the_list() {
    let o = Options::default();
    // A game holds the screen: gaming Focus holds new cards (listed, not shown).
    assert!(o.focus(true) && !o.focus(false));
    // Banners due during the game are dropped, so none burst out after it.
    let mut queue: VecDeque<_> = feed::fixtures(3, feed::now()).into();
    clear_suppressed(&mut queue, true, false);
    assert!(queue.is_empty());
}

#[test]
fn focus_exceptions_and_expiry() {
    let mut o = Options::default();
    let mut card = feed::fixtures(1, feed::now()).remove(0);
    std::sync::Arc::make_mut(&mut card).name = "SLACK".into();
    assert!(o.allowed("work", &card));
    assert!(!o.allowed("sleep", &card));
    o.values.insert("focus_work".into(), String::new());
    assert!(!o.allowed("work", &card));
    std::sync::Arc::make_mut(&mut card).title = "Incoming voice call".into();
    assert!(o.allowed("dnd", &card));
    std::sync::Arc::make_mut(&mut card).title = "Missed call".into();
    assert!(!o.allowed("dnd", &card));
    assert!(o.allowed("dnd", &timer_card(1)));
    o.values.insert("dnd".into(), "1".into());
    o.values.insert(
        "focus_until".into(),
        (control_center::focus::now_ticks() - 1).to_string(),
    );
    assert!(o.chosen(false).is_empty());
}
