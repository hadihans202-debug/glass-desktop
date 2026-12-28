//! Library state and every `games_*` rule. Pure: no Windows calls, no logging of titles or paths.
use glass_core::{decode, encode};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

/// One game as the window shows it. Store data plus what V2 remembers about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Title {
    pub key: String,
    pub name: String,
    /// Launch URL or program path.
    pub location: String,
    /// Install folder; lets play time and plans be watched.
    pub folder: Option<String>,
    /// Declared by the store. For display only, never bypass its launcher.
    pub executable: Option<String>,
    /// Local portrait cover file, if any.
    pub cover: Option<String>,
    pub minutes: u32,
    pub week: u32,
    /// Unix seconds.
    pub last: u64,
    pub fav: bool,
    pub hidden: bool,
}
impl From<games::Game> for Title {
    fn from(g: games::Game) -> Self {
        Self {
            key: g.key,
            name: g.name,
            location: g.location,
            cover: g.cover,
            ..Default::default()
        }
    }
}
impl Title {
    pub fn is_manual(&self) -> bool {
        self.key.starts_with("manual:")
    }
    pub fn set_store_exe(&mut self, folder: &Path, relative: &str) {
        let path = Path::new(relative);
        if ends_exe(relative)
            && !relative.contains(':')
            && path.components().all(|c| {
                matches!(
                    c,
                    std::path::Component::Normal(_) | std::path::Component::CurDir
                )
            })
        {
            self.executable = Some(folder.join(path).to_string_lossy().replace('/', "\\"));
        }
    }
    /// Source, launch file and its path. Never include parameters or a link query.
    pub fn launch_info(&self) -> (&'static str, &str, &str) {
        let source = if self.key.starts_with("steam:") {
            "Steam"
        } else if self.key.starts_with("epic:") {
            "Epic Games"
        } else if self.key.starts_with("xbox:") {
            "Xbox"
        } else if self.is_found() {
            "Found in folder"
        } else if self.location.contains("://") {
            "Launcher link"
        } else if self.location.to_ascii_lowercase().ends_with(".lnk")
            || self.location.to_ascii_lowercase().ends_with(".url")
        {
            "Shortcut"
        } else {
            "Added manually"
        };
        let file = if self.program() || source == "Shortcut" {
            Some(self.location.as_str())
        } else {
            self.executable.as_deref()
        };
        if let Some(file) = file {
            let name = Path::new(file)
                .file_name()
                .and_then(|v| v.to_str())
                .unwrap_or(file);
            (source, name, file)
        } else {
            (
                source,
                "Chosen by launcher",
                self.folder.as_deref().unwrap_or("Folder unavailable"),
            )
        }
    }
    /// Found in a folder: `location` is its program.
    pub fn is_found(&self) -> bool {
        self.key.starts_with("found:")
    }
    fn program(&self) -> bool {
        (self.is_manual() || self.is_found())
            && !self.location.contains("://")
            && ends_exe(&self.location)
    }
    /// A program's own folder (games added by hand and loose builds): its working directory,
    /// and where its launcher stub starts the real game.
    pub fn program_folder(&self) -> Option<String> {
        if !self.program() {
            return None;
        }
        Path::new(&self.location)
            .parent()
            .map(|d| d.to_string_lossy().into_owned())
            .filter(|d| !d.is_empty())
    }
    /// V1: launch options reach Steam games and programs; a shortcut or link carries its own.
    pub fn takes_options(&self) -> bool {
        self.key.starts_with("steam:") || self.program()
    }
    /// V1: Glass can see it running, so play time and a plan can be applied and given back.
    pub fn watchable(&self) -> bool {
        self.folder.is_some() || self.program()
    }
}
fn ends_exe(p: &str) -> bool {
    p.to_ascii_lowercase().ends_with(".exe")
}

/// What one game sets while it runs, on the charger or on battery. The default leaves all of it
/// as it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Side {
    /// A ModePicker slot.
    pub mode: Option<u8>,
    /// G-Helper's number, 0 Eco or 1 Standard; None: the one that pairs with the mode.
    pub gpu: Option<u8>,
    /// 0: leave.
    pub hz: u16,
    pub cap: Option<u32>,
    /// As `picker_link::GAME` sends it: 0 leave, 1 off, 2.. a pattern.
    pub lid: u16,
}
/// On the charger, on battery.
pub type Profile = [Side; 2];
/// The FPS caps on offer.
pub const CAPS: [u32; 5] = [30, 40, 60, 90, 120];
const SIDES: [&str; 2] = ["ac", "battery"];
impl Side {
    /// Fields 2.. of a `games_profile` row; what cannot be read is left alone.
    fn read(r: &[String]) -> Self {
        fn number<T: std::str::FromStr>(s: &str, ok: impl Fn(&T) -> bool) -> Option<T> {
            s.parse().ok().filter(|v| ok(v))
        }
        Self {
            mode: number(&r[0], |m| *m <= 4),
            gpu: number(&r[1], |g| *g <= 1),
            hz: number(&r[2], |h| (20..=1000).contains(h)).unwrap_or(0),
            cap: number(&r[3], |c| CAPS.contains(c)),
            lid: number(&r[4], |l| usize::from(*l) < LIDS).unwrap_or(0),
        }
    }
    fn row(&self, game: &str, side: &str) -> Vec<String> {
        let or = |v: Option<u32>| v.map(|v| v.to_string()).unwrap_or_default();
        vec![
            game.into(),
            side.into(),
            or(self.mode.map(u32::from)),
            or(self.gpu.map(u32::from)),
            or((self.hz > 0).then_some(self.hz.into())),
            or(self.cap),
            or((self.lid > 0).then_some(self.lid.into())),
        ]
    }
    /// "Turbo · Eco · 120 Hz · cap 90 · lid Flow"
    pub fn words(&self, plans: &[(u8, String)]) -> String {
        let mut v = vec![];
        if let Some(m) = self.mode {
            let name = plans.iter().find(|p| p.0 == m);
            v.push(name.map_or("A mode not set up now".into(), |p| p.1.clone()));
        }
        v.extend(self.gpu.map(|g| ["Eco", "Standard"][usize::from(g)].into()));
        v.extend((self.hz > 0).then(|| format!("{} Hz", self.hz)));
        v.extend(self.cap.map(|c| format!("cap {c}")));
        v.extend((self.lid > 0).then(|| match self.lid {
            1 => "lid off".into(),
            n => format!("lid {}", lid_name(n)),
        }));
        if v.is_empty() {
            "Nothing changes".into()
        } else {
            v.join(" \u{b7} ")
        }
    }
}
/// How many lid light choices there are: leave, off, and the patterns.
pub const LIDS: usize = glass_core::lid_look::NAMES.len() + 2;
pub fn lid_name(lid: u16) -> &'static str {
    match lid {
        0 => "Leave",
        1 => "Off",
        n => glass_core::lid_look::NAMES
            .get(usize::from(n) - 2)
            .copied()
            .unwrap_or("Leave"),
    }
}
/// An FPS cap Glass put in the driver's profile for this program: the one from before (None:
/// it had none) and ours.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CapBack {
    pub exe: String,
    pub old: Option<u32>,
    pub set: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sort {
    #[default]
    Recent,
    Name,
    Played,
}
impl Sort {
    pub const ALL: [Self; 3] = [Self::Recent, Self::Name, Self::Played];
    pub fn key(self) -> &'static str {
        match self {
            Self::Recent => "recent",
            Self::Name => "name",
            Self::Played => "played",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Name => "Name",
            Self::Played => "Play time",
        }
    }
    pub fn parse(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|v| v.key() == s)
            .unwrap_or_default()
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Filter {
    #[default]
    All,
    Favourites,
    Hidden,
}

