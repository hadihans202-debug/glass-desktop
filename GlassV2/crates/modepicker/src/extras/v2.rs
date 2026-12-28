//! Extras v2 (owner's picks, 2026-12-19): the decisions behind Sound, Stay awake, Cleanup, Notes,
//! Snippets, Alerts, Refresh, Bluetooth batteries, Apps, Wi-Fi check, Hotkeys, Game clips and Snap
//! layouts. Free of Windows so tests reach them; `live` does the Windows side behind `os::Gate`.
//! Notes and snippets stay on this PC: nothing here logs or sends their text.
use super::{DAY, HOUR, MIN, is_headphones};
use crate::planner::Panel;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

// ---- What the pages show (ui::app keeps it current) ----

/// Everything the v2 pages draw. `notes` and `snippets` hold the user's own text: never logged,
/// never put in an AI snapshot.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    /// Stay awake: what it runs until (None: off) and why (auto).
    pub awake: Option<AwakeRun>,
    pub awake_auto: Option<&'static str>,
    pub cleanup: BTreeMap<Clean, u64>,
    /// "Where it went": folder names, on the page only. Never logged, never sent.
    pub space: glass_sys::space::Map,
    /// (when ms, bytes freed), oldest first.
    pub freed: Vec<(u64, u64)>,
    pub notes: Vec<Note>,
    pub note_query: String,
    pub snippets: Vec<Snippet>,
    /// (when ms, title), newest last.
    pub alert_log: Vec<(u64, String)>,
    pub snoozed_until: Option<u64>,
    /// Connected Bluetooth devices: (id, name, battery %).
    pub bt: Vec<(String, String, Option<u8>)>,
    pub bt_hist: BTreeMap<String, Vec<u8>>,
    pub apps_by_battery: bool,
    /// The quieter apps are listed too (until the page is left).
    pub apps_more: bool,
    /// The two lists as last shown, while the pointer is on the page: no row leaves its place
    /// from under it.
    pub held: Option<[Vec<AppUse>; 2]>,
    /// The same for the list of a live page (Processor, Memory, Graphics). Empty: not held.
    pub held_live: Vec<crate::stats::Hog>,
    /// The apps (lowercase) that passed another one an odd number of times: such a row is a new
    /// one, which fades out and in again instead of sliding through the others.
    pub passed: std::collections::BTreeSet<String>,
    /// The listed apps' own icons, by exe name (lowercase).
    pub app_icons: BTreeMap<String, glass_sys::pilot_data::Image>,
    pub paused: Vec<String>,
    /// The calmed apps, and the ones that may be (exe names, lowercase). Never stored or logged.
    pub calm: Vec<String>,
    pub calm_offer: Vec<String>,
    /// The Wi-Fi check: each step's result (None: not checked yet), and whether it runs.
    pub net: Option<[Option<bool>; 5]>,
    pub net_running: bool,
    /// About how many bytes the running look at the disk will find (0: not known).
    pub space_of: u64,
    /// The Cleanup page's folder walk is under way.
    pub sizes_running: bool,
    pub net_note: Option<String>,
    /// Wi-Fi signal, 0-100, oldest first.
    pub signal: Vec<u8>,
    /// (hotkey, combo text, Windows gave it to us).
    pub hotkeys: Vec<(Hotkey, String, bool)>,
    pub recording: Option<Hotkey>,
    /// Sound outputs: (id, name, default).
    pub outputs: Vec<(String, String, bool)>,
    pub mic_muted: Option<bool>,
    /// Equalizer APO is installed, and the preset picked.
    pub eq: Option<usize>,
    pub eq_installed: bool,
    /// Per-app refresh rules: exe name -> Hz (0 = the screen's highest).
    pub hz_rules: BTreeMap<String, i32>,
    /// Game Bar keeps the last 30 s.
    pub clips30: Option<bool>,
}

// ---- Sound ----

/// Auto headphones: a headphone output that just appeared, while the default isn't headphones.
/// `now`: (id, name, default).
pub fn new_headphones(before: &[String], now: &[(String, String, bool)]) -> Option<String> {
    if before.is_empty() || now.iter().any(|o| o.2 && is_headphones(&o.1)) {
        return None;
    }
    now.iter()
        .find(|o| !before.contains(&o.0) && is_headphones(&o.1))
        .map(|o| o.0.clone())
}

/// Equalizer APO presets: (name, what it does, preamp dB, GraphicEQ points).
pub const EQ: &[(&str, &str, i32, &str)] = &[
    ("Flat", "No change to the sound", 0, "25 0; 16000 0"),
    (
        "Bass boost",
        "Deeper lows for music and games",
        -6,
        "25 6; 60 6; 150 3; 400 0; 16000 0",
    ),
    (
        "Voice",
        "Clearer speech for calls and videos",
        -4,
        "25 -6; 150 -3; 400 0; 2000 4; 4000 3; 8000 0; 16000 -2",
    ),
    (
        "Treble",
        "Brighter highs",
        -5,
        "25 0; 2000 0; 6000 3; 16000 5",
    ),
];
pub const EQ_FILE: &str = "ModePicker EQ.txt";
/// The preset as an Equalizer APO config.
pub fn eq_text(i: usize) -> Option<String> {
    let (name, _, pre, points) = EQ.get(i)?;
    Some(format!(
        "# ModePicker: {name}\r\nPreamp: {pre} dB\r\nGraphicEQ: {points}\r\n"
    ))
}
/// Which preset a saved file holds.
pub fn eq_picked(file: &str) -> Option<usize> {
    let name = file.lines().next()?.strip_prefix("# ModePicker: ")?.trim();
    EQ.iter().position(|e| e.0 == name)
}
/// Equalizer APO's config.txt with our file included (None: already there).
pub fn eq_include(config: &str) -> Option<String> {
    let line = format!("Include: {EQ_FILE}");
    if config.lines().any(|l| l.trim().eq_ignore_ascii_case(&line)) {
        return None;
    }
    let sep = if config.is_empty() || config.ends_with('\n') {
        ""
    } else {
        "\r\n"
    };
    Some(format!("{config}{sep}{line}\r\n"))
}

