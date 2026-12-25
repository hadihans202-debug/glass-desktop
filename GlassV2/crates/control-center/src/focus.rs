//! V1 Focus values use UTC .NET ticks, and app display names separated by pipes.
use crate::ui::FOCUS_MODES;
use glass_sys::{
    notifications::{SECOND, now},
    widget_data::local_time,
};
use std::sync::{Arc, Mutex};
pub const EPOCH: i64 = 504911232000000000;
pub const PAGE: usize = 8;
pub fn defaults(mode: &str) -> &'static str {
    match mode {
        "work" => "Slack|WhatsApp|Google Chrome",
        "gaming" => "Discord|WhatsApp",
        _ => "",
    }
}
pub fn listed(list: &str, name: &str) -> bool {
    !name.is_empty() && list.split('|').any(|item| item.eq_ignore_ascii_case(name))
}
pub fn now_ticks() -> i64 {
    now() + EPOCH
}
pub fn clock(ticks: i64) -> String {
    local_time(ticks - EPOCH)
}
fn minute(ticks: i64) -> i64 {
    let text = clock(ticks);
    text.split_once(':').map_or(0, |(h, m)| {
        h.parse::<i64>().unwrap_or(0) * 60 + m.parse::<i64>().unwrap_or(0)
    })
}
fn target(min: i64, evening: bool) -> i64 {
    if evening && min < 18 * 60 {
        18 * 60
    } else if evening && min < 21 * 60 {
        21 * 60
    } else {
        8 * 60
    }
}
pub fn until(ticks: i64, choice: usize, current: i64) -> i64 {
    match choice {
        0 if current > ticks => current.saturating_add(1800 * SECOND),
        0 => ticks + 3600 * SECOND,
        1 | 2 => {
            let min = minute(ticks);
            let end = target(min, choice == 1);
            let delta = (end - min - 1).rem_euclid(1440) + 1;
            let estimate = (ticks / (60 * SECOND) + delta) * (60 * SECOND);
            // The next 08:00 can be 23 or 25 hours away across a DST change.
            estimate + (end - minute(estimate)) * 60 * SECOND
        }
        _ => 0,
    }
}

/// The Focus used last, for the tile's icon after a restart.
const LAST: &str = "focus_last";
/// The saved one; Do Not Disturb when none is.
pub fn last(settings: &str) -> &'static str {
    let saved = glass_sys::quick::value(settings, LAST).unwrap_or_default();
    (FOCUS_MODES.iter().find(|m| m.0 == saved)).map_or("dnd", |m| m.0)
}
/// A Focus was used: kept in the shared settings. Off and unknown names are not kept.
pub fn used(mode: &str) {
    if let Err(e) = glass_core::shared().and_then(|mut s| keep(&mut s, mode)) {
        eprintln!("last focus: {e}");
    }
}
fn keep(settings: &mut glass_core::Settings, mode: &str) -> std::io::Result<()> {
    if FOCUS_MODES.iter().any(|m| m.0 == mode) && settings.get(LAST) != Some(mode) {
        settings.set(LAST, mode)?;
    }
    Ok(())
}
#[test]
fn the_last_focus_survives_a_restart() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-focus-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    for mode in ["gaming", "", "junk", "work"] {
        keep(&mut glass_core::Settings::open(&dir, None)?, mode)?;
        let text = std::fs::read_to_string(dir.join("glass-v2-settings.txt"))?;
        assert_eq!(last(&text), if mode == "work" { mode } else { "gaming" });
    }
    assert_eq!((last(""), last("focus_last=junk")), ("dnd", "dnd"));
    std::fs::remove_dir_all(&dir)
}

pub struct Apps {
    pub lists: [String; 4],
    pub editing: Option<usize>,
    pub offset: usize,
    pub names: Vec<String>,
    pending: Option<Arc<Mutex<Option<Vec<String>>>>>,
}
impl Default for Apps {
    fn default() -> Self {
        let mut apps = Self {
            lists: FOCUS_MODES.map(|(mode, _)| defaults(mode).to_owned()),
            editing: None,
            offset: 0,
            names: vec![],
            pending: None,
        };
        apps.include_saved();
        apps
    }
}
impl Apps {
    pub fn include_saved(&mut self) {
        for list in &self.lists {
            for name in list.split('|').filter(|s| !s.is_empty()) {
                if !self.names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                    self.names.push(name.to_owned());
                }
            }
        }
    }
    pub fn open(&mut self, index: usize, live: bool) {
        self.editing = (index < 4).then_some(index);
        self.offset = 0;
        if !live || cfg!(test) || self.editing.is_none() || self.pending.is_some() {
            return;
        }
        let result = Arc::new(Mutex::new(None));
        self.pending = Some(result.clone());
        let wake = glass_sys::preview::wake();
        std::thread::spawn(move || {
            let mut names = vec![];
            // Match V1's notification senders. Read app display names only,
            // never requesting permission or opening notification contents.
            if let Ok(_com) = glass_sys::status::Worker::new() {
                let raw = glass_sys::settings_text();
                names.extend(
                    glass_sys::quick::value(&raw, "banners_off")
                        .unwrap_or_default()
                        .split('|')
                        .filter(|id| !id.is_empty())
                        .filter_map(glass_sys::app_names::of_app),
                );
                if let Ok(Some(listener)) = glass_sys::status::listener()
                    && let Ok(ids) = glass_sys::status::toast_ids(&listener)
                {
                    for id in ids {
                        if let Ok(label) = listener
                            .GetNotification(id)
                            .and_then(|item| item.AppInfo())
                            .and_then(|app| app.DisplayInfo())
                            .and_then(|info| info.DisplayName())
                        {
                            names.push(label.to_string_lossy());
                        }
                    }
                }
            }
            names.retain(|n| !n.trim().is_empty() && !n.contains(['|', '\n', '\r']));
            if let Ok(mut slot) = result.lock() {
                *slot = Some(names);
            }
            wake();
        });
    }
    pub fn poll(&mut self) -> bool {
        let Some(mut names) = self.pending.as_ref().and_then(|p| p.lock().ok()?.take()) else {
            return false;
        };
        self.pending = None;
        names.sort_by_cached_key(|n| n.to_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        names.retain(|n| !self.names.iter().any(|x| x.eq_ignore_ascii_case(n)));
        self.names.extend(names);
        self.editing.is_some()
    }
    pub fn toggle(&mut self, index: usize) {
        let Some(mode) = self.editing else { return };
        let Some(name) = self.names.get(index) else {
            return;
        };
        let list = &mut self.lists[mode];
        if listed(list, name) {
            *list = list
                .split('|')
                .filter(|n| !n.eq_ignore_ascii_case(name))
                .collect::<Vec<_>>()
                .join("|");
        } else {
            if !list.is_empty() {
                list.push('|');
            }
            list.push_str(name);
        }
    }
}
#[test]
fn timer_boundaries_and_exceptions() {
    assert_eq!(target(17 * 60, true), 18 * 60);
    assert_eq!(target(18 * 60, true), 21 * 60);
    assert_eq!(target(21 * 60, true), 8 * 60);
    let t = now_ticks();
    assert_eq!(until(t, 0, 0), t + 3600 * SECOND);
    assert_eq!(until(t, 0, t + 3600 * SECOND), t + 5400 * SECOND);
    assert_eq!(clock(until(t, 2, 0)), "08:00");
    let mut a = Apps::default();
    a.open(1, false);
    assert!(listed(&a.lists[1], "slack"));
    a.toggle(0);
    assert!(!listed(&a.lists[1], "Slack"));
    a.toggle(0);
    assert!(listed(&a.lists[1], "Slack"));
}