/// `games_*` values. `File` writes V2's own settings; `Memory` serves fixtures and never writes.
pub struct Prefs {
    file: Option<glass_core::Settings>,
    values: BTreeMap<String, String>,
    /// Opened inside `update`, which already holds the write lock.
    guarded: bool,
}
/// The window and the session threads write the same file, each its own keys; one
/// read-modify-write at a time in this process, always from the file as it is now.
static WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// A fresh copy of V2's games settings for one change made from the file's current values.
pub fn update<T>(dir: &Path, f: impl FnOnce(&mut Prefs) -> io::Result<T>) -> io::Result<T> {
    let _held = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let mut p = Prefs::open(dir, Some(Path::new(glass_core::V1_SETTINGS)))?;
    p.guarded = true;
    f(&mut p)
}
fn ours(key: &str) -> bool {
    key.starts_with("games_")
}
impl Prefs {
    pub fn memory(values: &[(&str, &str)]) -> Self {
        Self {
            file: None,
            guarded: false,
            values: values
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
        }
    }
    /// V2's own file in `dir`. On first open it imports V1's `games_*` values read-only.
    pub fn open(dir: &Path, v1: Option<&Path>) -> io::Result<Self> {
        let v1 = v1.filter(|p| p.is_file());
        let file = glass_core::Settings::open_selected(dir, v1, ours)?;
        Ok(Self {
            values: file.selected(ours),
            file: Some(file),
            guarded: false,
        })
    }
    pub fn get(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }
    /// Memory changes only after the file accepted the value, so a failed write never shows as saved.
    pub fn set(&mut self, key: &str, value: &str) -> io::Result<()> {
        if !ours(key) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if self.get(key) == value.trim() {
            return Ok(());
        }
        if let Some(file) = &mut self.file {
            let _held = (!self.guarded).then(|| WRITES.lock().unwrap_or_else(|e| e.into_inner()));
            file.set(key, value)?;
        }
        self.values.insert(key.into(), value.trim().into());
        Ok(())
    }
    pub fn on(&self, key: &str) -> bool {
        matches!(self.get(key), "1" | "true" | "on")
    }
    pub fn set_of(&self, key: &str) -> BTreeSet<String> {
        self.get(key)
            .split('|')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }
    /// True when `item` is now in the set.
    pub fn flip(&mut self, key: &str, item: &str) -> io::Result<bool> {
        let mut set = self.set_of(key);
        let item = item.replace('|', "%7C");
        let on = set.insert(item.clone());
        if !on {
            set.remove(&item);
        }
        self.set(key, &set.into_iter().collect::<Vec<_>>().join("|"))?;
        Ok(on)
    }
    fn rows(&self, key: &str, fields: usize) -> Vec<Vec<String>> {
        decode(self.get(key), fields)
    }
    fn value_of(&self, key: &str, game: &str) -> Option<String> {
        self.rows(key, 2)
            .into_iter()
            .find(|r| r[0] == game)
            .map(|mut r| r.remove(1))
    }
    fn put(&mut self, key: &str, game: &str, value: Option<&str>) -> io::Result<()> {
        let mut rows = self.rows(key, 2);
        rows.retain(|r| r[0] != game);
        if let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) {
            rows.push(vec![game.into(), v.into()]);
        }
        self.set(key, &encode(&rows))
    }
    pub fn args(&self, game: &str) -> String {
        self.value_of("games_args", game).unwrap_or_default()
    }
    pub fn set_args(&mut self, game: &str, args: &str) -> io::Result<()> {
        self.put("games_args", game, Some(args))
    }
    /// "Per-game profiles". Off: nothing is applied, the choices stay.
    pub fn profiles_on(&self) -> bool {
        self.get("games_profiles") != "0"
    }
    /// What the game sets while it runs. A power mode chosen before there were profiles
    /// (`games_plan`) counts for both sides until a profile is saved.
    pub fn profile(&self, game: &str) -> Profile {
        let rows = self.rows("games_profile", 7);
        let of = |side: &str| {
            let row = rows.iter().find(|r| r[0] == game && r[1] == side);
            row.map(|r| Side::read(&r[2..]))
        };
        match SIDES.map(of) {
            [None, None] => {
                let mode = self.value_of("games_plan", game);
                let mode = mode.and_then(|v| v.parse().ok()).filter(|m| *m <= 4);
                [Side {
                    mode,
                    ..Side::default()
                }; 2]
            }
            sides => sides.map(Option::unwrap_or_default),
        }
    }
    pub fn set_profile(&mut self, game: &str, profile: &Profile) -> io::Result<()> {
        let mut rows = self.rows("games_profile", 7);
        rows.retain(|r| r[0] != game);
        rows.extend(
            (SIDES.iter().zip(profile))
                .filter(|(_, side)| **side != Side::default())
                .map(|(name, side)| side.row(game, name)),
        );
        self.set("games_profile", &encode(&rows))?;
        self.put("games_plan", game, None)
    }
    /// The program an FPS cap is for: the one seen running, else the one the library names.
    pub fn exe(&self, t: &Title) -> Option<String> {
        self.value_of("games_exe", &t.key)
            .or_else(|| Some(t.launch_info().1.to_owned()))
            .filter(|e| glass_sys::nvidia::valid_exe(e))
    }
    /// Remembers the program seen running, its file name only.
    pub fn learn_exe(&mut self, game: &str, path: &str) -> io::Result<()> {
        let name = path.rsplit('\\').next().unwrap_or_default();
        if glass_sys::nvidia::valid_exe(name) {
            self.put("games_exe", game, Some(name))?;
        }
        Ok(())
    }
    pub fn caps_back(&self) -> Vec<CapBack> {
        (self.rows("games_cap_back", 3).into_iter())
            .filter_map(|r| {
                Some(CapBack {
                    old: match r[1].as_str() {
                        "none" => None,
                        n => Some(n.parse().ok()?),
                    },
                    set: r[2].parse().ok()?,
                    exe: r[0].clone(),
                })
            })
            .collect()
    }
    /// Owes `exe` its own cap back, or (None) no longer.
    pub fn owe_cap(&mut self, exe: &str, back: Option<(Option<u32>, u32)>) -> io::Result<()> {
        let mut rows = self.rows("games_cap_back", 3);
        rows.retain(|r| !r[0].eq_ignore_ascii_case(exe));
        rows.extend(back.map(|(old, set)| {
            let old = old.map_or("none".into(), |o| o.to_string());
            vec![exe.into(), old, set.to_string()]
        }));
        self.set("games_cap_back", &encode(&rows))
    }
    /// The cover the owner chose; survives every rescan.
    pub fn cover(&self, game: &str) -> Option<String> {
        self.value_of("games_covers", game)
    }
    pub fn set_cover(&mut self, game: &str, file: Option<&str>) -> io::Result<()> {
        self.put("games_covers", game, file)
    }
    /// The banner the owner chose; empty (the default) means the automatic art.
    pub fn hero(&self, game: &str) -> Option<String> {
        self.value_of("games_heroes", game)
    }
    pub fn set_hero(&mut self, game: &str, file: Option<&str>) -> io::Result<()> {
        self.put("games_heroes", game, file)
    }
    pub fn sort(&self) -> Sort {
        Sort::parse(self.get("games_sort"))
    }
    /// Last start per game (unix seconds), newest 40 kept, V1's `key*seconds|…` form.
    pub fn played(&self) -> BTreeMap<String, u64> {
        self.get("games_last")
            .split('|')
            .filter_map(|p| {
                let (k, t) = p.rsplit_once('*')?;
                Some((k.to_owned(), t.parse().ok()?))
            })
            .collect()
    }
    pub fn mark_started(&mut self, game: &str, now: u64) -> io::Result<()> {
        let mut d = self.played();
        d.insert(game.replace('|', ""), now);
        let mut v: Vec<_> = d.into_iter().collect();
        v.sort_by_key(|e| std::cmp::Reverse(e.1));
        let text = v
            .iter()
            .take(40)
            .map(|(k, t)| format!("{k}*{t}"))
            .collect::<Vec<_>>()
            .join("|");
        self.set("games_last", &text)
    }
    /// One finished run: kept as a session (last 300) and added to the game's total.
    pub fn add_session(&mut self, game: &str, start: u64, minutes: u32) -> io::Result<()> {
        if minutes == 0 {
            return Ok(());
        }
        let mut sessions = self.rows("games_sessions", 3);
        sessions.push(vec![game.into(), start.to_string(), minutes.to_string()]);
        let skip = sessions.len().saturating_sub(300);
        self.set("games_sessions", &encode(&sessions[skip..]))?;
        let total = self
            .value_of("games_total", game)
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0)
            .saturating_add(minutes);
        self.put("games_total", game, Some(&total.to_string()))
    }
    /// When `game` ran: start (unix seconds) and minutes.
    pub fn sessions_of(&self, game: &str) -> Vec<(u64, u32)> {
        self.rows("games_sessions", 3)
            .into_iter()
            .filter(|r| r[0] == game)
            .filter_map(|r| Some((r[1].parse().ok()?, r[2].parse().ok()?)))
            .collect()
    }
    /// Minutes per game since `cutoff` and in total.
    pub fn tally(&self, cutoff: u64) -> (BTreeMap<String, u32>, BTreeMap<String, u32>) {
        let mut week = BTreeMap::new();
        for r in self.rows("games_sessions", 3) {
            if let (Ok(start), Ok(m)) = (r[1].parse::<u64>(), r[2].parse::<u32>())
                && start >= cutoff
            {
                *week.entry(r[0].clone()).or_default() += m;
            }
        }
        let total = self
            .rows("games_total", 2)
            .into_iter()
            .filter_map(|r| Some((r[0].clone(), r[1].parse().ok()?)))
            .collect();
        (week, total)
    }
    pub fn manual(&self) -> Vec<Title> {
        self.rows("games_manual", 3)
            .iter()
            .filter_map(|r| games::manual([&r[0], &r[1], &r[2]]))
            .map(Title::from)
            .collect()
    }
    /// Add or edit a game added by hand. A new path keeps the favourite mark and last start.
    pub fn save_manual(
        &mut self,
        old: Option<&str>,
        path: &str,
        name: &str,
        args: &str,
    ) -> io::Result<String> {
        let path = path.trim();
        let name = name.trim();
        let Some(game) = games::manual([path, name, ""]) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let mut rows = self.rows("games_manual", 3);
        rows.retain(|r| r[0] != path && Some(r[0].as_str()) != old);
        rows.push(vec![path.into(), name.into(), String::new()]);
        self.set("games_manual", &encode(&rows))?;
        if let Some(old) = old.filter(|o| *o != path)
            && let Some(from) = games::manual([old, "x", ""]).map(|g| g.key)
            // Only the letter case changed: the same game, nothing to move or forget.
            && from != game.key
        {
            if self.set_of("games_fav").contains(&from) {
                self.flip("games_fav", &game.key)?;
            }
            if let Some(t) = self.played().get(&from).copied() {
                self.mark_started(&game.key, t)?;
            }
            if let Some(f) = self.cover(&from) {
                self.set_cover(&game.key, Some(&f))?;
            }
            if let Some(f) = self.hero(&from) {
                self.set_hero(&game.key, Some(&f))?;
            }
            let profile = self.profile(&from);
            if profile != Profile::default() {
                self.set_profile(&game.key, &profile)?;
            }
            if self.set_of("games_hidden").contains(&from) {
                self.flip("games_hidden", &from)?;
                self.flip("games_hidden", &game.key)?;
            }
            self.forget(&from)?;
        }
        self.set_args(&game.key, args)?;
        Ok(game.key)
    }
    pub fn remove_manual(&mut self, key: &str) -> io::Result<()> {
        let mut rows = self.rows("games_manual", 3);
        rows.retain(|r| games::manual([&r[0], "x", ""]).is_none_or(|g| g.key != key));
        self.set("games_manual", &encode(&rows))?;
        self.forget(key)
    }
    /// Its launch options, profile, cover and banner choices and favourite mark go with it.
    fn forget(&mut self, key: &str) -> io::Result<()> {
        self.set_args(key, "")?;
        self.set_profile(key, &Profile::default())?;
        self.put("games_exe", key, None)?;
        self.set_cover(key, None)?;
        self.set_hero(key, None)?;
        if self.set_of("games_fav").contains(key) {
            self.flip("games_fav", key)?;
        }
        Ok(())
    }
}