// ---- Stay awake ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Until {
    Minutes(u64),
    Forever,
    Unplugged,
    /// V1: until downloads finish (the existing `Awake` watch).
    Downloads,
}
pub const AWAKE_FOR: [(&str, Until); 6] = [
    ("30 min", Until::Minutes(30)),
    ("1 hour", Until::Minutes(60)),
    ("2 hours", Until::Minutes(120)),
    ("Until I stop it", Until::Forever),
    ("Until unplugged", Until::Unplugged),
    ("Until downloads finish", Until::Downloads),
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AwakeRun {
    pub until: Until,
    pub since: u64,
}
impl AwakeRun {
    /// Why it ends now, if it does. Never runs the battery under 20 %.
    pub fn end(&self, now: u64, ac: bool, pct: Option<i32>) -> Option<&'static str> {
        if !ac && pct.is_some_and(|p| p < 20) {
            return Some("Battery under 20%");
        }
        match self.until {
            Until::Minutes(m) if now >= self.since + m * MIN => Some("Time's up"),
            Until::Unplugged if !ac => Some("Unplugged"),
            _ => None,
        }
    }
    /// "1 h 20 min left", "Until unplugged".
    pub fn line(&self, now: u64) -> String {
        match self.until {
            Until::Minutes(m) => {
                let left = (self.since + m * MIN).saturating_sub(now);
                format!("{} left", crate::ui::dur(left as f64 / MIN as f64))
            }
            Until::Forever => "Until you stop it".into(),
            Until::Unplugged => "Until unplugged".into(),
            Until::Downloads => "Until downloads finish".into(),
        }
    }
}
/// Auto stay awake: a call or screen share (mic or camera in use), video (sound playing with a
/// fullscreen window), a download (over 1 MB/s). Not under 20 % on battery.
pub fn auto_reason(
    call: impl FnOnce() -> bool,
    video: impl FnOnce() -> bool,
    download_mbps: f64,
    ac: bool,
    pct: Option<i32>,
) -> Option<&'static str> {
    if !ac && pct.is_some_and(|p| p < 20) {
        return None;
    }
    if call() {
        Some("A call or screen share")
    } else if video() {
        Some("Video playing")
    } else if download_mbps > 1. {
        Some("Downloading")
    } else {
        None
    }
}

// ---- Cleanup ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Clean {
    Temp,
    Shaders,
    Browsers,
    RecycleBin,
    Installers,
}
impl Clean {
    pub const ALL: [Self; 5] = [
        Self::Temp,
        Self::Shaders,
        Self::Browsers,
        Self::RecycleBin,
        Self::Installers,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Self::Temp => "Temporary files",
            Self::Shaders => "Shader caches",
            Self::Browsers => "Browser caches",
            Self::RecycleBin => "Recycle Bin",
            Self::Installers => "Old installers",
        }
    }
    pub fn desc(self) -> &'static str {
        match self {
            Self::Temp => "Old temp files and game clips · DNS cache too",
            Self::Shaders => "Rebuilt by games · only when no game runs",
            Self::Browsers => "Chrome, Edge, Brave, Firefox · files in use stay",
            Self::RecycleBin => "Deleted over 30 days ago",
            Self::Installers => "Setup files in Downloads over 30 days",
        }
    }
}
pub const OLD_DAYS: u64 = 30;
/// Chromium and Firefox cache folders under %LOCALAPPDATA%, every profile.
pub fn browser_cache_dirs(local: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for b in [
        r"Google\Chrome\User Data",
        r"Microsoft\Edge\User Data",
        r"BraveSoftware\Brave-Browser\User Data",
    ] {
        let Ok(list) = std::fs::read_dir(local.join(b)) else {
            continue;
        };
        for p in list.flatten().map(|e| e.path()) {
            for c in [r"Cache\Cache_Data", "Code Cache", "GPUCache"] {
                let d = p.join(c);
                if d.is_dir() {
                    out.push(d);
                }
            }
        }
    }
    if let Ok(list) = std::fs::read_dir(local.join(r"Mozilla\Firefox\Profiles")) {
        out.extend(
            list.flatten()
                .map(|e| e.path().join("cache2"))
                .filter(|d| d.is_dir()),
        );
    }
    out.sort();
    out
}
/// When a Recycle Bin item was deleted, from its `$I` file (versions 1 and 2): Unix ms.
pub fn recycled_at(i_file: &[u8]) -> Option<u64> {
    let version = u64::from_le_bytes(i_file.get(..8)?.try_into().ok()?);
    if !(1..=2).contains(&version) {
        return None;
    }
    let ft = u64::from_le_bytes(i_file.get(16..24)?.try_into().ok()?);
    (ft / 10_000).checked_sub(11_644_473_600_000)
}
/// A setup file by its extension.
pub fn is_installer(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    [
        ".exe",
        ".msi",
        ".msix",
        ".msixbundle",
        ".appx",
        ".appxbundle",
    ]
    .iter()
    .any(|e| n.ends_with(e))
}
/// The freed-space history, "ms:bytes" pairs, the last 12.
pub fn freed_add(log: &str, now: u64, bytes: u64) -> String {
    let mut v = freed_parse(log);
    v.push((now, bytes));
    let skip = v.len().saturating_sub(12);
    v[skip..]
        .iter()
        .map(|(t, b)| format!("{t}:{b}"))
        .collect::<Vec<_>>()
        .join(",")
}
pub fn freed_parse(log: &str) -> Vec<(u64, u64)> {
    log.split(',')
        .filter_map(|p| {
            let (t, b) = p.split_once(':')?;
            Some((t.parse().ok()?, b.parse().ok()?))
        })
        .collect()
}

// ---- Notes (Quick Notes.txt, plain text) ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// Its first line in the file (pin and tick edit only that line).
    pub line: usize,
    pub stamp: String,
    pub text: String,
    pub pinned: bool,
    /// A checklist item: done or not.
    pub check: Option<bool>,
}
const PIN: &str = "[pin] ";
fn stamped(line: &str) -> Option<(&str, &str)> {
    let b = line.as_bytes();
    let ok = line.len() >= 18
        && b[..16].iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b' ',
            13 => *c == b':',
            _ => c.is_ascii_digit(),
        })
        && b[16..18] == *b"  ";
    ok.then(|| (&line[..16], &line[18..]))
}
/// The notes in the file; lines that aren't ours join the note above them.
pub fn parse_notes(file: &str) -> Vec<Note> {
    let mut out: Vec<Note> = Vec::new();
    for (i, line) in file.lines().enumerate() {
        if let Some((stamp, rest)) = stamped(line) {
            let (pinned, rest) = match rest.strip_prefix(PIN) {
                Some(r) => (true, r),
                None => (false, rest),
            };
            let (check, rest) = if let Some(r) = rest.strip_prefix("[ ] ") {
                (Some(false), r)
            } else if let Some(r) = rest.strip_prefix("[x] ") {
                (Some(true), r)
            } else {
                (None, rest)
            };
            out.push(Note {
                line: i,
                stamp: stamp.into(),
                text: rest.into(),
                pinned,
                check,
            });
        } else if let Some(n) = out.last_mut()
            && !line.trim().is_empty()
        {
            n.text.push('\n');
            n.text.push_str(line.trim());
        }
    }
    out
}
/// Pinned first, then newest first; only those holding every word of the query.
pub fn notes_shown<'a>(notes: &'a [Note], query: &str) -> Vec<&'a Note> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut v: Vec<&Note> = notes
        .iter()
        .rev()
        .filter(|n| {
            let t = n.text.to_lowercase();
            words.iter().all(|w| t.contains(w))
        })
        .collect();
    v.sort_by_key(|n| !n.pinned);
    v
}
/// The file with one note's pin or tick flipped (None: that line isn't a note any more).
pub fn note_flip(file: &str, line: usize, pin: bool) -> Option<String> {
    let mut lines: Vec<String> = file.lines().map(str::to_owned).collect();
    let l = lines.get_mut(line)?;
    let (stamp, rest) = stamped(l)?;
    let (pinned, rest) = match rest.strip_prefix(PIN) {
        Some(r) => (true, r),
        None => (false, rest),
    };
    let rest = if pin {
        rest.to_owned()
    } else if let Some(r) = rest.strip_prefix("[ ] ") {
        format!("[x] {r}")
    } else {
        format!("[ ] {}", rest.strip_prefix("[x] ")?)
    };
    let pinned = pinned != pin;
    *l = format!("{stamp}  {}{rest}", if pinned { PIN } else { "" });
    Some(lines.join("\r\n") + "\r\n")
}
/// The file without the note that starts at `line` with `stamp` (None: it moved or changed).
pub fn note_delete(file: &str, line: usize, stamp: &str) -> Option<String> {
    let mut lines: Vec<&str> = file.lines().collect();
    if stamped(lines.get(line)?)?.0 != stamp {
        return None;
    }
    // The note runs to the next stamped line.
    let end = (line + 1..lines.len())
        .find(|&i| stamped(lines[i]).is_some())
        .unwrap_or(lines.len());
    lines.drain(line..end);
    Some(lines.iter().map(|l| format!("{l}\r\n")).collect())
}
/// "2026-12-19 14:05" as minutes since 1970 (local, no zone).
pub fn civil_minutes(s: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d, h, mi) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?);
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 1440 + h * 60 + mi)
}
pub fn civil_text(min: i64) -> String {
    let (days, rem) = (min.div_euclid(1440), min.rem_euclid(1440));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 60, rem % 60)
}
/// A reminder in a note ("remind me in 20 min …", "remind at 18:30 …"): when it is due, local.
pub fn reminder(stamp: &str, text: &str) -> Option<String> {
    let low = text.to_lowercase();
    let at = low.find("remind")?;
    let words: Vec<&str> = low[at..].split_whitespace().take(6).collect();
    let base = civil_minutes(stamp)?;
    for (i, w) in words.iter().enumerate() {
        let next = words.get(i + 1).copied().unwrap_or("");
        if *w == "in" {
            let n: i64 = next.trim_end_matches(['m', 'h']).parse().ok()?;
            let unit = words.get(i + 2).copied().unwrap_or("");
            let hours = next.ends_with('h') || unit.starts_with('h');
            return Some(civil_text(base + if hours { n * 60 } else { n }));
        }
        if *w == "at" {
            let (h, m) = next.split_once(':')?;
            let (h, m): (i64, i64) = (h.parse().ok()?, m.get(..2)?.parse().ok()?);
            if h > 23 || m > 59 {
                return None;
            }
            let day = base - base.rem_euclid(1440);
            let t = day + h * 60 + m;
            return Some(civil_text(if t <= base { t + 1440 } else { t }));
        }
    }
    None
}

// ---- Snippets (Ctrl+Alt+V palette) ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    pub code: String,
    pub text: String,
    pub folder: String,
}
pub const SNIPPETS_HEADER: &str = "# Text snippets: Ctrl+Alt+V opens the palette; type to find one, Enter types it.\r\n\
# One per line:   ;code = text      \\n = new line.   {date} {time} {clipboard} are filled in.\r\n\
# [Folder] on its own line puts the snippets under it in that folder.\r\n\
# Examples (remove the # to use them):\r\n\
# ;addr = 12 Example Street, Your City\r\n\
# [Work]\r\n\
# ;sig = Thanks,\\nYour name\r\n";
/// ";code = text" lines under "[Folder]" headers (V1's file still reads the same).
pub fn parse_snippets(text: &str) -> Vec<Snippet> {
    let mut folder = String::new();
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(f) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            folder = f.trim().to_owned();
            continue;
        }
        let Some(eq) = line.find('=') else { continue };
        if !line.starts_with(';') || eq < 2 {
            continue;
        }
        let code = line[..eq].trim();
        if code.chars().count() > 1 && code.chars().skip(1).all(char::is_alphanumeric) {
            out.push(Snippet {
                code: code.to_lowercase(),
                text: line[eq + 1..].trim().replace("\\n", "\n"),
                folder: folder.clone(),
            });
        }
    }
    out
}
/// A subsequence match of `q` in `hay` (case ignored): higher is better, None no match.
pub fn fuzzy(q: &str, hay: &str) -> Option<i32> {
    let h: Vec<char> = hay.to_lowercase().chars().collect();
    let mut score = 0;
    let mut at = 0;
    let mut last: Option<usize> = None;
    for c in q.to_lowercase().chars().filter(|c| !c.is_whitespace()) {
        let i = at + h[at..].iter().position(|x| *x == c)?;
        score += match last {
            Some(l) if l + 1 == i => 5,
            _ if i == 0 || !h[i - 1].is_alphanumeric() => 3,
            _ => 1,
        };
        last = Some(i);
        at = i + 1;
    }
    Some(score * 100 / (h.len() as i32 + 10))
}
/// The palette's order: best match first; with no query, recently used first.
pub fn palette(list: &[Snippet], query: &str, recent: &[String]) -> Vec<usize> {
    let rank = |s: &Snippet| {
        recent
            .iter()
            .position(|r| *r == s.code)
            .unwrap_or(usize::MAX)
    };
    let mut v: Vec<(usize, i32)> = list
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            if query.trim().is_empty() {
                return Some((i, 0));
            }
            let hay = format!("{} {} {}", s.folder, s.code, s.text);
            fuzzy(query, &hay).map(|sc| (i, sc))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(rank(&list[a.0]).cmp(&rank(&list[b.0]))));
    v.into_iter().map(|x| x.0).collect()
}
/// {date} {time} {clipboard} filled in.
pub fn expand(text: &str, date: &str, time: &str, clipboard: &str) -> String {
    text.replace("{date}", date)
        .replace("{time}", time)
        .replace("{clipboard}", clipboard)
}
/// The recently used codes, newest first, the last 10 ("|"-joined in the store).
pub fn recent_add(list: &str, code: &str) -> String {
    let mut v: Vec<&str> = list
        .split('|')
        .filter(|c| !c.is_empty() && *c != code)
        .collect();
    v.insert(0, code);
    v.truncate(10);
    v.join("|")
}

// ---- Alerts ----