/// Merge one scan with what the owner chose. A rescan never loses favourites, hidden marks,
/// cover choices, arguments or play time: they live in `Prefs`, keyed by game, not in the scan.
pub fn merge(scanned: Vec<Title>, prefs: &Prefs, now: u64) -> Vec<Title> {
    let (found, listed): (Vec<Title>, Vec<Title>) = scanned
        .into_iter()
        .chain(prefs.manual())
        .partition(Title::is_found);
    // V1: a loose build is not offered when a store or the owner already lists it.
    let inside = |f: &Title, g: &Title| {
        g.location.eq_ignore_ascii_case(&f.location)
            || g.folder.as_ref().is_some_and(|d| {
                let d = format!("{}\\", d.trim_end_matches('\\')).to_lowercase();
                f.location.to_lowercase().starts_with(&d)
            })
    };
    let found: Vec<Title> = found
        .into_iter()
        .filter(|f| !listed.iter().any(|g| inside(f, g)))
        .collect();
    let mut by_key: BTreeMap<String, Title> = BTreeMap::new();
    for t in listed.into_iter().chain(found) {
        // A store entry wins over the same game added again by hand; first copy of a duplicate wins.
        by_key.entry(t.key.clone()).or_insert(t);
    }
    let played = prefs.played();
    let (week, total) = prefs.tally(now.saturating_sub(7 * 86400));
    let (fav, hidden) = (prefs.set_of("games_fav"), prefs.set_of("games_hidden"));
    by_key
        .into_values()
        .map(|mut t| {
            if let Some(&last) = played.get(&t.key) {
                t.last = t.last.max(last);
            }
            t.week = week.get(&t.key).copied().unwrap_or(0);
            if let Some(&m) = total.get(&t.key) {
                t.minutes = t.minutes.max(m);
            }
            if let Some(c) = prefs.cover(&t.key) {
                t.cover = Some(c);
            }
            t.fav = fav.contains(&t.key);
            t.hidden = hidden.contains(&t.key);
            t
        })
        .collect()
}
pub fn sorted(mut titles: Vec<Title>, sort: Sort) -> Vec<Title> {
    let name = |a: &Title, b: &Title| a.name.to_lowercase().cmp(&b.name.to_lowercase());
    match sort {
        Sort::Name => titles.sort_by(name),
        Sort::Played => titles.sort_by(|a, b| {
            b.minutes
                .cmp(&a.minutes)
                .then(b.last.cmp(&a.last))
                .then_with(|| name(a, b))
        }),
        Sort::Recent => titles.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| name(a, b))),
    }
    titles
}
/// "Continue playing" (V1 `HeroGame` + "Recently played"): the three games played last, never a
/// hidden one; a game never played has no date (or Steam's 1970), so it is never listed.
pub fn recent(titles: &[Title]) -> Vec<&Title> {
    const Y2000: u64 = 946_684_800;
    let mut v: Vec<&Title> = titles
        .iter()
        .filter(|t| t.last > Y2000 && !t.hidden)
        .collect();
    v.sort_by_key(|t| std::cmp::Reverse(t.last));
    v.truncate(3);
    v
}
pub fn shown(titles: &[Title], filter: Filter, show_hidden: bool) -> Vec<&Title> {
    titles
        .iter()
        .filter(|t| match filter {
            Filter::All => show_hidden || !t.hidden,
            Filter::Favourites => t.fav && (show_hidden || !t.hidden),
            Filter::Hidden => t.hidden,
        })
        .collect()
}