/// Quiet hours picks (Settings › Alerts).
pub const QUIET: &[(&str, &str)] = &[
    ("Off", ""),
    ("22–7", "22-7"),
    ("23–7", "23-7"),
    ("0–8", "0-8"),
];
/// Inside quiet hours ("22-7": from 22:00 to 07:00) at this local minute of the day.
pub fn quiet_now(hours: &str, minute: u32) -> bool {
    let Some((a, b)) = hours.split_once('-') else {
        return false;
    };
    let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) else {
        return false;
    };
    let (a, b) = (a * 60, b * 60);
    if a == b {
        false
    } else if a < b {
        (a..b).contains(&minute)
    } else {
        minute >= a || minute < b
    }
}
/// The alert history, "ms\u{1f}title" records joined by "\u{1e}", the last 20.
pub fn log_add(log: &str, now: u64, title: &str) -> String {
    let clean: String = title.chars().filter(|c| !c.is_control()).take(80).collect();
    let mut v = log_parse(log);
    v.push((now, clean));
    let skip = v.len().saturating_sub(20);
    v[skip..]
        .iter()
        .map(|(t, s)| format!("{t}\u{1f}{s}"))
        .collect::<Vec<_>>()
        .join("\u{1e}")
}
pub fn log_parse(log: &str) -> Vec<(u64, String)> {
    log.split('\u{1e}')
        .filter_map(|r| {
            let (t, s) = r.split_once('\u{1f}')?;
            Some((t.parse().ok()?, s.to_owned()))
        })
        .collect()
}
/// Battery health crossed under 80, 70 or 60 % since it was last seen.
pub fn health_dropped(seen: Option<u8>, now: u8) -> bool {
    seen.is_some_and(|s| [80, 70, 60].iter().any(|t| s >= *t && now < *t))
}

// ---- Refresh rate ----

/// (Screen, its rate before a game, the rate the game brought along.)
pub type GameBack = (String, i32, i32);
/// "120|60|<screen>"
pub fn game_back(s: &str) -> Option<GameBack> {
    let mut p = s.splitn(3, '|');
    let (before, own) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    Some((p.next()?.to_owned(), before, own))
}
/// A game's own rate (`own`, 0: none or no longer): what to set now, and what to keep for the
/// way back. One the screen does not offer is none; one he changed himself meanwhile stays.
pub fn game_hz(p: &Panel, own: i32, back: Option<GameBack>) -> (Option<i32>, Option<GameBack>) {
    let back = back.filter(|b| b.0 == p.device);
    if own > 0 && p.rates.contains(&own) {
        let before = back.map_or(p.hz, |b| b.1);
        let set = (own != p.hz).then_some(own);
        return (set, Some((p.device.clone(), before, own)));
    }
    let undo = back.filter(|b| b.2 == p.hz && b.1 != p.hz && p.rates.contains(&b.1));
    (undo.map(|b| b.1), None)
}
/// The rate the main screen should run: a game's `own` wins, else a game or a "max" rule keeps it
/// high, a rule picks its rate, else the charger gets the highest and the battery 60 Hz. None:
/// leave it.
pub fn want_hz(p: &Panel, ac: bool, game: bool, rule: Option<i32>, own: i32) -> Option<i32> {
    let max = *p.rates.iter().max()?;
    let low = if p.rates.contains(&60) {
        60
    } else {
        *p.rates.iter().min()?
    };
    let t = match rule {
        _ if p.rates.contains(&own) => own,
        _ if game => max,
        Some(0) => max,
        Some(hz) if p.rates.contains(&hz) => hz,
        _ if ac => max,
        _ => low,
    };
    (t != p.hz).then_some(t)
}
/// "app=hz" pairs joined by ";".
pub fn rules_parse(s: &str) -> BTreeMap<String, i32> {
    s.split(';')
        .filter_map(|p| {
            let (a, h) = p.split_once('=')?;
            Some((a.to_lowercase(), h.parse().ok()?))
        })
        .collect()
}
pub fn rules_text(r: &BTreeMap<String, i32>) -> String {
    r.iter()
        .map(|(a, h)| format!("{a}={h}"))
        .collect::<Vec<_>>()
        .join(";")
}
/// A rule row's next state: none -> highest -> 60 Hz -> none.
pub fn rule_next(now: Option<i32>) -> Option<i32> {
    match now {
        None => Some(0),
        Some(0) => Some(60),
        _ => None,
    }
}

// ---- Bluetooth batteries ----

/// Low battery: warns at 20 % once, again only after it charged past 30 %.
#[derive(Clone, Debug, Default)]
pub struct BtLow {
    warned: BTreeSet<String>,
}
impl BtLow {
    pub fn check(&mut self, list: &[(String, u8)]) -> Vec<(String, u8)> {
        let mut out = Vec::new();
        for (n, l) in list {
            if *l > 30 {
                self.warned.remove(n);
            } else if *l <= 20 && self.warned.insert(n.clone()) {
                out.push((n.clone(), *l));
            }
        }
        out
    }
}
/// Adds a reading to a device's history (every 10 min, the last 36 = 6 h).
pub fn bt_hist_add(h: &mut BTreeMap<String, Vec<u8>>, list: &[(String, u8)]) {
    for (n, l) in list {
        let v = h.entry(n.clone()).or_default();
        v.push(*l);
        let skip = v.len().saturating_sub(36);
        v.drain(..skip);
    }
}

// ---- Apps ----

/// One app's use, merged from the CPU, memory and GPU lists.
#[derive(Clone, Debug, PartialEq)]
pub struct AppUse {
    pub name: String,
    pub label: String,
    pub cpu: f64,
    pub mem: u64,
    pub gpu: u64,
    pub endable: bool,
}
impl AppUse {
    /// A rough battery cost in watts: CPU load, the RTX awake, memory refresh.
    pub fn drain(&self) -> f64 {
        self.cpu * 0.35 + if self.gpu > 0 { 8. } else { 0. } + self.mem as f64 / (4u64 << 30) as f64
    }
}
pub fn merge_apps(a: &crate::stats::Apps) -> Vec<AppUse> {
    let mut m: BTreeMap<String, AppUse> = BTreeMap::new();
    let mut add = |h: &crate::stats::Hog, f: &dyn Fn(&mut AppUse)| {
        let e = m.entry(h.name.to_lowercase()).or_insert_with(|| AppUse {
            name: h.name.clone(),
            label: h.label.clone(),
            cpu: 0.,
            mem: 0,
            gpu: 0,
            endable: h.endable(),
        });
        e.endable |= h.endable();
        f(e);
    };
    for h in &a.cpu {
        add(h, &|e| {
            e.cpu += h.cpu;
            e.mem = e.mem.max(h.bytes);
        });
    }
    for h in &a.memory {
        add(h, &|e| e.mem = e.mem.max(h.bytes));
    }
    for h in a.gpu.iter().flatten() {
        add(h, &|e| e.gpu = e.gpu.max(h.bytes));
    }
    for h in &a.open {
        add(h, &|e| e.mem = e.mem.max(h.bytes));
    }
    m.into_values().collect()
}
/// Busiest first, or biggest battery cost first.
pub fn sort_apps(v: &mut [AppUse], battery: bool) {
    let key = |a: &AppUse| {
        if battery {
            a.drain()
        } else {
            a.cpu + a.mem as f64 / (1u64 << 30) as f64
        }
    };
    v.sort_by(|a, b| key(b).total_cmp(&key(a)));
}
/// The apps of both lists that pass another: all but the longest run that kept its order, and
/// those that went over the row between the two parts of the page (`.1`: under it).
pub fn passing(old: &[(String, bool)], new: &[(String, bool)]) -> Vec<String> {
    let both = new
        .iter()
        .filter_map(|n| Some((old.iter().position(|o| o.0 == n.0)?, n)));
    let (kept, mut out): (Vec<_>, Vec<_>) = both.partition(|(i, n)| old[*i].1 == n.1);
    // For each: how long the run in order that ends with it is, and the one before it in it.
    let mut runs: Vec<(usize, Option<usize>)> = Vec::new();
    for (i, k) in kept.iter().enumerate() {
        let before = (0..i)
            .filter(|&j| kept[j].0 < k.0)
            .max_by_key(|&j| runs[j].0);
        runs.push((before.map_or(1, |j| runs[j].0 + 1), before));
    }
    let mut stays = vec![false; kept.len()];
    let mut at = (0..kept.len()).max_by_key(|&i| runs[i].0);
    while let Some(i) = at {
        stays[i] = true;
        at = runs[i].1;
    }
    out.extend(kept.iter().zip(stays).filter(|k| !k.1).map(|k| *k.0));
    out.into_iter().map(|(_, n)| n.0.clone()).collect()
}
/// A process and everything it started, children before parents. `procs`: (pid, parent).
/// Windows reuses numbers, so a child counts only if it `started` after its parent.
pub fn tree(procs: &[(u32, u32)], root: u32, started: impl Fn(u32) -> Option<u64>) -> Vec<u32> {
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let p = out[i];
        for (c, par) in procs {
            if *par == p
                && *c != p
                && !out.contains(c)
                && started(p)
                    .zip(started(*c))
                    .is_some_and(|(parent, child)| child >= parent)
            {
                out.push(*c);
            }
        }
        i += 1;
    }
    out.reverse();
    out
}

// ---- Wi-Fi check ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Net {
    Adapter,
    Address,
    Router,
    Dns,
    Internet,
}
pub const NET: [(Net, &str); 5] = [
    (Net::Adapter, "Wi-Fi adapter"),
    (Net::Address, "IP address"),
    (Net::Router, "Router"),
    (Net::Dns, "DNS"),
    (Net::Internet, "Internet"),
];
/// The first step that failed (the later ones can't work without it).
pub fn first_broken(r: &[Option<bool>; 5]) -> Option<Net> {
    r.iter().position(|x| *x == Some(false)).map(|i| NET[i].0)
}
/// What the fix for a step does.
pub fn fix_text(n: Net) -> &'static str {
    match n {
        Net::Adapter => "Turns Wi-Fi off and on",
        Net::Address => "Reconnects for a new address",
        Net::Router => "Reconnects to the router",
        Net::Dns => "Clears the DNS cache",
        Net::Internet => "Opens the sign-in page, or offers a network reset",
    }
}
/// Auto-fix on a drop: Wi-Fi joined but no internet two checks in a row (1 min), at most every
/// 10 minutes.
#[derive(Clone, Debug, Default)]
pub struct NetWatch {
    offline: u32,
    fixed_at: Option<u64>,
}
impl NetWatch {
    pub fn check(&mut self, wlan: bool, internet: bool, now: u64) -> bool {
        self.offline = if wlan && !internet {
            self.offline + 1
        } else {
            0
        };
        if self.offline >= 2
            && self
                .fixed_at
                .is_none_or(|t| now.saturating_sub(t) >= 10 * MIN)
        {
            self.fixed_at = Some(now);
            self.offline = 0;
            return true;
        }
        false
    }
}
pub fn signal_add(v: &mut Vec<u8>, level: u8) {
    v.push(level.min(100));
    let skip = v.len().saturating_sub(40);
    v.drain(..skip);
}

// ---- Hotkeys (editable) ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hotkey {
    Note,
    Pin,
    ForceClose,
    Search,
    Palette,
}
pub const HOTKEYS: [(Hotkey, &str, &str, &str); 5] = [
    (Hotkey::Note, "note", "Quick note", "Ctrl+Alt+N"),
    (Hotkey::Pin, "pin", "Keep window on top", "Ctrl+Alt+T"),
    (Hotkey::ForceClose, "force", "Force close", "Ctrl+Alt+F4"),
    (Hotkey::Search, "search", "Search the web", "Ctrl+Alt+S"),
    (Hotkey::Palette, "palette", "Snippets palette", "Ctrl+Alt+V"),
];
impl Hotkey {
    fn at(self) -> usize {
        HOTKEYS.iter().position(|h| h.0 == self).unwrap_or(0)
    }
    pub fn key(self) -> &'static str {
        HOTKEYS[self.at()].1
    }
    pub fn title(self) -> &'static str {
        HOTKEYS[self.at()].2
    }
    pub fn stock(self) -> &'static str {
        HOTKEYS[self.at()].3
    }
    /// RegisterHotKey ids (V1's 0x4003 and up).
    pub fn id(self) -> i32 {
        0x4003 + self.at() as i32
    }
    pub fn from_id(id: i32) -> Option<Self> {
        HOTKEYS.iter().map(|h| h.0).find(|h| h.id() == id)
    }
}
/// (MOD_*, vk) as "Ctrl+Alt+N".
pub fn hotkey_text(mods: u32, vk: u32) -> String {
    let mut s = String::new();
    for (bit, n) in [(2, "Ctrl"), (1, "Alt"), (4, "Shift"), (8, "Win")] {
        if mods & bit != 0 {
            s.push_str(n);
            s.push('+');
        }
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => s.push(char::from(vk as u8)),
        0x70..=0x87 => s.push_str(&format!("F{}", vk - 0x6F)),
        _ => s.push('?'),
    }
    s
}
/// A recorded combo is usable: at least Ctrl, Alt or Win, and a letter, digit or F key.
pub fn hotkey_ok(mods: u32, vk: u32) -> bool {
    mods & (1 | 2 | 8) != 0 && (matches!(vk, 0x30..=0x39 | 0x41..=0x5A | 0x70..=0x87))
}
/// The combos two of ours share, and Windows' own that can't be taken.
pub fn hotkey_clash(list: &[(Hotkey, String)]) -> Vec<Hotkey> {
    const WINDOWS: [&str; 4] = ["Ctrl+Alt+Del", "Win+L", "Win+D", "Win+Alt+G"];
    list.iter()
        .filter(|(h, c)| {
            WINDOWS.iter().any(|w| w.eq_ignore_ascii_case(c))
                || list
                    .iter()
                    .any(|(o, oc)| o != h && oc.eq_ignore_ascii_case(c))
        })
        .map(|x| x.0)
        .collect()
}
/// The cheat sheet: every Ctrl+Alt key this app and Windows give you.
pub fn cheat_sheet(list: &[(Hotkey, String, bool)]) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = list
        .iter()
        .map(|(h, c, _)| (c.clone(), h.title().to_owned()))
        .collect();
    v.push(("Win+Alt+G".into(), "Save the last 30 s (Game Bar)".into()));
    v.push(("Win+Z".into(), "Windows' snap layouts".into()));
    v
}