/// What `Launch` hands to the shell: target and, for programs, separate arguments.
pub fn launch_target(t: &Title, args: &str) -> (String, Option<String>) {
    let args = args.trim();
    if let Some(id) = t.key.strip_prefix("steam:")
        && !args.is_empty()
    {
        return (
            format!("steam://run/{id}//{}/", encode_component(args)),
            None,
        );
    }
    let pass = (t.takes_options() && !args.is_empty()).then(|| args.to_owned());
    (t.location.clone(), pass)
}
fn encode_component(s: &str) -> String {
    // glass_core::encode escapes exactly Uri.EscapeDataString's reserved set for one field.
    encode(&[vec![s.to_owned()]])
}

/// Learn from play (V1 `Worth`): five minutes or more, not already listed, not a browser,
/// player or Windows program, not refused before.
pub fn worth(
    exe: &str,
    seconds: u64,
    known: bool,
    ignored: &BTreeSet<String>,
    windows: &str,
) -> bool {
    const NOT_A_GAME: [&str; 34] = [
        "chrome",
        "msedge",
        "firefox",
        "brave",
        "opera",
        "vivaldi",
        "iexplore",
        "vlc",
        "mpv",
        "potplayer",
        "potplayermini64",
        "wmplayer",
        "mpc-hc",
        "mpc-hc64",
        "explorer",
        "powerpnt",
        "mstsc",
        "obs64",
        "teams",
        "ms-teams",
        "zoom",
        "slack",
        "discord",
        "spotify",
        "code",
        "devenv",
        "notepad",
        "windowsterminal",
        "applicationframehost",
        "msedgewebview2",
        "claude",
        "sharex",
        "photos",
        "movies",
    ];
    let stem = Path::new(exe)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let lower = exe.to_lowercase();
    let windows = windows.trim_end_matches('\\').to_lowercase();
    !exe.is_empty()
        && !known
        && seconds >= 300
        && !NOT_A_GAME.contains(&stem.as_str())
        && (windows.is_empty() || !lower.starts_with(&format!("{windows}\\")))
        && games::manual([exe, "x", ""]).is_none_or(|g| !ignored.contains(&g.key))
}
pub fn guess_name(path: &str) -> String {
    if let Some((_, rest)) = path.split_once("://") {
        return rest.split(['/', '?']).next().unwrap_or_default().into();
    }
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// What a scan found, kept so the next open shows the right library in its first frame. What the
/// owner chose is not in it (`merge` adds that).
pub fn save_library(file: &Path, scanned: &[Title]) -> io::Result<()> {
    let rows: Vec<Vec<String>> = (scanned.iter())
        .map(|t| {
            let or = |v: &Option<String>| v.clone().unwrap_or_default();
            vec![
                t.key.clone(),
                t.name.clone(),
                t.location.clone(),
                or(&t.folder),
                or(&t.executable),
                or(&t.cover),
                t.minutes.to_string(),
                t.last.to_string(),
            ]
        })
        .collect();
    let text = encode(&rows);
    // Most opens find the same games.
    if std::fs::read_to_string(file).is_ok_and(|old| old == text) {
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::covers::save(file, text.as_bytes())
}
/// `save_library`'s list; none before the first scan.
pub fn load_library(file: &Path) -> Option<Vec<Title>> {
    let text = std::fs::read_to_string(file).ok()?;
    let some = |v: &String| (!v.is_empty()).then(|| v.clone());
    let rows = decode(&text, 8);
    Some(
        rows.iter()
            .map(|r| Title {
                key: r[0].clone(),
                name: r[1].clone(),
                location: r[2].clone(),
                folder: some(&r[3]),
                executable: some(&r[4]),
                cover: some(&r[5]),
                minutes: r[6].parse().unwrap_or(0),
                last: r[7].parse().unwrap_or(0),
                ..Title::default()
            })
            .collect(),
    )
}

/// The power mode slot now, and the GPU mode (G-Helper's numbers) if it can be read.
pub type Power = (u8, Option<u8>);
/// What a game changed and what was there before, so it can be given back.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Receipt {
    /// An ownership token: a newer launch replaces it.
    pub id: String,
    /// The mode from before, and the game's. The same: the game left the mode alone.
    pub back: u8,
    pub plan: u8,
    /// The GPU mode from before, and the game's (None: whichever paired with its mode). None:
    /// not known (an old receipt), it goes back as the mode pairs it.
    pub gpu: Option<(u8, Option<u8>)>,
}
/// One look at the power mode after a game quit (V1 `RestoreStep`).
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Mode unreadable for a moment, or a game is still on.
    Wait,
    /// Still as the game set it: switch to this mode with this GPU (None: as it pairs).
    Restore(u8, Option<u8>),
    /// Nothing left to give back, or the owner chose another mode meanwhile: leave it alone.
    Stop,
}
pub fn restore_step(now: Option<Power>, r: &Receipt, game_on: bool) -> Step {
    let Some((mode, gpu)) = now else {
        return Step::Wait;
    };
    // A GPU mode the owner chose himself meanwhile stays.
    let to = (r.gpu.zip(gpu)).map(|((back, set), n)| match set {
        Some(set) if n != set => n,
        _ => back,
    });
    let gpu_moves = to.is_some() && to != gpu;
    if mode != r.plan && (r.plan != r.back || !gpu_moves) {
        Step::Stop
    } else if game_on {
        Step::Wait
    } else if mode == r.plan && r.back != r.plan {
        Step::Restore(r.back, to.filter(|g| *g <= 1))
    } else if gpu_moves {
        Step::Restore(mode, to)
    } else {
        Step::Stop
    }
}
/// `games_restore`: one row `id,mode back,mode,gpu back,gpu`, so the way back outlives a
/// restart. (Before there were profiles it had only the first three.)
pub fn restore_text(r: &Receipt) -> String {
    let mut row = vec![r.id.clone(), r.back.to_string(), r.plan.to_string()];
    row.extend(
        match r.gpu {
            Some((back, set)) => [Some(back), set],
            None => [None; 2],
        }
        .map(|g| g.map(|g| g.to_string()).unwrap_or_default()),
    );
    encode(&[row])
}
pub fn parse_restore(text: &str) -> Option<Receipt> {
    let rows = [decode(text, 5), decode(text, 3)].concat();
    let [row] = rows.as_slice() else { return None };
    (!row[0].is_empty()).then_some(())?;
    // Only what can be given back: Ultimate needs a restart.
    let gpu = |i: usize| row.get(i)?.parse().ok().filter(|g: &u8| *g <= 1);
    Some(Receipt {
        id: row[0].clone(),
        back: row[1].parse().ok()?,
        plan: row[2].parse().ok()?,
        gpu: gpu(3).map(|back| (back, gpu(4))),
    })
}