// ---- Snap layouts ----

/// (name, [x, y, w, h] as fractions of the work area).
pub const LAYOUTS: &[(&str, [f32; 4])] = &[
    ("Left half", [0., 0., 0.5, 1.]),
    ("Right half", [0.5, 0., 0.5, 1.]),
    ("Left two thirds", [0., 0., 2. / 3., 1.]),
    ("Right third", [2. / 3., 0., 1. / 3., 1.]),
    ("Top left quarter", [0., 0., 0.5, 0.5]),
    ("Top right quarter", [0.5, 0., 0.5, 0.5]),
    ("Centre", [0.15, 0.1, 0.7, 0.8]),
];
/// A layout's rectangle in a work area [left, top, right, bottom]: [x, y, w, h] in pixels.
pub fn place(wa: [i32; 4], f: [f32; 4]) -> [i32; 4] {
    let (w, h) = ((wa[2] - wa[0]) as f32, (wa[3] - wa[1]) as f32);
    let x = wa[0] + (w * f[0]).round() as i32;
    let y = wa[1] + (h * f[1]).round() as i32;
    let r = wa[0] + (w * (f[0] + f[2])).round() as i32;
    let b = wa[1] + (h * (f[1] + f[3])).round() as i32;
    [x, y, r - x, b - y]
}

/// "Today 14:05"-style short time for a history row (Unix ms).
pub fn ago_text(now: u64, at: u64) -> String {
    let d = now.saturating_sub(at);
    if d < DAY {
        crate::ui::ago(now, at)
    } else {
        match d / DAY {
            1 => "1 day ago".into(),
            n => format!("{n} days ago"),
        }
    }
}
/// Hours as ms (snooze).
pub fn hours(h: u64) -> u64 {
    h * HOUR
}

#[test]
fn a_hand_edited_note_line_never_panics() {
    let notes = parse_notes("2026-12-19 14:05  ok\n2026-12-19 14:05 \u{e9}t\u{e9}\n");
    assert_eq!(notes.len(), 1);
    assert!(notes[0].text.ends_with("\u{e9}t\u{e9}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headphones_and_eq() {
        let o = |id: &str, n: &str, d: bool| (id.to_owned(), n.to_owned(), d);
        let before = vec!["spk".to_owned()];
        let now = vec![
            o("spk", "Speakers (Realtek)", true),
            o("hp", "Headphones (WH-1000XM5)", false),
        ];
        assert_eq!(new_headphones(&before, &now), Some("hp".into()));
        assert_eq!(new_headphones(&[], &now), None, "first look: nothing new");
        let on = vec![o("hp", "Headphones (WH-1000XM5)", true)];
        assert_eq!(new_headphones(&before, &on), None, "already on them");
        let t = eq_text(1).unwrap_or_default();
        assert!(t.contains("GraphicEQ: 25 6;") && t.contains("Preamp: -6 dB"));
        assert_eq!(eq_picked(&t), Some(1));
        assert_eq!(eq_picked("junk"), None);
        assert_eq!(
            eq_include("Device: all"),
            Some(format!("Device: all\r\nInclude: {EQ_FILE}\r\n"))
        );
        assert_eq!(eq_include(&format!("x\r\nInclude: {EQ_FILE}\r\n")), None);
    }

    #[test]
    fn stay_awake_ends() {
        let r = AwakeRun {
            until: Until::Minutes(30),
            since: 0,
        };
        assert_eq!(r.end(29 * MIN, true, Some(50)), None);
        assert_eq!(r.end(30 * MIN, true, Some(50)), Some("Time's up"));
        assert_eq!(r.end(MIN, false, Some(19)), Some("Battery under 20%"));
        assert_eq!(r.line(10 * MIN), "20 min left");
        let u = AwakeRun {
            until: Until::Unplugged,
            since: 0,
        };
        assert_eq!(u.end(DAY, true, Some(5)), None, "on the charger");
        assert_eq!(u.end(DAY, false, Some(80)), Some("Unplugged"));
        let f = AwakeRun {
            until: Until::Forever,
            since: 0,
        };
        assert_eq!(f.end(9 * DAY, false, Some(40)), None);
        assert_eq!(
            auto_reason(|| true, || false, 0., true, None),
            Some("A call or screen share")
        );
        assert_eq!(
            auto_reason(|| false, || true, 0., false, Some(50)),
            Some("Video playing")
        );
        assert_eq!(
            auto_reason(|| false, || false, 2., true, None),
            Some("Downloading")
        );
        assert_eq!(
            auto_reason(|| true, || true, 9., false, Some(15)),
            None,
            "under 20 %"
        );
        // Every 30 s: a probe whose answer can't change the result is not run.
        let calls = std::cell::Cell::new(0);
        let probe = |on| {
            calls.set(calls.get() + 1);
            on
        };
        auto_reason(|| probe(true), || probe(true), 9., false, Some(15));
        assert_eq!(calls.get(), 0, "low battery: nothing to look at");
        auto_reason(|| probe(true), || probe(true), 9., true, None);
        assert_eq!(calls.get(), 1, "a call is enough");
        auto_reason(|| probe(false), || probe(false), 0., true, None);
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn cleanup_parts() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mp-v2-browsers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in [
            r"Google\Chrome\User Data\Default\Cache\Cache_Data",
            r"Google\Chrome\User Data\Profile 1\GPUCache",
            r"Mozilla\Firefox\Profiles\ab.default\cache2",
            r"Microsoft\Edge\User Data\Default\Bookmarks",
        ] {
            std::fs::create_dir_all(root.join(d))?;
        }
        let d = browser_cache_dirs(&root);
        assert_eq!(d.len(), 3, "{d:?}");
        assert!(d.iter().all(|p| !p.ends_with("Bookmarks")));
        std::fs::remove_dir_all(&root)?;
        // $I v2: version, size, FILETIME.
        let mut i = vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let ft: u64 = (1_700_000_000_000 + 11_644_473_600_000) * 10_000;
        i.extend(ft.to_le_bytes());
        assert_eq!(recycled_at(&i), Some(1_700_000_000_000));
        assert_eq!(recycled_at(&[9; 24]), None);
        assert!(is_installer("Setup.EXE") && is_installer("x.msi") && !is_installer("a.zip"));
        let mut log = String::new();
        for k in 0..15 {
            log = freed_add(&log, k, k * 10);
        }
        let v = freed_parse(&log);
        assert_eq!((v.len(), v[0], v[11]), (12, (3, 30), (14, 140)));
        Ok(())
    }

    #[test]
    fn notes_pin_check_search_and_remind() {
        let pad = " ".repeat(18);
        let file = format!(
            "2026-12-19 09:00  buy milk\r\n{pad}and eggs\r\n2026-12-19 10:00  [ ] call the bank\r\nfree text\r\n2026-12-19 11:00  [pin] wifi code here\r\n"
        );
        let n = parse_notes(&file);
        assert_eq!(n.len(), 3);
        assert_eq!(n[0].text, "buy milk\nand eggs");
        assert_eq!(
            (n[1].check, n[1].text.as_str()),
            (Some(false), "call the bank\nfree text")
        );
        assert!(n[2].pinned && n[2].text == "wifi code here");
        let shown: Vec<usize> = notes_shown(&n, "").iter().map(|x| x.line).collect();
        assert_eq!(shown, vec![4, 2, 0], "pinned, then newest");
        assert_eq!(notes_shown(&n, "MILK eggs").len(), 1);
        assert!(notes_shown(&n, "nothing").is_empty());
        let ticked = note_flip(&file, 2, false).unwrap_or_default();
        assert!(ticked.contains("10:00  [x] call the bank"));
        let pinned = note_flip(&ticked, 2, true).unwrap_or_default();
        assert!(pinned.contains("10:00  [pin] [x] call the bank"));
        assert!(note_flip(&pinned, 2, true).is_some_and(|f| f.contains("10:00  [x] call")));
        assert_eq!(note_flip(&file, 0, false), None, "not a checklist item");
        assert_eq!(note_flip(&file, 1, true), None, "not a note's first line");
        assert!(note_flip(&file, 0, true).is_some_and(|f| f.contains("and eggs")));
        // Dates and reminders.
        let m = civil_minutes("2026-12-31 23:50").unwrap_or(0);
        assert_eq!(civil_text(m + 20), "2027-01-01 00:10");
        assert_eq!(
            civil_text(civil_minutes("2024-02-28 12:00").unwrap_or(0) + 1440),
            "2024-02-29 12:00"
        );
        assert_eq!(
            reminder("2026-12-19 14:05", "Remind me in 20 min to stretch").as_deref(),
            Some("2026-12-19 14:25")
        );
        assert_eq!(
            reminder("2026-12-19 23:30", "remind in 2 h").as_deref(),
            Some("2026-12-20 01:30")
        );
        assert_eq!(
            reminder("2026-12-19 20:00", "remind me at 18:30 gym").as_deref(),
            Some("2026-12-20 18:30"),
            "a time already past is tomorrow"
        );
        assert_eq!(
            reminder("2026-12-19 20:00", "meeting at 18:30"),
            None,
            "no remind word"
        );
        assert_eq!(reminder("2026-12-19 20:00", "remind at 25:00"), None);
    }

    #[test]
    fn snippets_palette() {
        let text = format!(
            "{SNIPPETS_HEADER};addr = 12 Example St\n[Work]\n;sig = Thanks,\\nMe\n;mtg = Meeting {{date}} {{time}}\n; bad = no\n"
        );
        let s = parse_snippets(&text);
        assert_eq!(s.len(), 3, "header examples stay commented out");
        assert_eq!((s[0].folder.as_str(), s[1].folder.as_str()), ("", "Work"));
        assert_eq!(s[1].text, "Thanks,\nMe");
        assert!(fuzzy("sg", "sig").is_some() && fuzzy("xyz", "sig").is_none());
        assert!(fuzzy("sig", ";sig Thanks").unwrap_or(0) > fuzzy("sig", "s i g").unwrap_or(0));
        assert_eq!(palette(&s, "", &[";mtg".into()])[0], 2, "recent first");
        assert_eq!(palette(&s, "work sig", &[])[0], 1);
        assert_eq!(palette(&s, "qqq", &[]), Vec::<usize>::new());
        assert_eq!(
            expand(&s[2].text, "19 Dec", "14:05", ""),
            "Meeting 19 Dec 14:05"
        );
        assert_eq!(expand("{clipboard}!", "", "", "hi"), "hi!");
        let r = recent_add(&recent_add("", ";a"), ";b");
        assert_eq!(recent_add(&r, ";a"), ";a|;b");
    }

    #[test]
    fn alerts_quiet_log_health() {
        assert!(quiet_now("22-7", 23 * 60) && quiet_now("22-7", 60) && !quiet_now("22-7", 7 * 60));
        assert!(quiet_now("0-8", 0) && !quiet_now("0-8", 8 * 60));
        assert!(!quiet_now("", 0) && !quiet_now("7-7", 7 * 60));
        let mut log = String::new();
        for i in 0..25 {
            log = log_add(&log, i, &format!("Alert\n{i}"));
        }
        let v = log_parse(&log);
        assert_eq!((v.len(), v[19].clone()), (20, (24, "Alert24".into())));
        assert!(health_dropped(Some(81), 79) && !health_dropped(Some(79), 78));
        assert!(!health_dropped(None, 50));
    }

    #[test]
    fn refresh_rules() {
        let p = |hz| Panel {
            device: String::new(),
            hz,
            rates: vec![60, 120, 240],
        };
        assert_eq!(want_hz(&p(240), false, false, None, 0), Some(60));
        assert_eq!(want_hz(&p(60), true, false, None, 0), Some(240));
        assert_eq!(
            want_hz(&p(60), false, true, None, 0),
            Some(240),
            "games keep high"
        );
        assert_eq!(want_hz(&p(240), false, false, Some(0), 0), None, "max rule");
        assert_eq!(want_hz(&p(240), true, false, Some(120), 0), Some(120));
        assert_eq!(want_hz(&p(60), false, false, None, 0), None);
        // A game's own rate wins, unless the screen does not have it.
        assert_eq!(want_hz(&p(240), true, true, Some(0), 120), Some(120));
        assert_eq!(want_hz(&p(60), true, true, None, 144), Some(240));
        // It is set once, and what was there before comes back.
        let kept = |before, own| Some((String::new(), before, own));
        assert_eq!(game_hz(&p(240), 120, None), (Some(120), kept(240, 120)));
        let back = kept(240, 120);
        assert_eq!(game_hz(&p(120), 120, back.clone()), (None, back.clone()));
        assert_eq!(
            game_hz(&p(120), 60, back.clone()),
            (Some(60), kept(240, 60))
        );
        assert_eq!(game_hz(&p(120), 0, back.clone()), (Some(240), None));
        assert_eq!(game_hz(&p(60), 0, back), (None, None), "his own pick stays");
        assert_eq!(game_hz(&p(240), 144, None), (None, None), "not offered");
        let other = Some(("other".to_owned(), 60, 240));
        assert_eq!(game_hz(&p(240), 0, other), (None, None), "another screen");
        assert_eq!(
            game_back(r"240|120|\\.\D|1"),
            Some((r"\\.\D|1".into(), 240, 120))
        );
        assert_eq!(game_back("junk"), None);
        let r = rules_parse("Chrome=0;bad;vlc=60");
        assert_eq!(rules_text(&r), "chrome=0;vlc=60");
        assert_eq!(rule_next(rule_next(rule_next(None))), None);
    }

    #[test]
    fn bluetooth_low_and_history() {
        let mut w = BtLow::default();
        let l = |p| vec![("Buds".to_owned(), p)];
        assert_eq!(w.check(&l(25)), vec![]);
        assert_eq!(w.check(&l(20)), l(20));
        assert_eq!(w.check(&l(15)), vec![], "once");
        w.check(&l(40));
        assert_eq!(w.check(&l(19)), l(19), "again after a charge");
        let mut h = BTreeMap::new();
        for i in 0..40 {
            bt_hist_add(&mut h, &l(i));
        }
        assert_eq!((h["Buds"].len(), h["Buds"][0]), (36, 4));
    }

    #[test]
    fn apps_merge_sort_tree() {
        use crate::stats::{Apps, Hog};
        let hog = |n: &str, cpu: f64, bytes: u64| Hog {
            name: n.into(),
            label: n.into(),
            cpu,
            bytes,
            closable: true,
            ..Hog::default()
        };
        let a = Apps {
            cpu_total: 30.,
            cpu: vec![hog("chrome", 20., 0), hog("code", 5., 0)],
            memory: vec![hog("chrome", 0., 3 << 30), hog("slack", 0., 1 << 30)],
            gpu: Some(vec![hog("code", 0., 200 << 20)]),
            ..Apps::default()
        };
        let mut v = merge_apps(&a);
        assert_eq!(v.len(), 3);
        sort_apps(&mut v, false);
        assert_eq!(v[0].name, "chrome");
        sort_apps(&mut v, true);
        assert_eq!(v[0].name, "code", "the RTX costs the most");
        // Busy but not among the biggest: its memory comes from the processor list.
        let small = Apps {
            cpu: vec![hog("sync", 0.4, 166 << 20)],
            memory: vec![hog("big", 0., 300 << 20)],
            ..Apps::default()
        };
        let small = merge_apps(&small);
        let sync = small.iter().find(|u| u.name == "sync");
        assert_eq!(sync.map(|u| u.mem), Some(166 << 20));
        let procs = [(2, 1), (3, 2), (4, 9), (5, 1)];
        assert_eq!(tree(&procs, 1, |p| Some(u64::from(p))), vec![3, 5, 2, 1]);
        // Windows reuses numbers: 2 is older than the 1 running now, so 1 never started it.
        let started = |p| {
            Some(match p {
                2 | 3 => 5,
                _ => 10,
            })
        };
        assert_eq!(tree(&procs, 1, started), vec![5, 1]);
        // A start time that can't be read proves nothing.
        assert_eq!(tree(&procs, 1, |_| None), vec![1]);
    }

    #[test]
    fn only_the_app_that_passes_another_gets_a_new_row() {
        // ("|" stands for the row between the two parts.)
        let list = |s: &str| {
            let mut under = false;
            let names = s.split(' ').filter_map(|n| {
                under |= n == "|";
                (n != "|").then(|| (n.to_owned(), under))
            });
            names.collect::<Vec<_>>()
        };
        let passes = |a: &str, b: &str| passing(&list(a), &list(b));
        assert_eq!(passes("a b c", "a b c").len(), 0);
        assert_eq!(passes("a b c", "b a c").len(), 1);
        assert_eq!(passes("a b c d", "d a b c"), ["d"]);
        assert_eq!(passes("a b c", "x a c").len(), 0, "one new, one gone");
        assert_eq!(passes("a b | c", "a | b c"), ["b"], "over the row between");
        assert_eq!(passing(&[], &list("a b")).len(), 0);
    }

    #[test]
    fn wifi_steps_and_drop() {
        let r = [Some(true), Some(true), Some(false), None, None];
        assert_eq!(first_broken(&r), Some(Net::Router));
        assert_eq!(first_broken(&[Some(true); 5]), None);
        let mut w = NetWatch::default();
        assert!(!w.check(true, false, 0));
        assert!(w.check(true, false, 30_000));
        assert!(
            !w.check(true, false, 60_000) && !w.check(true, false, 90_000),
            "10 min apart"
        );
        assert!(
            !w.check(false, false, 20 * MIN),
            "not joined: nothing to fix"
        );
        let mut s = Vec::new();
        for i in 0..50 {
            signal_add(&mut s, i);
        }
        assert_eq!((s.len(), s[0]), (40, 10));
    }

    #[test]
    fn hotkeys_and_layouts() {
        assert_eq!(hotkey_text(3, 0x4E), "Ctrl+Alt+N");
        assert_eq!(hotkey_text(10, 0x73), "Ctrl+Win+F4");
        for (h, _, _, d) in HOTKEYS {
            let (m, k) = super::super::parse_hotkey(d).unwrap_or((0, 0));
            assert_eq!(hotkey_text(m, k), d);
            assert_eq!(Hotkey::from_id(h.id()), Some(h));
        }
        assert_eq!(Hotkey::Note.id(), 0x4003, "V1's ids");
        assert!(hotkey_ok(3, 0x41) && !hotkey_ok(4, 0x41) && !hotkey_ok(3, 0x20));
        let list = vec![
            (Hotkey::Note, "Ctrl+Alt+N".to_owned()),
            (Hotkey::Pin, "ctrl+alt+n".to_owned()),
            (Hotkey::Search, "Win+L".to_owned()),
            (Hotkey::Palette, "Ctrl+Alt+V".to_owned()),
        ];
        assert_eq!(
            hotkey_clash(&list),
            vec![Hotkey::Note, Hotkey::Pin, Hotkey::Search]
        );
        assert_eq!(place([0, 0, 1920, 1040], LAYOUTS[1].1), [960, 0, 960, 1040]);
        assert_eq!(place([100, 0, 1100, 900], LAYOUTS[3].1), [767, 0, 333, 900]);
    }
}

#[test]
fn one_day_is_not_days() {
    assert_eq!(ago_text(DAY * 3 / 2, 0), "1 day ago");
    assert_eq!(ago_text(DAY * 2, 0), "2 days ago");
}
#[test]
fn a_note_is_deleted_whole_and_only_the_one_asked_about() {
    let file = "2026-12-20 10:00  one\r\n  more of one\r\n2026-12-21 11:00  [ ] two\r\n";
    assert_eq!(
        note_delete(file, 0, "2026-12-20 10:00").as_deref(),
        Some("2026-12-21 11:00  [ ] two\r\n")
    );
    assert_eq!(
        note_delete(file, 2, "2026-12-21 11:00").as_deref(),
        Some("2026-12-20 10:00  one\r\n  more of one\r\n")
    );
    // The file changed since the question: nothing is deleted.
    assert_eq!(note_delete(file, 0, "2026-12-21 11:00"), None);
    assert_eq!(note_delete(file, 1, "2026-12-20 10:00"), None);
}