pub fn duration(minutes: u32) -> String {
    match minutes {
        0 => "Not played yet".into(),
        1..60 => format!("{minutes} min played"),
        _ if minutes < 6000 => {
            let h = minutes as f32 / 60.;
            if h < 10. && !minutes.is_multiple_of(60) {
                format!("{h:.1} h played")
            } else {
                format!("{} h played", minutes / 60)
            }
        }
        _ => format!("{} h played", minutes / 60),
    }
}
pub fn ago(last: u64, now: u64) -> Option<String> {
    if last == 0 {
        return None;
    }
    let d = now.saturating_sub(last);
    Some(match d {
        0..3600 => "Just now".into(),
        3600..86400 => format!("{} h ago", d / 3600),
        86400..172800 => "Yesterday".into(),
        _ if d < 30 * 86400 => format!("{} days ago", d / 86400),
        _ => format!("{} mo ago", d / (30 * 86400)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn title(key: &str, name: &str) -> Title {
        Title {
            key: key.into(),
            name: name.into(),
            location: "steam://rungameid/1".into(),
            ..Default::default()
        }
    }
    #[test]
    fn rescan_keeps_overrides_and_drops_duplicates() {
        let mut p = Prefs::memory(&[]);
        p.flip("games_fav", "steam:7").expect("fav");
        p.flip("games_hidden", "epic:x").expect("hide");
        p.set_cover("steam:7", Some("chosen.png")).expect("cover");
        p.set_args("steam:7", "-novid").expect("args");
        p.add_session("steam:7", 1_000_000, 90).expect("session");
        assert_eq!(p.sessions_of("steam:7"), [(1_000_000, 90)]);
        assert!(p.sessions_of("steam:70").is_empty());
        p.save_manual(None, r"D:\Games\Fixture.exe", "Fixture", "")
            .expect("manual");
        let loose = |exe: &str| Title {
            key: format!("found:{exe}"),
            location: exe.into(),
            ..Default::default()
        };
        let scan = || {
            let mut seven = title("steam:7", "Seven");
            seven.folder = Some(r"E:\Steam\common\Seven".into());
            vec![
                seven,
                title("steam:7", "Dup"),
                title("epic:x", "X"),
                loose(r"e:\steam\common\seven\bin\seven.exe"), // inside a store game
                loose(r"D:\Games\Fixture.exe"),                // added by hand already
                loose(r"D:\Games\Loose\Loose.exe"),
            ]
        };
        let first = merge(scan(), &p, 1_000_100);
        let second = merge(scan(), &p, 1_000_100);
        assert_eq!(first, second);
        assert_eq!(first.len(), 4);
        assert_eq!(first.iter().filter(|t| t.is_found()).count(), 1);
        let seven = first.iter().find(|t| t.key == "steam:7").expect("seven");
        assert!(seven.fav && seven.cover.as_deref() == Some("chosen.png"));
        assert_eq!(
            (seven.minutes, seven.week, seven.name.as_str()),
            (90, 90, "Seven")
        );
        assert!(first.iter().any(|t| t.key == "epic:x" && t.hidden));
        assert!(first.iter().any(|t| t.is_manual() && t.name == "Fixture"));
        assert_eq!(p.args("steam:7"), "-novid");
        assert_eq!(shown(&first, Filter::All, false).len(), 3);
        assert_eq!(shown(&first, Filter::Hidden, false).len(), 1);
    }
    #[test]
    fn sorting() {
        let mut a = title("a", "beta");
        a.last = 5;
        a.minutes = 1;
        let mut b = title("b", "Alpha");
        b.minutes = 9;
        let names = |v: Vec<Title>| v.into_iter().map(|t| t.key).collect::<String>();
        assert_eq!(
            names(sorted(vec![a.clone(), b.clone()], Sort::Recent)),
            "ab"
        );
        assert_eq!(names(sorted(vec![a.clone(), b.clone()], Sort::Name)), "ba");
        assert_eq!(names(sorted(vec![a, b], Sort::Played)), "ba");
        assert_eq!(Sort::parse("bogus"), Sort::Recent);
    }
    #[test]
    fn manual_edit_moves_marks() {
        let mut p = Prefs::memory(&[]);
        let k = p.save_manual(None, r"C:\A.exe", "A", "-x").expect("add");
        p.flip("games_fav", &k).expect("fav");
        p.mark_started(&k, 50).expect("start");
        let k2 = p
            .save_manual(Some(r"C:\A.exe"), r"C:\B.exe", "B", "")
            .expect("edit");
        assert!(p.set_of("games_fav").contains(&k2) && !p.set_of("games_fav").contains(&k));
        assert_eq!(p.played().get(&k2), Some(&50));
        assert_eq!(p.args(&k), "");
        assert_eq!(p.manual().len(), 1);
        p.remove_manual(&k2).expect("remove");
        assert!(p.manual().is_empty() && p.set_of("games_fav").is_empty());
        assert!(p.save_manual(None, " ", "A", "").is_err());
    }
    #[test]
    fn launch_info_keeps_store_and_program_separate() {
        let mut g = title("manual:game", "Game");
        g.location = r"C:\My Games\游戏\Start.EXE".into();
        assert_eq!(
            g.launch_info(),
            ("Added manually", "Start.EXE", g.location.as_str())
        );
        g.location = r"C:\Games\Start.lnk".into();
        assert_eq!(g.launch_info().0, "Shortcut");
        g.location = "steam://rungameid/42?private".into();
        g.key = "steam:42".into();
        g.folder = Some(r"C:\Game".into());
        assert_eq!(g.launch_info(), ("Steam", "Chosen by launcher", r"C:\Game"));
        g.key = "epic:abc".into();
        g.set_store_exe(Path::new(r"C:\Game"), "../unrelated.exe");
        assert!(g.executable.is_none());
        g.set_store_exe(Path::new(r"C:\Game"), "Bin/start.exe");
        assert_eq!(
            g.launch_info(),
            ("Epic Games", "start.exe", r"C:\Game\Bin\start.exe")
        );
        assert_eq!(launch_target(&g, "").0, g.location);
    }
    #[test]
    fn launch_and_learn_rules() {
        let steam = title("steam:7", "S");
        assert_eq!(launch_target(&steam, "-a b").0, "steam://run/7//-a%20b/");
        assert_eq!(launch_target(&steam, " ").0, "steam://rungameid/1");
        let mut exe = title("manual:c:\\g.exe", "G");
        exe.location = r"C:\g.exe".into();
        assert_eq!(launch_target(&exe, "-w").1.as_deref(), Some("-w"));
        let mut link = exe.clone();
        link.location = "https://example.invalid/play".into();
        assert_eq!(launch_target(&link, "-w").1, None);
        let none = BTreeSet::new();
        let win = r"C:\Windows";
        assert!(worth(r"D:\Indie\Game.exe", 300, false, &none, win));
        assert!(!worth(r"D:\Indie\Game.exe", 299, false, &none, win));
        assert!(!worth(r"D:\Indie\Game.exe", 900, true, &none, win));
        assert!(!worth(r"C:\Apps\chrome.exe", 900, false, &none, win));
        assert!(!worth(r"C:\Windows\System32\x.exe", 900, false, &none, win));
        let ignored = BTreeSet::from(["manual:d:\\indie\\game.exe".to_owned()]);
        assert!(!worth(r"D:\Indie\Game.exe", 900, false, &ignored, win));
        assert_eq!(guess_name(r"C:\g\Hades II.exe"), "Hades II");
        assert_eq!(guess_name("https://store.example/x"), "store.example");
    }
    #[test]
    fn plan_restore_rule() {
        let receipt = |back, plan, gpu| Receipt {
            id: "steam:7".into(),
            back,
            plan,
            gpu,
        };
        // The mode comes back only when it is still the game's and no game is on.
        let r = receipt(2, 0, None);
        let at = |mode| Some((mode, Some(1)));
        assert_eq!(restore_step(at(0), &r, false), Step::Restore(2, None));
        assert_eq!(restore_step(at(0), &r, true), Step::Wait);
        assert_eq!(restore_step(None, &r, false), Step::Wait);
        assert_eq!(restore_step(at(2), &r, false), Step::Stop);
        // The GPU goes back with it, in the same request; one he chose himself stays.
        for set in [Some(1), None] {
            let r = receipt(2, 1, Some((0, set)));
            assert_eq!(restore_step(at(1), &r, false), Step::Restore(2, Some(0)));
        }
        let r = receipt(2, 1, Some((1, Some(1))));
        assert_eq!(restore_step(at(1), &r, false), Step::Restore(2, Some(1)));
        let himself = Some((1, Some(0)));
        assert_eq!(restore_step(himself, &r, false), Step::Restore(2, Some(0)));
        // Only the GPU was the game's: it goes back beside whatever mode is on.
        let r = receipt(2, 2, Some((0, Some(1))));
        assert_eq!(restore_step(at(2), &r, true), Step::Wait);
        assert_eq!(restore_step(at(2), &r, false), Step::Restore(2, Some(0)));
        assert_eq!(restore_step(at(4), &r, false), Step::Restore(4, Some(0)));
        let himself = Some((2, Some(0)));
        assert_eq!(restore_step(himself, &r, false), Step::Stop);
        // Nothing to give back (only a cap or a rate): it still waits for the game.
        let r = receipt(2, 2, Some((1, Some(1))));
        assert_eq!(restore_step(at(2), &r, true), Step::Wait);
        assert_eq!(restore_step(at(2), &r, false), Step::Stop);
        for r in [None, Some((0, Some(1))), Some((0, None))].map(|gpu| receipt(2, 1, gpu)) {
            assert_eq!(parse_restore(&restore_text(&r)), Some(r));
        }
        // One written before there were profiles.
        assert_eq!(parse_restore("steam%3A7,2,0"), Some(receipt(2, 0, None)));
        assert_eq!(parse_restore(""), None);
        assert_eq!(parse_restore("a,1,x"), None);
        assert_eq!(parse_restore("a,1,2,2,1").map(|r| r.gpu), Some(None));
    }
    #[test]
    fn profiles_round_trip_take_over_the_old_plan_and_refuse_junk() -> io::Result<()> {
        let mut p = Prefs::memory(&[("games_plan", "a,1|b,2|c,9")]);
        let mode = |mode| Side {
            mode,
            ..Side::default()
        };
        assert_eq!(
            p.profile("a"),
            [mode(Some(1)); 2],
            "the old plan, both sides"
        );
        assert_eq!(p.profile("c"), Profile::default());
        assert_eq!(p.profile("d"), Profile::default());
        let full = Side {
            mode: Some(1),
            gpu: Some(0),
            hz: 120,
            cap: Some(90),
            lid: 7,
        };
        p.set_profile("a", &[full, Side::default()])?;
        assert_eq!(p.profile("a"), [full, Side::default()]);
        assert_eq!(p.get("games_plan"), "b,2|c,9", "only the saved game's goes");
        p.set_profile("b", &Profile::default())?;
        assert_eq!(
            p.profile("b"),
            Profile::default(),
            "cleared, not the old one"
        );
        p.set_profile("a", &Profile::default())?;
        assert_eq!(p.get("games_profile"), "");
        let junk = Prefs::memory(&[(
            "games_profile",
            "a,ac,9,2,5,61,99|a,battery,x,,-1,,|b,ac,1,1",
        )]);
        assert_eq!(junk.profile("a"), Profile::default());
        assert_eq!(junk.profile("b"), Profile::default());
        // A moved or removed game takes its profile along, or with it.
        let k = p.save_manual(None, r"C:\A.exe", "A", "")?;
        p.set_profile(&k, &[full; 2])?;
        let k2 = p.save_manual(Some(r"C:\A.exe"), r"C:\B.exe", "A", "")?;
        assert_eq!(p.profile(&k2), [full; 2]);
        p.learn_exe(&k2, r"C:\bin\real.exe")?;
        p.remove_manual(&k2)?;
        assert_eq!((p.get("games_profile"), p.get("games_exe")), ("", ""));
        assert!(p.profiles_on());
        let plans = [(1, "Turbo".to_owned())];
        assert_eq!(
            full.words(&plans),
            "Turbo \u{b7} Eco \u{b7} 120 Hz \u{b7} cap 90 \u{b7} lid Flow"
        );
        assert_eq!(Side::default().words(&plans), "Nothing changes");
        Ok(())
    }
    #[test]
    fn the_program_seen_running_wins_and_only_its_name_is_kept() -> io::Result<()> {
        let mut p = Prefs::memory(&[]);
        let steam = title("steam:7", "S");
        assert_eq!(p.exe(&steam), None, "not known before the first run");
        p.learn_exe("steam:7", r"E:\Steam\common\S\Win64\S-Shipping.exe")?;
        assert_eq!(p.exe(&steam).as_deref(), Some("S-Shipping.exe"));
        assert!(!p.get("games_exe").contains("common"));
        p.learn_exe("steam:7", r"E:\x\bad;name.exe")?;
        assert_eq!(p.exe(&steam).as_deref(), Some("S-Shipping.exe"));
        let mut own = title("manual:x", "X");
        own.location = r"C:\Games\X.exe".into();
        assert_eq!(p.exe(&own).as_deref(), Some("X.exe"));
        own.location = r"C:\Games\X.lnk".into();
        assert_eq!(p.exe(&own), None);
        Ok(())
    }
    #[test]
    fn file_write_imports_v1_once_and_keeps_unknown_keys() {
        let dir = std::env::temp_dir().join(format!("p7-games-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let v1 = dir.join("v1.txt");
        std::fs::write(&v1, "games_sort=name\nother=1\ngames_fav=steam:1\n").expect("v1");
        let v2 = dir.join("v2");
        let mut p = Prefs::open(&v2, Some(&v1)).expect("open");
        assert_eq!(p.sort(), Sort::Name);
        p.set("games_sort", "played").expect("set");
        assert!(p.set("other", "2").is_err());
        let text = std::fs::read_to_string(v2.join("glass-v2-settings.txt")).expect("read");
        assert!(text.contains("games_sort=played") && !text.contains("other="));
        assert_eq!(
            std::fs::read_to_string(&v1).expect("v1"),
            "games_sort=name\nother=1\ngames_fav=steam:1\n"
        );
        std::fs::write(&v1, "games_sort=recent\n").expect("v1");
        assert_eq!(
            Prefs::open(&v2, Some(&v1)).expect("reopen").sort(),
            Sort::Played
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn sessions_and_text() {
        let mut p = Prefs::memory(&[]);
        for i in 0..305 {
            p.add_session("k", i, 1).expect("s");
        }
        let (week, total) = p.tally(200);
        assert_eq!((week["k"], total["k"]), (105, 305));
        assert_eq!(decode(p.get("games_sessions"), 3).len(), 300);
        assert_eq!(duration(90), "1.5 h played");
        assert_eq!(duration(45), "45 min played");
        assert_eq!(ago(0, 9), None);
        assert_eq!(ago(100, 100 + 3 * 86400).as_deref(), Some("3 days ago"));
    }
}
#[test]
fn continue_playing() {
    let t = |key: &str, last: u64, hidden: bool| Title {
        key: key.into(),
        last,
        hidden,
        ..Default::default()
    };
    let all = [
        t("a", 2_000_000_000, false),
        t("b", 0, false),
        t("c", 1_900_000_000, true),
        t("d", 1_800_000_000, false),
        t("e", 1_700_000_000, false),
        t("f", 1_600_000_000, false),
        t("g", 86_400, false),
    ];
    let keys: Vec<&str> = recent(&all).iter().map(|t| t.key.as_str()).collect();
    assert_eq!(keys, ["a", "d", "e"]);
    assert!(recent(&all[1..3]).is_empty());
}

#[test]
fn hero_choice_is_forgotten_with_the_game() -> io::Result<()> {
    let mut p = Prefs::memory(&[]);
    let key = p.save_manual(None, r"D:\x\x.exe", "X", "")?;
    assert_eq!(p.hero(&key), None);
    p.set_hero(&key, Some("banner.img"))?;
    assert_eq!(p.hero(&key).as_deref(), Some("banner.img"));
    p.remove_manual(&key)?;
    assert_eq!(p.hero(&key), None);
    assert!(p.get("games_heroes").is_empty());
    Ok(())
}
