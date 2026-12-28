//! The window's state machine (`State`, testable without a window) and its runtime (`run`).
use crate::plate::{self, Plate};
use crate::{
    art::{self, Bitmap},
    model::{self, Filter, Prefs, Sort, Title},
    moments::Moment,
    pictures, ui,
    ui::{Key, Result, Theme},
};
use glass_ui::{Appear, Event, Host, Input, Kind, Motion, Preset, Transform, Ui, fade::Fade};
mod flight;
/// A sheet rises 32 px while it fades in. `transition` moves a relative shift, so the
/// centred panel stays centred (`arrive` springs the layer's own offset to 0, the top).
const SHEET_IN: Appear = Appear {
    ms: 280.,
    offset: [0., 32.],
    scale: 1.,
    curve: glass_ui::Curve::Enter,
    ..Appear::ENTER
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant, SystemTime},
};
use windows::UI::Composition::ContainerVisual;

pub enum Sheet {
    Covers {
        key: String,
        /// The banner chooser (`games_heroes`) instead of the cover one.
        wide: bool,
        /// Still waiting for SteamGridDB.
        loading: bool,
        /// False when SteamGridDB could not be reached or its pictures did not load.
        loaded: bool,
        files: Vec<String>,
        options: Vec<Bitmap>,
        pick: usize,
    },
    Add {
        fields: [String; 3],
        focus: Option<usize>,
        cover: Option<String>,
        error: String,
        /// The program path of the added game being edited.
        old: Option<String>,
    },
    Settings {
        key: KeyEntry,
    },
    Game {
        key: String,
        args: String,
        focus: bool,
    },
    /// What the game sets while it runs; `on`: the side shown, 0 plugged in, 1 on battery.
    Profile {
        key: String,
        on: usize,
    },
}
#[derive(Clone, PartialEq, Debug)]
pub enum KeyEntry {
    Missing,
    Saved,
    Editing(String),
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pick {
    Program,
    Folder,
    Picture,
}
#[derive(PartialEq, Debug)]
pub enum Effect {
    None,
    Redraw,
    Close,
    /// Launch the game with this key (inert in fixture mode).
    Launch(String),
    Pick(Pick),
    /// Game key, and whether it is the banner.
    FindCovers(String, bool),
    OpenFolder(String),
    /// The picture or clip at this place in the open game's row.
    OpenMoment(usize),
    Rescan,
    SaveKey(String),
}
/// Does focus going elsewhere (`lost`) close the window? Not while a sheet holds something
/// typed or chosen, except for a game: the window is topmost and must never stay over one.
fn leaves(lost: bool, sheet: Option<&Sheet>, game: impl FnOnce() -> bool) -> bool {
    let keeps = matches!(
        sheet,
        Some(
            Sheet::Add { .. }
                | Sheet::Covers { .. }
                | Sheet::Game { .. }
                | Sheet::Profile { .. }
                | Sheet::Settings {
                    key: KeyEntry::Editing(_)
                }
        )
    );
    lost && (!keeps || game())
}
/// A field left with Esc stays boxless only while its sheet is up.
fn still_dismissed(dismissed: Option<usize>, sheet: Option<&Sheet>) -> Option<usize> {
    dismissed.filter(|_| sheet.is_some())
}
/// Blank space, the scrim and the banner are targets, not buttons: no press.
fn sinks(id: usize) -> bool {
    !matches!(id, ui::PAGE | ui::PANEL | ui::SCRIM | ui::BANNER)
}
/// Does a press here close the window when it is let go? Only on the page's own empty space.
fn blank(id: usize, [x, y]: [f32; 2], solid: &[[u32; 4]]) -> bool {
    let on = |&[l, t, w, h]: &[u32; 4]| {
        (l as f32..(l + w) as f32).contains(&x) && (t as f32..(t + h) as f32).contains(&y)
    };
    id == ui::PAGE && !solid.iter().any(on)
}
/// A press that may close the window when let go: on empty space, and not the second click of
/// a double click that just closed a sheet.
fn arms(id: usize, at: [f32; 2], solid: &[[u32; 4]], sheet_left: Option<Duration>) -> bool {
    blank(id, at, solid) && sheet_left.is_none_or(|t| t >= DOUBLE)
}
#[test]
fn only_a_fresh_press_on_empty_space_may_close() {
    let solid = [[0, 0, 10, 10]];
    let ago = |ms| Some(Duration::from_millis(ms));
    assert!(
        arms(ui::PAGE, [50., 50.], &solid, None) && arms(ui::PAGE, [50., 50.], &solid, ago(600))
    );
    assert!(!arms(ui::PAGE, [50., 50.], &solid, ago(100)));
    assert!(!arms(ui::PAGE, [5., 5.], &solid, None) && !arms(ui::PANEL, [50., 50.], &solid, None));
}
/// The second click of a double click on a sheet's button or scrim lands on the page this
/// soon after the sheet left: it closes nothing.
const DOUBLE: Duration = Duration::from_millis(500);
/// When the window leaves after Play: once the card's hop is over, never if nothing started.
fn close_at(started: bool, hops: bool, now: Instant) -> Option<Instant> {
    started.then(|| if hops { now + HOP } else { now })
}
pub struct State {
    pub prefs: Prefs,
    pub titles: Vec<Title>,
    pub filter: Filter,
    pub sheet: Option<Sheet>,
    pub fixture: bool,
    pub now: u64,
    pub saved_key: bool,
    pub status: String,
    pub plans: Vec<(u8, String)>,
    /// The refresh rates the screen offers.
    pub rates: Vec<u16>,
    /// The game started whose mode, GPU or cap is still being set.
    getting: Option<String>,
    /// Rescans asked for; a result tagged with an older number is dropped.
    pub scans: u64,
    scanned: Vec<Title>,
    /// No library is known yet (the first open on this PC): the window says so, and nothing
    /// takes a place or the banner that the scan would change.
    pub looking: bool,
    /// Covers found for games with none of their own (SteamGridDB, cached): game -> file.
    pub found: HashMap<String, String>,
    /// Typed to find a game. In memory only: never saved, never logged.
    pub query: String,
    /// Enter was used up: a held key repeats, and must not start a game (again).
    entered: bool,
    /// The cover between its card and its game's sheet.
    pub flying: Option<flight::Flying>,
    /// The open game's captures; `None` inside: still looking.
    pub moments: Option<(String, Option<Vec<Moment>>)>,
    /// A game whose captures nobody looks for yet: the loop takes it once.
    pub look: Option<String>,
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
impl State {
    pub fn new(prefs: Prefs, scanned: Vec<Title>, fixture: bool, now: u64) -> Self {
        let mut s = Self {
            prefs,
            titles: vec![],
            filter: Filter::All,
            sheet: None,
            fixture,
            now,
            saved_key: false,
            status: String::new(),
            plans: vec![],
            rates: vec![],
            getting: None,
            scans: 0,
            scanned,
            looking: false,
            found: HashMap::new(),
            query: String::new(),
            entered: false,
            flying: None,
            moments: None,
            look: None,
        };
        s.refresh();
        s
    }
    /// Re-merge after any change: overrides live in prefs, so nothing chosen is lost.
    pub fn refresh(&mut self) {
        let mut merged = model::merge(self.scanned.clone(), &self.prefs, self.now);
        for t in merged.iter_mut().filter(|t| t.cover.is_none()) {
            t.cover = self.found.get(&t.key).cloned();
        }
        if self.looking {
            merged.clear();
        }
        self.titles = model::sorted(merged, self.sort());
    }
    pub fn rescanned(&mut self, scanned: Vec<Title>) {
        self.scanned = scanned;
        self.looking = false;
        self.refresh();
    }
    /// Is `exe` already a game in the library (its program, or under its folder)?
    fn listed(&self, exe: &str) -> bool {
        self.titles.iter().any(|t| {
            t.location.eq_ignore_ascii_case(exe)
                || t.folder.as_ref().is_some_and(|f| {
                    exe.to_lowercase()
                        .starts_with(&format!("{}\\", f.trim_end_matches('\\').to_lowercase()))
                })
        })
    }
    fn compact(&self) -> bool {
        self.prefs.on("games_compact")
    }
    fn cols(&self) -> usize {
        if self.compact() { 1 } else { ui::COLS }
    }
    fn sort_key(&self) -> &'static str {
        if self.compact() {
            "games_list_sort"
        } else {
            "games_sort"
        }
    }
    fn sort(&self) -> Sort {
        if !self.compact() {
            return self.prefs.sort();
        }
        match self.prefs.get(self.sort_key()) {
            "" => Sort::Name,
            k => Sort::parse(k),
        }
    }
    fn pin(&self) -> &str {
        self.prefs.get("games_cover_pin")
    }
    /// The chosen files a cache tidy must never delete.
    fn keep_files(&self) -> Vec<String> {
        let heroes = glass_core::decode(self.prefs.get("games_heroes"), 2)
            .into_iter()
            .map(|mut r| r.remove(1));
        // Saved choices too: a game missing from this scan keeps its picture.
        let covers = glass_core::decode(self.prefs.get("games_covers"), 2)
            .into_iter()
            .map(|mut r| r.remove(1));
        self.titles
            .iter()
            .filter_map(|t| t.cover.clone())
            .chain(covers)
            .chain(heroes)
            .collect()
    }
    fn chosen(&self, key: &str, wide: bool) -> Option<String> {
        if wide {
            self.prefs.hero(key)
        } else {
            self.prefs.cover(key)
        }
    }
    /// Stores `file` as the choice, as a copy a later search cannot overwrite.
    fn choose(&mut self, key: &str, wide: bool, file: &str) {
        let r = crate::covers::keep(key, file).and_then(|f| {
            if wide {
                self.prefs.set_hero(key, Some(&f))
            } else {
                self.prefs.set_cover(key, Some(&f))
            }
        });
        self.write(r);
    }
    /// A choice an older build stored as a numbered download is copied before a new search.
    fn own_choice(&mut self, key: &str, wide: bool) {
        if let Some(file) = self.chosen(key, wide) {
            self.choose(key, wide, &file);
        }
    }
    /// A finished artwork search fills the chooser still waiting for it; a closed or different
    /// sheet ignores it, so a late reply never opens anything.
    fn found_art(
        &mut self,
        key: String,
        wide: bool,
        mut files: Vec<String>,
        mut options: Vec<Bitmap>,
        loaded: bool,
    ) {
        let chosen = self.chosen(&key, wide);
        let Some(Sheet::Covers {
            key: open,
            wide: open_wide,
            loading,
            loaded: ok,
            files: own,
            options: own_options,
            pick,
        }) = &mut self.sheet
        else {
            return;
        };
        if *open != key || *open_wide != wide || !*loading {
            return;
        }
        // Files already picked from the PC keep their places at the end, and the pick.
        let keep = 8 - own.len().min(8);
        files.truncate(keep);
        options.truncate(keep);
        *pick = if own.is_empty() {
            files
                .iter()
                .position(|f| Some(f) == chosen.as_ref())
                .unwrap_or(0)
        } else {
            files.len() + *pick
        };
        files.append(own);
        options.append(own_options);
        (*own, *own_options, *loading, *ok) = (files, options, false, loaded);
    }
    /// The status when it is a failure, for the grid and the chooser.
    pub fn problem(&self) -> &str {
        if self.status.starts_with("Couldn't") {
            &self.status
        } else {
            ""
        }
    }
    /// The games of the picked chip.
    fn library(&self) -> Vec<&Title> {
        model::shown(&self.titles, self.filter, self.prefs.on("games_showhidden"))
    }
    /// The games the grid shows: the library, or what was typed, best match first.
    pub fn visible(&self) -> Vec<&Title> {
        let mut all = self.library();
        let q = self.query.trim().to_lowercase();
        match q.chars().count() {
            0 => all,
            // Spotlight's matcher starts at two letters.
            1 => {
                all.retain(|t| {
                    (t.name.to_lowercase().split(|c: char| !c.is_alphanumeric()))
                        .any(|w| w.starts_with(&q))
                });
                all
            }
            _ => {
                let names: Vec<&str> = all.iter().map(|t| t.name.as_str()).collect();
                spotlight::picks::games(&q, &names)
                    .into_iter()
                    .filter_map(|p| match p.action {
                        spotlight::picks::Action::Game(i) => Some(all[i]),
                        _ => None,
                    })
                    .collect()
            }
        }
    }
    /// Shows the whole library again.
    fn clear_search(&mut self) {
        self.query.clear();
        self.entered = false;
    }
    pub fn counts(&self) -> [usize; 3] {
        let all = model::shown(&self.titles, Filter::All, self.prefs.on("games_showhidden")).len();
        let fav = self.titles.iter().filter(|t| t.fav).count();
        [all, fav, self.titles.iter().filter(|t| t.hidden).count()]
    }
    pub fn title(&self, key: &str) -> Option<&Title> {
        self.titles.iter().find(|t| t.key == key)
    }
    pub fn learn(&self) -> bool {
        self.prefs.get("games_learn") != "0"
    }
    fn write(&mut self, r: std::io::Result<impl Sized>) {
        // Disk errors keep the window open and say so; the change is not shown as saved.
        if r.is_err() {
            self.status = "Couldn't save the change".into();
        }
        self.refresh();
    }
    /// A game's page opens: ask for its captures if it can have any ("Clips and screenshots").
    fn look_for(&mut self, key: &str) {
        let can = self.prefs.get("games_moments") != "0"
            && (key.starts_with("steam:") || !self.prefs.sessions_of(key).is_empty());
        self.moments = can.then(|| (key.to_owned(), None));
        self.look = can.then(|| key.to_owned());
    }
    /// A finished look, unless its page has closed or another game's is open.
    fn found_moments(&mut self, key: &str, list: Vec<Moment>) {
        if let Some((open, found)) = &mut self.moments
            && open == key
        {
            *found = Some(list);
        }
    }
    /// The pictures go with their page.
    fn drop_moments(&mut self) {
        let open = match &self.sheet {
            // The profile is this page's second one: he comes back to it.
            Some(Sheet::Game { key, .. } | Sheet::Profile { key, .. }) => Some(key),
            _ => None,
        };
        if self.moments.as_ref().map(|m| &m.0) != open {
            (self.moments, self.look) = (None, None);
        }
    }
    fn moment(&self, i: usize) -> Option<&Moment> {
        self.moments.as_ref()?.1.as_ref()?.get(i)
    }
    /// Which of a profile's two sides counts now.
    fn power_side(&self) -> usize {
        usize::from(!self.fixture && crate::sys::on_battery())
    }
    /// The rates a side can pick from: the screen's, and the saved one if another screen had it.
    fn rates_for(&self, side: &model::Side) -> Vec<u16> {
        // shortcut: the highest four, more do not fit the row; a menu if his screen has more.
        let mut v = self.rates[self.rates.len().saturating_sub(4)..].to_vec();
        if side.hz > 0 && !v.contains(&side.hz) {
            v.push(side.hz);
            v.sort_unstable();
        }
        v
    }
    /// What "When you play" says on a game's sheet.
    fn when(&self, t: &Title) -> Vec<String> {
        if !t.watchable() {
            return vec!["Glass can't see when this game runs".into()];
        }
        if !self.prefs.profiles_on() {
            return vec!["Off in Settings, Games".into()];
        }
        let [ac, battery] = self.prefs.profile(&t.key);
        let words = [ac, battery].map(|s| s.words(&self.plans));
        if ac == battery {
            return words[..1].to_vec();
        }
        vec![
            format!("Plugged in: {}", words[0]),
            format!("On battery: {}", words[1]),
        ]
    }
    /// The game starts only after its mode, GPU or cap is set: the window waits for it.
    fn waits(&self, key: &str) -> bool {
        let side = self.prefs.profile(key)[self.power_side()];
        !self.fixture
            && self.prefs.profiles_on()
            && self.title(key).is_some_and(Title::watchable)
            && (side.mode, side.gpu, side.cap) != (None, None, None)
    }
    /// The game the window waited for has started; true: nothing is left to say, it closes.
    /// Else it says what did not work until the game comes to the front.
    fn started(&mut self, missed: &[&str]) -> bool {
        if self.getting.take().is_none() {
            return false;
        }
        if missed.is_empty() {
            return true;
        }
        self.sheet = None;
        self.status = format!("Couldn't set {}", missed.join(" and "));
        false
    }
    /// Esc: a profile goes back to its game's page, every other sheet closes.
    fn step_out(&mut self) {
        self.sheet = match self.sheet.take() {
            Some(Sheet::Profile { key, .. }) => Some(self.game_sheet(key)),
            _ => None,
        };
    }
    fn game_sheet(&self, key: String) -> Sheet {
        Sheet::Game {
            args: self.prefs.args(&key),
            key,
            focus: false,
        }
    }
    /// The game whose card `id` is, while no sheet covers the library.
    fn under(&self, id: usize) -> Option<&str> {
        if self.sheet.is_some() {
            return None;
        }
        self.dealt(id).map(|t| t.key.as_str())
    }
    /// The game the grid shows on card `id`.
    fn dealt(&self, id: usize) -> Option<&Title> {
        (self.visible().into_iter()).find(|t| ui::card(&t.key) == id)
    }
    /// The cards of these grid rows.
    fn cards(&self, rows: &std::ops::Range<usize>) -> Vec<usize> {
        let (all, cols) = (self.visible(), self.cols());
        (all.iter().skip(rows.start * cols))
            .take(rows.len().saturating_mul(cols))
            .map(|t| ui::card(&t.key))
            .collect()
    }
    #[cfg(test)]
    fn card_at(&self, i: usize) -> usize {
        ui::card(&self.visible()[i].key)
    }
    pub fn act(&mut self, id: usize, context: bool) -> Effect {
        use ui::*;
        if !self.problem().is_empty() {
            self.status.clear();
        }
        if self.sheet.is_none()
            && (matches!(id, HERO_PLAY | HERO_PLAN) || (id == BANNER && context))
        {
            let visible = self.visible();
            let Some(game) = hero_for(&visible, self.pin()) else {
                return Effect::None;
            };
            if id == HERO_PLAY && !context {
                return Effect::Launch(game.key.clone());
            }
            let key = game.key.clone();
            self.look_for(&key);
            self.sheet = Some(Sheet::Game {
                args: self.prefs.args(&key),
                key,
                focus: false,
            });
            return Effect::Redraw;
        }
        if context {
            if let Some(t) = self.dealt(id) {
                let (key, args) = (t.key.clone(), self.prefs.args(&t.key));
                self.look_for(&key);
                self.sheet = Some(Sheet::Game {
                    key,
                    args,
                    focus: false,
                });
                return Effect::Redraw;
            }
            return Effect::None;
        }
        if let Some(sheet) = self.sheet.take() {
            return self.sheet_act(sheet, id);
        }
        match id {
            CLOSE | PAGE => Effect::Close,
            CLEAR => {
                self.clear_search();
                Effect::Redraw
            }
            LAYOUT => {
                let next = if self.compact() { "0" } else { "1" };
                let r = self.prefs.set("games_compact", next);
                self.write(r);
                Effect::Redraw
            }
            ADD | EMPTY_ADD => {
                self.sheet = Some(Sheet::Add {
                    fields: Default::default(),
                    focus: Some(0),
                    cover: None,
                    error: String::new(),
                    old: None,
                });
                Effect::Redraw
            }
            GEAR => {
                let key = if self.saved_key {
                    KeyEntry::Saved
                } else {
                    KeyEntry::Missing
                };
                self.sheet = Some(Sheet::Settings { key });
                Effect::Redraw
            }
            _ if (SORT..SORT + 3).contains(&id) => {
                let sort_key = self.sort_key();
                let r = self.prefs.set(sort_key, Sort::ALL[id - SORT].key());
                self.write(r);
                Effect::Redraw
            }
            _ if (CHIP..CHIP + 3).contains(&id) => {
                self.filter = [Filter::All, Filter::Favourites, Filter::Hidden][id - CHIP];
                Effect::Redraw
            }
            _ if (PILL..PILL + (1 << 32)).contains(&id) => model::recent(&self.titles)
                .iter()
                .find(|t| pill(&t.key) == id)
                .map_or(Effect::None, |t| Effect::Launch(t.key.clone())),
            _ => (self.dealt(id)).map_or(Effect::None, |t| Effect::Launch(t.key.clone())),
        }
    }
    fn sheet_act(&mut self, mut sheet: Sheet, id: usize) -> Effect {
        use ui::*;
        let effect = match (&mut sheet, id) {
            (Sheet::Add { .. }, SCRIM) => Effect::None,
            (_, SCRIM | CANCEL) => return Effect::Redraw,
            (Sheet::Covers { pick, options, .. }, _)
                if (OPTION..OPTION + 8).contains(&id) && id - OPTION < options.len() =>
            {
                *pick = id - OPTION;
                Effect::Redraw
            }
            (
                Sheet::Covers {
                    key,
                    wide,
                    files,
                    pick,
                    ..
                },
                OK,
            ) => {
                // Nothing to use (none found, none chosen from a file): only closes.
                if let Some(file) = files.get(*pick) {
                    self.choose(key, *wide, file);
                }
                return Effect::Redraw;
            }
            (Sheet::Covers { .. }, CHOOSE_FILE) => Effect::Pick(Pick::Picture),
            (Sheet::Covers { key, wide, .. }, RESET) => {
                let r = if *wide {
                    self.prefs.set_hero(key, None)
                } else {
                    self.prefs.set_cover(key, None)
                };
                self.write(r);
                return Effect::Redraw;
            }
            (Sheet::Add { focus, .. }, _) if (FIELD..FIELD + 3).contains(&id) => {
                *focus = Some(id - FIELD);
                Effect::Redraw
            }
            (Sheet::Add { .. }, CHOOSE_FILE) => Effect::Pick(Pick::Program),
            (Sheet::Add { .. }, CHOOSE_COVER) => Effect::Pick(Pick::Picture),
            (
                Sheet::Add {
                    fields,
                    cover,
                    error,
                    old,
                    ..
                },
                OK,
            ) => {
                let name = if fields[0].trim().is_empty() {
                    model::guess_name(fields[1].trim())
                } else {
                    fields[0].clone()
                };
                match self
                    .prefs
                    .save_manual(old.as_deref(), &fields[1], &name, &fields[2])
                {
                    Ok(key) => {
                        let r = self.prefs.set_cover(&key, cover.as_deref());
                        self.write(r);
                        return if old.is_none() && cover.is_none() && !self.fixture {
                            Effect::FindCovers(key, false)
                        } else {
                            Effect::Redraw
                        };
                    }
                    Err(e) => {
                        *error = if e.kind() == std::io::ErrorKind::InvalidInput {
                            "Add a name and a program, shortcut or link.".into()
                        } else {
                            "Couldn't save the game".into()
                        };
                        Effect::Redraw
                    }
                }
            }
            (Sheet::Settings { .. }, OK) => return Effect::Redraw,
            (Sheet::Settings { .. }, _) if (SET_SORT..SET_SORT + 3).contains(&id) => {
                let sort_key = self.sort_key();
                let r = self.prefs.set(sort_key, Sort::ALL[id - SET_SORT].key());
                self.write(r);
                Effect::Redraw
            }
            (Sheet::Settings { .. }, SHOW_HIDDEN) => {
                let v = if self.prefs.on("games_showhidden") {
                    "0"
                } else {
                    "1"
                };
                let r = self.prefs.set("games_showhidden", v);
                self.write(r);
                Effect::Redraw
            }
            (Sheet::Settings { .. }, LEARN) => {
                let v = if self.learn() { "0" } else { "1" };
                let r = self.prefs.set("games_learn", v);
                self.write(r);
                Effect::Redraw
            }
            (Sheet::Settings { .. }, RESCAN) => Effect::Rescan,
            (Sheet::Settings { .. }, ADD_FOLDER) => Effect::Pick(Pick::Folder),
            (Sheet::Settings { .. }, _) if (FOLDER..FOLDER + (1 << 16)).contains(&id) => {
                let folders: Vec<String> = self.prefs.set_of("games_folders").into_iter().collect();
                if let Some(f) = folders.get(id - FOLDER) {
                    let r = self.prefs.flip("games_folders", &f.clone());
                    self.write(r);
                }
                Effect::Redraw
            }
            (Sheet::Settings { key }, KEY_FIELD) => {
                if !matches!(key, KeyEntry::Editing(_)) {
                    *key = KeyEntry::Editing(String::new());
                }
                Effect::Redraw
            }
            (Sheet::Settings { key }, KEY_SAVE) => match key {
                KeyEntry::Editing(s) if !s.trim().is_empty() => Effect::SaveKey(s.clone()),
                _ => {
                    // The entry box stays; it only switches to editing.
                    *key = KeyEntry::Editing(String::new());
                    Effect::Redraw
                }
            },
            (Sheet::Settings { .. }, RESET_TIME) => {
                let r = self
                    .prefs
                    .set("games_sessions", "")
                    .and_then(|_| self.prefs.set("games_total", ""));
                self.write(r);
                Effect::Redraw
            }
            (Sheet::Settings { .. }, FORGET) => {
                let r = self.prefs.set("games_ignored", "");
                self.write(r);
                Effect::Redraw
            }
            (Sheet::Game { key, args, .. }, OK) => {
                let r = self.prefs.set_args(key, args);
                self.write(r);
                return Effect::Redraw;
            }
            (Sheet::Game { key, args, .. }, PLAY_NOW) => {
                let r = self.prefs.set_args(key, args);
                self.write(r);
                let key = key.clone();
                if self.waits(&key) {
                    // Its button says so until the game starts.
                    self.sheet = Some(sheet);
                }
                return Effect::Launch(key);
            }
            (Sheet::Game { key, .. }, PIN) => {
                let next = if self.pin() == key.as_str() {
                    ""
                } else {
                    key.as_str()
                };
                let r = self.prefs.set("games_cover_pin", next);
                self.write(r);
                Effect::Redraw
            }
            (Sheet::Game { key, .. }, FAV | HIDE) => {
                let r = self.prefs.flip(
                    if id == FAV {
                        "games_fav"
                    } else {
                        "games_hidden"
                    },
                    key,
                );
                self.write(r);
                Effect::Redraw
            }
            (Sheet::Game { focus, .. }, ARGS) => {
                *focus = true;
                Effect::Redraw
            }
            (Sheet::Game { key, args, .. }, CHANGE) => {
                // Its other page: what was typed is saved first.
                let r = self.prefs.set_args(key, args);
                self.write(r);
                self.sheet = Some(Sheet::Profile {
                    key: key.clone(),
                    on: self.power_side(),
                });
                return Effect::Redraw;
            }
            (Sheet::Profile { key, .. }, PLAN_OK) => {
                self.sheet = Some(self.game_sheet(key.clone()));
                return Effect::Redraw;
            }
            (Sheet::Profile { on, .. }, _) if (ON..ON + 2).contains(&id) => {
                *on = id - ON;
                Effect::Redraw
            }
            (Sheet::Profile { key, on }, _) => {
                let mut profile = self.prefs.profile(key);
                if id == SAME {
                    profile[1 - *on] = profile[*on];
                } else if let Some((side, row, choice)) = picked(id) {
                    let rates = self.rates_for(&profile[side]);
                    let side = &mut profile[side];
                    // The first choice of every row is "Leave".
                    let i = choice.checked_sub(1);
                    match row {
                        0 => side.mode = i.and_then(|i| self.plans.get(i)).map(|p| p.0),
                        1 => side.cap = i.and_then(|i| model::CAPS.get(i).copied()),
                        2 => side.hz = i.and_then(|i| rates.get(i).copied()).unwrap_or(0),
                        3 => side.gpu = i.map(|i| i as u8),
                        _ => side.lid = choice as u16,
                    }
                }
                let r = self.prefs.set_profile(key, &profile);
                self.write(r);
                Effect::Redraw
            }
            (Sheet::Game { key, args, .. }, CHOOSE_COVER | CHOOSE_BANNER) => {
                // The chooser replaces this sheet: what was typed is saved first.
                let r = self.prefs.set_args(key, args);
                self.write(r);
                Effect::FindCovers(key.clone(), id == CHOOSE_BANNER)
            }
            (Sheet::Game { key, .. }, EDIT) => {
                if let Some(t) = self.title(key).filter(|t| t.is_manual()) {
                    self.sheet = Some(Sheet::Add {
                        fields: [t.name.clone(), t.location.clone(), self.prefs.args(key)],
                        focus: Some(0),
                        cover: self.prefs.cover(key),
                        error: String::new(),
                        old: Some(t.location.clone()),
                    });
                    return Effect::Redraw;
                }
                Effect::None
            }
            (Sheet::Game { key, .. }, OPEN_FOLDER) => self
                .title(key)
                .and_then(Title::program_folder)
                .map_or(Effect::None, Effect::OpenFolder),
            (Sheet::Game { .. }, _) if (MOMENT..MOMENT + 6).contains(&id) => {
                Effect::OpenMoment(id - MOMENT)
            }
            (Sheet::Game { key, .. }, REMOVE) => {
                let r = self.prefs.remove_manual(key);
                self.write(r);
                return Effect::Redraw;
            }
            _ => Effect::None,
        };
        self.sheet = Some(sheet);
        effect
    }
    /// Typing goes to the focused field. Enter confirms, Backspace deletes.
    fn target(&mut self) -> Option<&mut String> {
        match &mut self.sheet {
            Some(Sheet::Add {
                fields,
                focus: Some(i),
                ..
            }) => Some(&mut fields[*i]),
            Some(Sheet::Game {
                args, focus: true, ..
            }) => Some(args),
            Some(Sheet::Settings {
                key: KeyEntry::Editing(s),
            }) => Some(s),
            _ => None,
        }
    }
    /// The field taking typing: its id, text and whether it hides what is typed.
    pub fn editing(&self) -> Option<(usize, String, bool)> {
        match &self.sheet {
            Some(Sheet::Add {
                fields,
                focus: Some(i),
                ..
            }) => Some((ui::FIELD + i, fields[*i].clone(), false)),
            Some(Sheet::Game {
                args, focus: true, ..
            }) => Some((ui::ARGS, args.clone(), false)),
            Some(Sheet::Settings {
                key: KeyEntry::Editing(s),
            }) => Some((ui::KEY_FIELD, s.clone(), true)),
            _ => None,
        }
    }
    /// The native box's text once typing ends. Enter does the sheet's main action, Tab moves
    /// to the next field, Esc keeps what was there, a click away keeps the text.
    pub fn edited(&mut self, text: &str, end: crate::edit::End) -> Effect {
        use crate::edit::End;
        if end == End::Escape {
            // Esc closes Add at once (one press) and leaves the key field.
            match &mut self.sheet {
                Some(Sheet::Add { .. }) => self.sheet = None,
                Some(Sheet::Settings { key }) => {
                    *key = if self.saved_key {
                        KeyEntry::Saved
                    } else {
                        KeyEntry::Missing
                    };
                }
                _ => {}
            }
        } else if let Some(s) = self.target() {
            *s = text.chars().filter(|c| !c.is_control()).take(512).collect();
        }
        match (end, &mut self.sheet) {
            (End::Enter, _) => return self.type_char(13),
            (End::Tab, Some(Sheet::Add { focus: Some(i), .. })) => *i = (*i + 1) % 3,
            (_, Some(Sheet::Add { focus, .. })) => *focus = None,
            (_, Some(Sheet::Game { focus, .. })) => *focus = false,
            _ => {}
        }
        Effect::Redraw
    }
    pub fn type_char(&mut self, c: u16) -> Effect {
        if self.sheet.is_none() {
            return self.search_char(c);
        }
        // No field there: Enter is "Done", but not the held one that opened the page or picked.
        if c == 13
            && matches!(self.sheet, Some(Sheet::Profile { .. }))
            && !std::mem::replace(&mut self.entered, true)
        {
            return self.act(ui::PLAN_OK, false);
        }
        let Some(s) = self.target() else {
            return Effect::None;
        };
        match c {
            13 => {
                // Held on after the sheet has closed, it repeats into the grid.
                self.entered = true;
                let id = if matches!(self.sheet, Some(Sheet::Settings { .. })) {
                    ui::KEY_SAVE
                } else {
                    ui::OK
                };
                return self.act(id, false);
            }
            _ if !put(s, c, 512) => return Effect::None,
            _ => {}
        }
        Effect::Redraw
    }
    /// Once Enter is let go, the next one counts again.
    fn enter_released(&mut self, held: bool) {
        self.entered &= held;
    }
    /// With no sheet up, typing finds a game and Enter plays the first one.
    fn search_char(&mut self, c: u16) -> Effect {
        if c == 13 {
            if self.query.is_empty() || std::mem::replace(&mut self.entered, true) {
                return Effect::None;
            }
            let first = self.visible().first().map(|t| t.key.clone());
            return first.map_or(Effect::None, Effect::Launch);
        }
        let mut q = self.query.clone();
        put(&mut q, c, 64);
        let q = q.trim_start();
        if q == self.query {
            return Effect::None;
        }
        self.query = q.into();
        self.entered = false;
        Effect::Redraw
    }
}
/// One typed character into `s` (8 deletes, 22 pastes), at most `max` long. False: it was no text.
fn put(s: &mut String, c: u16, max: usize) -> bool {
    match c {
        8 => {
            s.pop();
        }
        22 => {
            if let Some(text) = glass_sys::lyrics_paste::read() {
                s.extend(
                    text.chars()
                        .filter(|c| !c.is_control())
                        .take(max - s.chars().count().min(max)),
                );
            }
        }
        _ => match char::from_u32(u32::from(c)) {
            Some(ch) if !ch.is_control() && s.chars().count() < max => s.push(ch),
            _ => return false,
        },
    }
    true
}

/// Fixture launches are inert: they never reach the shell, power modes or the settings file.
/// Live launches belong to `session`, which outlives the window.
pub fn launch(state: &mut State, key: &str) -> bool {
    if state.fixture {
        state.status = "Preview: launching is off".into();
        return false;
    }
    let Some(t) = state.title(key).cloned() else {
        return false;
    };
    let profile = (state.prefs.profiles_on()).then(|| state.prefs.profile(key));
    crate::session::play(t, state.prefs.args(key), profile);
    true
}
/// A chooser option's pixels: a cover 96x144 DIP, a banner (`wide`) 328x66, 12 DIP corners.
fn option_size(scale: f32, wide: bool) -> (u32, u32, f32) {
    let (w, h) = if wide { ui::BANNER_TILE } else { (96, 144) };
    (
        (w as f32 * scale).round() as u32,
        (h as f32 * scale).round() as u32,
        12. * scale,
    )
}
/// Why the chooser has no pictures, and what to do about it.
fn art_note(loading: bool, saved_key: bool, loaded: bool) -> (&'static str, &'static str) {
    if loading {
        ("Looking for artwork\u{2026}", "")
    } else if !saved_key {
        (
            "No SteamGridDB key is set.",
            "Add one in Games settings, or choose a file.",
        )
    } else if !loaded {
        (
            "Couldn't load artwork from SteamGridDB.",
            "Check your connection or key, or choose a file.",
        )
    } else {
        ("No artwork found.", "You can choose a file instead.")
    }
}
pub enum Msg {
    /// A rescan's results, tagged so an older scan finishing late is dropped.
    Scanned(u64, Vec<Title>),
    /// Found covers for games with none (game, file), tagged like `Scanned`.
    Covers(u64, Vec<(String, String)>),
    /// A decoded cover: game, the file it came from, the picture (none if unreadable).
    Cover(String, String, Option<Bitmap>),
    /// Game, banner or cover, files, pictures, whether SteamGridDB loaded.
    Options(String, bool, Vec<String>, Vec<Bitmap>, bool),
    /// A picture chosen from a file for the cover chooser: its copy and preview, or none.
    Own(String, bool, Option<(String, Bitmap)>),
    Picked(Pick, Option<String>),
    /// A game's captures, newest first.
    Moments(String, Vec<Moment>),
    Session(crate::session::Note),
    Rates(Vec<u16>),
    Status(String),
}

struct Window<'a> {
    host: Host<'a>,
    input: Input,
    keys: Vec<usize>,
    /// Springs per card and button, each with the layer it drives: kept across redraws
    /// while that layer lives, so a hover or press in flight keeps its velocity.
    lifts: HashMap<usize, (ContainerVisual, Transform)>,
    /// Where each grid card sits in the tree (DIP), for the lean; empty in the list.
    covers_at: HashMap<usize, [u32; 4]>,
    /// Where the page is not empty although nothing answers there (`ui::SOLID`, DIP).
    solid: Vec<[u32; 4]>,
    plays: HashMap<usize, Transform>,
    presses: HashMap<usize, (ContainerVisual, Transform)>,
    hover: Option<usize>,
    /// The button held down, so a cancel releases it even after the pointer left it.
    held: Option<usize>,
    close: u32,
    anim: Anim,
    /// The `anim_*` switch for the next tree change.
    glide: &'static str,
    /// The focused field and where it is (DIP), for the native text box.
    field: Option<(usize, [i32; 4])>,
    /// A field left with Esc or a click away; it waits for its next click.
    dismissed: Option<usize>,
    /// No text box until a sheet's arrival has settled.
    calm: Instant,
    /// Soft scroll edges ("Scrolling: momentum and soft edges").
    fade: Option<Fade>,
    folder_fade: Option<Fade>,
    /// The option each segmented control's drop stands on.
    drops: HashMap<usize, usize>,
    /// Input shifts hits in one band by its scroll: (top DIP, frame id) or none.
    band: Option<(u32, usize)>,
    /// The grid's scroll while a sheet has the band, and when it was given back.
    grid_at: f32,
    restored: Option<Instant>,
    /// The page's scale spring, and the display scale it was measured at.
    back: Option<(f32, Transform)>,
    flight: Option<flight::Flight>,
    /// Flights so far: each takes the other of two layer ids.
    flights: usize,
    /// The cover's place in the open game sheet (DIP).
    sheet_cover: Option<[u32; 4]>,
    /// "Game colour wash": the colour shown, which of the two layers has it, when it was
    /// asked for, and the display scale it was painted at.
    washed: Option<u32>,
    side: usize,
    washed_at: Option<Instant>,
    wash_scale: f32,
}
/// A cover rested on this long gives its colour.
const REST: f32 = 250.;
/// The colour to show: none with the switch or motion off, on battery, in a game or with
/// "Reduce transparency".
fn wash_target(colour: Option<u32>, live: bool, solid: bool) -> Option<u32> {
    colour.filter(|_| live && !solid)
}
impl<'a> Window<'a> {
    fn new(host: Host<'a>, keys: Vec<usize>, close: u32, anim: Anim) -> Self {
        Self {
            host,
            input: Input::default(),
            keys,
            lifts: HashMap::new(),
            covers_at: HashMap::new(),
            solid: vec![],
            plays: HashMap::new(),
            presses: HashMap::new(),
            hover: None,
            held: None,
            close,
            anim,
            glide: "windows",
            field: None,
            dismissed: None,
            calm: Instant::now(),
            fade: None,
            folder_fade: None,
            drops: HashMap::new(),
            band: None,
            grid_at: 0.,
            restored: None,
            back: None,
            flight: None,
            flights: 0,
            sheet_cover: None,
            washed: None,
            side: 0,
            washed_at: None,
            wash_scale: 0.,
        }
    }
    /// The library takes `next`, a cover's colour, once the pointer has rested on it: the wait
    /// and both fades are the compositor's.
    /// shortcut: follows the pointer only, a cover that scrolls under it gives no colour.
    fn wash(&mut self, next: Option<u32>) -> Result<()> {
        let m = self.anim.get(Preset::Default, "cover_wash");
        let next = wash_target(next, m.live, glass_sys::tint::solid());
        // Another display scale paints both layers again, without a colour.
        if self.wash_scale != self.host.scale() {
            self.wash_scale = self.host.scale();
            self.washed = None;
        }
        if next == self.washed {
            return Ok(());
        }
        if self.washed.is_some() {
            let out = Appear {
                ms: 200.,
                ..Appear::EXIT
            };
            self.host.transition(ui::WASH + self.side, out, true, m)?;
        }
        if let Some(colour) = next {
            // Still waiting unseen: that layer takes the new colour, so a sweep over many
            // covers never recolours the one fading out.
            let rest = Duration::from_secs_f32(REST / 1000. / m.speed.clamp(0.5, 2.));
            if self.washed_at.is_none_or(|t| t.elapsed() >= rest) {
                self.side ^= 1;
            }
            let id = ui::WASH + self.side;
            self.host.tint(id, colour, Motion { instant: true, ..m })?;
            let come = Appear {
                ms: 300.,
                delay: REST,
                scale: 1.,
                ..Appear::ENTER
            };
            self.host.transition(id, come, false, m)?;
            self.washed_at = Some(Instant::now());
        }
        self.washed = next;
        Ok(())
    }
    /// The colour of the cover the pointer is on, if any: after a hover, and after a redraw
    /// that may have put another cover, or a closed page's own, under a still pointer.
    fn wash_under(&mut self, s: &State, covers: &Covers) -> Result<()> {
        let colour = (self.hover.and_then(|id| s.under(id)))
            .and_then(|key| covers.get(key))
            .and_then(art::wash);
        self.wash(colour)
    }
    /// The grid lists other games now: back to its top, nothing lifted.
    fn scroll_to_top(&mut self) -> Result<()> {
        self.hover(None)?;
        self.wash(None)?;
        self.grid_at = 0.;
        self.restored = Some(Instant::now());
        if let Some(sc) = self.input.scroller() {
            sc.drag_to(0.)?;
        }
        Ok(())
    }
    /// The scrolling band for what is showing: the grid (below `pad + TOP`), the folder list
    /// while settings are open, nothing under another sheet, so a scrolled grid never moves
    /// a sheet's hits. The grid keeps its place across sheets.
    /// `folders`: the folder list's top in the tree (DIP), when it shows.
    fn band(&mut self, sheet: Option<&Sheet>, folders: Option<u32>, pad: u32) -> Result<()> {
        let want = match sheet {
            None => Some((pad + ui::TOP, ui::VIEW)),
            Some(_) => folders.map(|y| (y, ui::FOLDER_VIEW)),
        };
        let rows = |v: usize| {
            if v == ui::VIEW {
                ui::ROWS
            } else {
                ui::FOLDER_ROWS
            }
        };
        // Only a different scrolled column drops the Scroll; a moved band keeps it.
        let fresh = want.map(|w| w.1) != self.band.map(|b| b.1);
        if fresh {
            if self.band.is_some_and(|b| b.1 == ui::VIEW) {
                self.grid_at = self.grid();
            }
            self.input.viewport(&self.host, 0, None)?;
        }
        if let Some((top, view)) = want {
            if fresh {
                // The new Scroll sets the frame's plain clip: `edges` starts again from there.
                (self.fade, self.folder_fade) = (None, None);
            }
            self.input
                .viewport(&self.host, top, Some((view, rows(view))))?;
            if fresh && view == ui::VIEW && self.grid_at > 0. {
                if let Some(sc) = self.input.scroller() {
                    sc.drag_to(self.grid_at)?;
                }
                self.restored = Some(Instant::now());
            }
        }
        self.band = want;
        Ok(())
    }
    /// The grid's scroll (px); while a sheet is open, where it was left.
    fn grid(&mut self) -> f32 {
        if self.band.is_none_or(|b| b.1 != ui::VIEW) {
            return self.grid_at;
        }
        let pos = self
            .input
            .scroller()
            .and_then(|sc| sc.position().ok())
            .unwrap_or(0.);
        // Just given back: the compositor reports the restored place a frame later.
        if self
            .restored
            .is_some_and(|t| t.elapsed() < Duration::from_millis(300))
            && (pos - self.grid_at).abs() > 1.
        {
            return self.grid_at;
        }
        self.restored = None;
        pos
    }
    /// After every tree change: the masks sit right above their viewports, under any sheet.
    fn edges(&mut self) {
        let on = !self.anim.get(Preset::Default, "scroll").instant;
        let folders = on && self.band.is_some_and(|b| b.1 == ui::FOLDER_VIEW);
        for (fade, on, view, rows, len) in [
            (&mut self.fade, on, ui::VIEW, ui::ROWS, 32.),
            (
                &mut self.folder_fade,
                folders,
                ui::FOLDER_VIEW,
                ui::FOLDER_ROWS,
                ui::FOLDER_FADE,
            ),
        ] {
            if on
                && fade
                    .as_ref()
                    .is_some_and(|f| f.fits(&self.host, view, rows))
            {
                continue;
            }
            // The old one goes first: dropping it gives the frame its clip back.
            *fade = None;
            if on {
                *fade = Fade::attach(&self.host, view, rows, len).ok();
            }
        }
    }
    /// The drops whose pick is another one in `tree`: each drop and its new words. A control
    /// that was not there before has not moved.
    fn moved(&mut self, tree: &glass_ui::Node) -> Vec<[usize; 2]> {
        let now: HashMap<usize, usize> = ui::segments()
            .filter_map(|base| Some((base, ui::chosen(tree, base)?)))
            .collect();
        let was = std::mem::replace(&mut self.drops, now);
        (self.drops.iter())
            .filter(|(base, i)| was.get(*base).is_some_and(|old| old != *i))
            .map(|(&base, &i)| [ui::drop_of(base), ui::word_of(base, i)])
            .collect()
    }
    /// A drop lifts while it glides to the new pick, and the words under it grow for a moment.
    fn hop(&self, moved: &[[usize; 2]]) -> Result<()> {
        for &[pill, word] in moved {
            let lift = self.anim.get(Preset::Snappy, "switches");
            self.host.swell(pill, [1.12, 1.18], lift)?;
            let grow = self.anim.get(Preset::Press, "switches");
            self.host.swell(word, [1.06, 1.06], grow)?;
        }
        Ok(())
    }
}
/// How far a cover leans (radians). shortcut: more would clip the top row's hovered
/// cover by the grid's edge; widen the gap above it first.
const LEAN: f32 = 0.08;
/// [rx, ry] that turns a cover's face toward a pointer at `local` (DIP inside it).
fn lean(local: [f32; 2]) -> [f32; 2] {
    let [x, y] = [0, 1].map(|i| (local[i] / ui::COVER[i] as f32 * 2. - 1.).clamp(-1., 1.));
    [-LEAN * y, LEAN * x]
}
/// Steam, Epic and every games folder on a worker; the window keeps answering meanwhile.
/// `library`: where the list is kept for the next open.
fn scan(s: &mut State, tx: &mpsc::Sender<Msg>, library: PathBuf) {
    s.scans += 1;
    let (tag, tx) = (s.scans, tx.clone());
    let folders: Vec<String> = s.prefs.set_of("games_folders").into_iter().collect();
    // Games added by hand get covers too (V1 `FetchCovers` went through every game).
    let manual: Vec<Title> = s.prefs.manual();
    // A cover the owner chose is never looked up.
    let chosen: std::collections::HashSet<String> =
        glass_core::decode(s.prefs.get("games_covers"), 2)
            .into_iter()
            .map(|r| r[0].clone())
            .collect();
    std::thread::spawn(move || {
        let v = crate::scan::all(&folders);
        let todo: Vec<games::Game> = v
            .iter()
            .chain(&manual)
            .filter(|t| t.cover.is_none() && !chosen.contains(&t.key))
            .map(coverless)
            .collect();
        // Without it the next open only waits for its own scan.
        let _ = model::save_library(&library, &v);
        if tx.send(Msg::Scanned(tag, v)).is_err() || todo.is_empty() {
            return;
        }
        let Some(dir) = covers_dir() else { return };
        // Covers fetched before show at once; the rest come from SteamGridDB, as V1 did on
        // every open (no key, offline or nothing found: the placeholder stays).
        let (old, new): (Vec<_>, Vec<_>) = todo
            .into_iter()
            .partition(|g| crate::covers::cached(g, &dir).is_some());
        for list in [old, new] {
            let v: Vec<(String, String)> = list
                .iter()
                .filter_map(|g| Some((g.key.clone(), crate::covers::auto(g, &dir)?)))
                .collect();
            if !v.is_empty() && tx.send(Msg::Covers(tag, v)).is_err() {
                return;
            }
        }
    });
}
/// What a cover is looked up by.
fn coverless(t: &Title) -> games::Game {
    games::Game {
        key: t.key.clone(),
        name: t.name.clone(),
        location: String::new(),
        cover: None,
    }
}
/// The library the last scan found, with the covers fetched for it, or `looking`.
fn remember(s: &mut State, library: &std::path::Path, covers: Option<PathBuf>) {
    match model::load_library(library) {
        Some(v) => s.rescanned(v),
        None => s.looking = true,
    }
    s.refresh();
    if let Some(dir) = covers {
        let found: Vec<_> = (s.titles.iter().filter(|t| t.cover.is_none()))
            .filter_map(|t| Some((t.key.clone(), crate::covers::cached(&coverless(t), &dir)?)))
            .collect();
        s.found.extend(found);
        s.refresh();
    }
}
/// Where downloaded and chosen covers live.
fn covers_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"GlassV2\Games\covers"))
}
/// The owner's animation switches (`anim`, `anim_<id>`, speeds, styles, `reduce_motion`, ...),
/// read-only from the shared V2 settings (`glass_core::shared`, V1 imported once), plus Windows' animation
/// setting, battery and a game in front. Every motion here goes through `Motion::resolve`.
#[derive(Clone, Default)]
pub struct Anim {
    keys: HashMap<String, String>,
    windows: bool,
    battery: bool,
    game: bool,
}
impl Anim {
    pub fn parse(text: &str) -> HashMap<String, String> {
        text.trim_start_matches('\u{feff}')
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_owned()))
            .filter(|(k, _)| Self::ours(k))
            .collect()
    }
    fn ours(k: &str) -> bool {
        k.starts_with("anim") || k == "reduce_motion"
    }
    pub fn load() -> Self {
        let mut a = Self {
            keys: glass_core::shared()
                .map(|s| s.selected(Self::ours).into_iter().collect())
                .unwrap_or_default(),
            ..Self::default()
        };
        a.refresh();
        a
    }
    /// Battery, Windows' setting and a game in front change while the window is open.
    pub fn refresh(&mut self) {
        self.windows = glass_ui::windows_motion().unwrap_or(true);
        self.battery = glass_sys::status::power().is_ok_and(|p| p.ac == Some(false));
        // The game gate, not raw fullscreen: the Games window in front is not a game (V1).
        self.game = glass_sys::desktop::game_holds_screen();
    }
    /// `id`: `windows` (window, sheets, list changes), `buttons` (hover lift, press),
    /// `switches` (switch knobs, segmented pills), `scroll`, `dock_launch` (the launch bounce).
    pub fn get(&self, preset: Preset, id: &str) -> Motion {
        Motion::resolve(
            preset,
            id,
            |k| self.keys.get(k).map(String::as_str),
            self.windows,
            self.battery,
            self.game,
        )
    }
}
/// How far a held button sinks (motion standard): round 32 px icons 0.94, buttons, chips
/// and rows 0.96 (cards have their own lift).
fn press_depth(id: usize) -> f32 {
    if matches!(id, ui::CLOSE | ui::GEAR) {
        0.94
    } else {
        0.96
    }
}
/// `top` drawn over an opaque `bottom`, opaque: the native box can't be translucent.
/// Which switch a tree change animates: controls that glide obey "Switches".
fn glide(id: usize) -> &'static str {
    let switch = id == ui::LAYOUT
        || (ui::SORT..ui::SORT + 3).contains(&id)
        || (ui::CHIP..ui::CHIP + 3).contains(&id)
        || (ui::SET_SORT..ui::SET_SORT + 3).contains(&id)
        || (ui::ON..ui::ON + 2).contains(&id)
        || id == ui::SAME
        || ui::picked(id).is_some()
        || [ui::SHOW_HIDDEN, ui::LEARN, ui::FAV, ui::HIDE].contains(&id);
    if switch { "switches" } else { "windows" }
}
type Covers = crate::covers::Cache;
/// Covers that join the grid per frame. The graphics driver keeps the upload memory of the
/// most pixels ever sent in one go (for the life of the process), so they go a few at a time.
const REVEAL: usize = 4;
fn cache(tx: &mpsc::Sender<Msg>) -> Covers {
    let done = tx.clone();
    Covers::new(
        1.,
        rows_at(0., 1.),
        Box::new(move |k, p, b| {
            let _ = done.send(Msg::Cover(k, p, b));
        }),
    )
}
const PLATE: Plate = Plate(crate::WINDOW);
/// The Games window stands: another start of Games closes it.
pub fn is_open() -> bool {
    PLATE.is_open()
}
/// The window's first frame (its words and the places of its pictures), shown by the running
/// shell while the window's own process starts and builds its graphics device: half a second
/// with nothing on screen. It stands where the window will, which takes over there. `show` false
/// only builds it, to have the glass ready.
pub fn plate(ui: &Ui, show: bool, stopped: &dyn Fn() -> bool) -> Result<()> {
    if show && PLATE.is_open() {
        return Ok(());
    }
    let previous = glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Games));
    let result = plate_here(ui, show, stopped);
    glass_sys::tint::draw_as(previous);
    result
}
/// The plate never has a play circle: the window shows one under the pointer (`Window::bind`
/// hides the rest), and nothing follows the pointer here.
fn plate_tree(ui: &Ui, t: &Theme, s: &State, places: &Covers) -> Result<glass_ui::Node> {
    Ok(build_with(ui, t, s, places, false)?.0)
}
fn plate_here(ui: &Ui, show: bool, stopped: &dyn Fn() -> bool) -> Result<()> {
    let dir = games_dir()?;
    let mut s = State::new(open_prefs(&dir)?, vec![], false, now());
    remember(&mut s, &dir.join("library.txt"), covers_dir());
    let mut theme = Theme::new(glass_ui::Tone::windows().ground(), 0, false);
    let covers = places(&s);
    let tree = plate_tree(ui, &theme, &s, &covers)?;
    let mut host = ui.host(Kind::Popup, &tree, 0, false)?;
    let scale = host.scale();
    let [x, y] = origin(ui::W, ui::H, scale);
    host.place([x, y], ui::RADIUS, 0)?;
    if !show || PLATE.arriving() {
        return Ok(());
    }
    let [w, h] = [ui::W, ui::H].map(|v| (v as f32 * scale) as i32);
    theme = Theme::new(glass_ui::tone_at([x, y, w, h], scale).ground(), 0, false);
    host.set_tree(plate_tree(ui, &theme, &s, &covers)?)?;
    host.prepare_lens();
    let mut anim = Anim::load();
    let m = anim.get(Preset::Default, "windows");
    let Some(opening) = PLATE.open(&mut host, ui::ROOT, OPEN, m)? else {
        return Ok(());
    };
    let mut input = Input::default();
    if plate::hold(&mut host, &mut input, opening, stopped)? {
        // No window came: it leaves as the window does.
        anim.refresh();
        let m = anim.get(Preset::Default, "windows");
        let done = host.batched(|h| h.transition(ui::ROOT, CLOSE, true, m))?;
        while !done.finished() {
            while input.poll(&mut host, &[])?.is_some() {}
            Input::wait(&host, done.left())?;
        }
    }
    Ok(())
}
fn games_dir() -> Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").ok_or("no local folder")?;
    Ok(PathBuf::from(local).join(r"GlassV2\Games"))
}
fn open_prefs(dir: &std::path::Path) -> Result<Prefs> {
    let v1 = std::path::Path::new(glass_core::V1_SETTINGS);
    Ok(Prefs::open(dir, Some(v1))?)
}
/// The first screen with every picture still on its way.
fn places(s: &State) -> Covers {
    let mut covers = Covers::places(1., visible_rows(s, 0., 1.));
    want(&mut covers, s);
    covers
}
/// The covers of the first screen, asked for before there is a window.
fn first_covers(s: &State, tx: &mpsc::Sender<Msg>, scale: f32) -> Covers {
    let mut covers = cache(tx);
    covers.scale = scale;
    covers.rows = visible_rows(s, 0., 1.);
    want(&mut covers, s);
    covers
}
/// The longest the first frame waits for a picture still being read (a slow or sleeping disk).
const PICTURES: Duration = Duration::from_millis(150);
/// Puts every picture of the first screen in the first frame, not only `REVEAL` of them: they
/// are read since before there was a window. The other messages are for the loop.
fn ready(covers: &mut Covers, rx: &mpsc::Receiver<Msg>) -> Vec<Msg> {
    let (mut later, until) = (vec![], Instant::now() + PICTURES);
    loop {
        // (what has arrived already is taken without a wait)
        let left = match covers.waiting() {
            0 => Duration::ZERO,
            _ => until.saturating_duration_since(Instant::now()),
        };
        match rx.recv_timeout(left) {
            Ok(Msg::Cover(k, p, b)) => {
                covers.arrived(k, p, b);
            }
            Ok(m) => later.push(m),
            Err(_) => break,
        }
    }
    covers.reveal(usize::MAX);
    later
}
/// The window's ears go when it closes; sessions carry on and offers wait for the next one.
struct Quiet;
impl Drop for Quiet {
    fn drop(&mut self) {
        crate::session::listen(None);
    }
}
/// Grid rows on screen at scroll offset `pos` (px), plus one below, and one above once scrolled.
pub fn rows_at(pos: f32, scale: f32) -> std::ops::Range<usize> {
    let top = (pos / scale).max(0.);
    let first = ((top - 8.).max(0.) / ui::ROW as f32) as usize;
    let last = ((top + ui::VIEW_H as f32 - 8.).max(0.) / ui::ROW as f32) as usize;
    first.saturating_sub(1)..last + 2
}
fn visible_rows(s: &State, pos: f32, scale: f32) -> std::ops::Range<usize> {
    if !s.compact() {
        return rows_at(pos, scale);
    }
    let top = (pos / scale - 8.).max(0.) as u32;
    (top / ui::LIST_ROW).saturating_sub(1) as usize
        ..((top + ui::VIEW_H) / ui::LIST_ROW + 2) as usize
}
/// The covers the screen shows now: games in the realised rows, and an open game sheet's.
fn wanted(s: &State, rows: &std::ops::Range<usize>) -> Vec<(String, Option<String>)> {
    let visible = s.visible();
    let range = rows.start * s.cols()..(rows.end * s.cols()).min(visible.len());
    let mut out: Vec<(String, Option<String>)> = visible
        .get(range)
        .unwrap_or_default()
        .iter()
        .map(|t| (t.key.clone(), t.cover.clone()))
        .collect();
    // The library's, also behind a search that hides it: it is there when the search is cleared.
    if !s.compact()
        && rows.start == 0
        && let Some(t) = ui::hero_for(&s.library(), s.pin())
    {
        // A chosen banner is a new path, so the open window decodes it; a deleted file
        // falls back to the automatic art.
        let chosen = s
            .prefs
            .hero(&t.key)
            .filter(|f| f.starts_with("fixture:") || std::path::Path::new(f).is_file())
            .map(|f| format!("wide:{f}"));
        out.insert(
            0,
            (
                format!("hero:{}", t.key),
                chosen.or_else(|| t.cover.clone()),
            ),
        );
    }
    if let Some(Sheet::Game { key, .. } | Sheet::Profile { key, .. }) = &s.sheet
        && let Some(t) = s.title(key)
        && !out.iter().any(|(k, _)| k == key)
    {
        out.push((t.key.clone(), t.cover.clone()));
    }
    out
}
fn want(c: &mut Covers, s: &State) {
    let w = wanted(s, &c.rows);
    let w: Vec<(&str, Option<&str>)> = w.iter().map(|(k, p)| (k.as_str(), p.as_deref())).collect();
    c.want(&w);
}
fn folder_top(tree: &glass_ui::Node) -> Option<u32> {
    crate::edit::bounds(tree, ui::FOLDER_VIEW).map(|r| r[1].max(0) as u32)
}
fn build(ui: &Ui, t: &Theme, s: &State, c: &Covers) -> Result<(glass_ui::Node, Vec<usize>)> {
    build_with(ui, t, s, c, true)
}
/// `play`: every cover has its play circle, for a window that fades them (`Window::bind`).
fn build_with(
    ui: &Ui,
    t: &Theme,
    s: &State,
    c: &Covers,
    play: bool,
) -> Result<(glass_ui::Node, Vec<usize>)> {
    let visible = s.visible();
    let cover = |g: &Title| c.get(&g.key);
    let flying = s.flying.as_ref().and_then(|f| {
        Some(ui::Flyer {
            id: f.id,
            at: f.at,
            art: c.get(&f.key)?,
            home: f.home,
        })
    });
    let flown = flying.as_ref().is_some_and(|f| !f.home);
    let grid = ui::Grid {
        compact: s.compact(),
        pinned: s.pin(),
        titles: &visible,
        counts: s.counts(),
        sort: s.sort(),
        filter: s.filter,
        now: s.now,
        cover: &cover,
        loading: &|key| c.loading(key),
        looking: s.looking,
        play: &|_| play,
        rows: c.rows.clone(),
        recent: &model::recent(&s.titles),
        banner: ui::hero_for(&visible, s.pin()).and_then(|g| c.get(&format!("hero:{}", g.key))),
        problem: s.problem(),
        getting: s.getting.as_deref(),
        query: &s.query,
        flying,
    };
    let thumb = |k: &str| c.get(k);
    let folders: Vec<String> = s.prefs.set_of("games_folders").into_iter().collect();
    let sheet = match &s.sheet {
        None => None,
        Some(Sheet::Covers {
            key,
            wide,
            loading,
            loaded,
            options,
            pick,
            ..
        }) => Some(ui::covers(
            ui,
            t,
            s.title(key).map_or("", |g| g.name.as_str()),
            options,
            *pick,
            *wide,
            art_note(*loading, s.saved_key, *loaded),
            s.problem(),
        )?),
        Some(Sheet::Add {
            fields,
            focus,
            error,
            cover,
            old,
        }) => {
            let f = [fields[0].as_str(), fields[1].as_str(), fields[2].as_str()];
            Some(ui::add_game(
                ui,
                t,
                &ui::AddView {
                    fields: f,
                    focus: *focus,
                    cover: None,
                    chosen: cover.as_deref(),
                    editing: old.is_some(),
                    error,
                },
            )?)
        }
        Some(Sheet::Settings { key }) => {
            let key = match key {
                KeyEntry::Missing => Key::Missing,
                KeyEntry::Saved => Key::Saved,
                KeyEntry::Editing(v) => Key::Editing(v),
            };
            let view = ui::SettingsView {
                sort: s.sort(),
                show_hidden: s.prefs.on("games_showhidden"),
                learn: s.learn(),
                folders: &folders,
                key,
                ignored: s.prefs.set_of("games_ignored").len(),
                status: &s.status,
            };
            Some(ui::settings(ui, t, &view)?)
        }
        Some(Sheet::Game { key, args, focus }) => match s.title(key) {
            Some(g) => Some(ui::game(
                ui,
                t,
                &ui::GameView {
                    pinned: s.pin() == key,
                    title: g,
                    cover: thumb(key),
                    args,
                    focus: *focus,
                    takes_options: g.takes_options(),
                    when: &s.when(g),
                    change: g.watchable(),
                    getting: s.getting.as_ref() == Some(key),
                    now: s.now,
                    flown,
                    moments: (s.moments.as_ref())
                        .filter(|m| m.0 == *key)
                        .map(|m| m.1.as_deref()),
                },
            )?),
            None => None,
        },
        Some(Sheet::Profile { key, on }) => match s.title(key) {
            Some(g) => {
                let profile = s.prefs.profile(key);
                let side = &profile[*on];
                let known = s.prefs.exe(g).is_some();
                Some(ui::profile(
                    ui,
                    t,
                    &ui::ProfileView {
                        name: &g.name,
                        profile: &profile,
                        on: *on,
                        plans: &s.plans,
                        rates: &s.rates_for(side),
                        note: ui::cap_note(side, known, s.prefs.on("games_cap_admin")),
                    },
                )?)
            }
            None => None,
        },
    };
    ui::window(ui, t, &grid, sheet)
}
fn origin(w: u32, h: u32, scale: f32) -> [i32; 2] {
    let r = glass_sys::desktop::work_area().unwrap_or_default();
    let (pw, ph) = ((w as f32 * scale) as i32, (h as f32 * scale) as i32);
    [
        r.left + (r.right - r.left - pw) / 2,
        r.top + (r.bottom - r.top - ph) / 2,
    ]
}
/// Window open: scale 0.96 -> 1 and fade in 160 ms (the spec's window class).
const OPEN: Appear = Appear {
    ms: 160.,
    ..Appear::ENTER
};
/// Window close: fade and shrink to 0.96 in 150 ms on the leave curve.
const CLOSE: Appear = Appear {
    ms: 150.,
    scale: 0.96,
    ..Appear::EXIT
};
/// The learn card goes back up the way it came and fades.
const TOAST_OUT: Appear = Appear {
    ms: 200.,
    offset: [0., -16.],
    ..Appear::EXIT
};
impl Window<'_> {
    fn bind(&mut self, s: &State, rows: &std::ops::Range<usize>) -> Result<()> {
        let live = s.cards(rows);
        let host = &self.host;
        let same = |id: usize, v: &ContainerVisual| host.layer(id).is_ok_and(|l| l == v);
        self.lifts
            .retain(|id, (v, _)| live.contains(id) && same(id + ui::LIFT, v));
        self.plays.retain(|id, _| self.lifts.contains_key(id));
        self.presses.retain(|id, (v, _)| same(*id, v));
        for id in live {
            if self.lifts.contains_key(&id) {
                continue;
            }
            if let (Ok(lift), Ok(play), Ok(v)) = (
                self.host.anchored(id + ui::LIFT, [0.5, 0.42]),
                self.host.anchored(id + ui::PLAY, [0.5, 0.5]),
                self.host.layer(id + ui::LIFT),
            ) {
                if self.hover != Some(id) {
                    self.host.seed(id + ui::PLAY, 1., 0.)?;
                }
                self.lifts.insert(id, (v.clone(), lift));
                self.plays.insert(id, play);
            }
        }
        Ok(())
    }
    /// Note where the grid's cards are, before the tree goes to the host.
    fn locate(&mut self, s: &State, tree: &glass_ui::Node, rows: &std::ops::Range<usize>) {
        self.solid = ui::SOLID.iter().filter_map(|&k| tree.rect_of(k)).collect();
        self.covers_at.clear();
        if s.compact() {
            return;
        }
        for id in s.cards(rows) {
            if let Some(at) = tree.rect_of(id) {
                self.covers_at.insert(id, at);
            }
        }
    }
    /// "Game covers": lean the hovered cover toward the pointer (window DIP). None when
    /// `id` is no grid cover or its motion is off.
    /// shortcut: a cover scrolling under a still pointer keeps its angle until it moves.
    fn lean_to(&mut self, id: usize, [px, py]: [f32; 2]) -> Result<Option<[f32; 2]>> {
        let m = self.anim.get(Preset::Press, "cover_tilt");
        let Some(&[x, y, ..]) = self.covers_at.get(&id) else {
            return Ok(None);
        };
        if !m.live || !self.lifts.contains_key(&id) {
            return Ok(None);
        }
        let scroll = self.grid() / self.host.scale();
        let [rx, ry] = lean([px - x as f32, py + scroll - y as f32]);
        self.host.tilt(id + ui::LIFT, rx, ry, m)?;
        Ok(Some([rx, ry]))
    }
    fn hover(&mut self, next: Option<usize>) -> Result<()> {
        Hover {
            lifts: &mut self.lifts,
            plays: &self.plays,
            hover: &mut self.hover,
            anim: &self.anim,
            close: self.close,
        }
        .to(&mut self.host, next)
    }
    /// Spring the held button back: released after the pointer moved > 3 px, or cancelled.
    fn let_go(&mut self) -> Result<()> {
        match self.held {
            Some(id) => self.press(id, false),
            None => Ok(()),
        }
    }
    fn press(&mut self, id: usize, down: bool) -> Result<()> {
        if !sinks(id) {
            return Ok(());
        }
        let m = self.anim.get(Preset::Press, "buttons");
        self.held = if down {
            Some(id)
        } else {
            self.held.filter(|&h| h != id)
        };
        if let Some((_, l)) = self.lifts.get_mut(&id) {
            let s = self.host.scale();
            return {
                let _: () = if down {
                    l.target([0., -2. * s], [0.97, 0.97], m)?
                } else if self.hover == Some(id) {
                    l.target([0., -4. * s], [1.03, 1.03], m)?
                } else {
                    l.target([0., 0.], [1., 1.], m)?
                };
                Ok(())
            };
        }
        if !self.presses.contains_key(&id)
            && let (Ok(t), Ok(v)) = (self.host.anchored(id, [0.5, 0.5]), self.host.layer(id))
        {
            self.presses.insert(id, (v.clone(), t));
        }
        if let Some((_, t)) = self.presses.get_mut(&id) {
            t.press(if down { press_depth(id) } else { 1. }, m)?;
        }
        Ok(())
    }
    /// The Dock's launch hop, unless "App launch" is off, motion is reduced or simplified:
    /// keyframed on the compositor (up 22, down, up 12, rest on the hover lift).
    /// True if the card hops (for `HOP`).
    fn launch_bounce(&mut self, id: usize) -> bool {
        let m = self.anim.get(Preset::Bouncy, "dock_launch");
        if !m.live || !self.lifts.contains_key(&id) {
            return false;
        }
        let s = self.host.scale();
        let rest = if self.hover == Some(id) { -4. * s } else { 0. };
        if let Some((_, l)) = self.lifts.get_mut(&id) {
            let keys = [
                ([0., -22. * s], 220.),
                ([0., 0.], 470.),
                ([0., -12. * s], 680.),
                ([0., rest], HOP.as_millis() as f32),
            ];
            let _ = l.hop(&keys, m);
        }
        true
    }
}
/// The launch hop's length.
const HOP: Duration = Duration::from_millis(900);
/// What a hover change touches, apart from the host: the typing loop holds the host.
struct Hover<'a> {
    lifts: &'a mut HashMap<usize, (ContainerVisual, Transform)>,
    plays: &'a HashMap<usize, Transform>,
    hover: &'a mut Option<usize>,
    anim: &'a Anim,
    /// The close button's resting fill.
    close: u32,
}
impl Hover<'_> {
    fn to(&mut self, host: &mut Host, next: Option<usize>) -> Result<()> {
        let snappy = self.anim.get(Preset::Snappy, "buttons");
        let scale = host.scale();
        if let Some(old) = self.hover.take() {
            if let Some((_, l)) = self.lifts.get_mut(&old) {
                let m = self.anim.get(Preset::Press, "cover_tilt");
                host.tilt(old + ui::LIFT, 0., 0., m)?;
                host.tint(old + ui::SHADE, 0, snappy)?;
                l.target([0., 0.], [1., 1.], snappy)?;
            }
            if let Some(p) = self.plays.get(&old) {
                p.opacity(0., snappy)?;
            }
            if old == ui::CLOSE {
                host.tint(ui::CLOSE, self.close, snappy)?;
            }
            // Not `?`: its sheet may have closed under the pointer.
            if let Some(plate) = ui::hover_plate(old) {
                let _ = host.tint_to(plate, 0, 200., glass_ui::Curve::Out, snappy);
            }
        }
        if let Some(id) = next {
            if let Some((_, l)) = self.lifts.get_mut(&id) {
                host.tint(id + ui::SHADE, 0x33000000, snappy)?;
                l.target([0., -4. * scale], [1.03, 1.03], snappy)?;
            }
            if let Some(p) = self.plays.get(&id) {
                p.opacity(1., snappy)?;
            }
            if id == ui::CLOSE {
                host.tint(ui::CLOSE, 0xffff5f57, snappy)?;
            }
            // The close button's resting fill is the control's own wash.
            if let Some(plate) = ui::hover_plate(id) {
                let _ = host.tint_to(plate, self.close, 100., glass_ui::Curve::Out, snappy);
            }
        }
        *self.hover = next;
        Ok(())
    }
}

/// Open the Games window. `fixture`: synthetic library, inert launches, no file or key writes.
/// Runs `load` whenever the settings folder changes, while the window is open.
fn level_watch(
    dir: Option<std::path::PathBuf>,
    load: impl FnMut() + Send + 'static,
) -> Option<glass_sys::preview::Changes> {
    dir.and_then(|d| glass_sys::preview::Changes::new(&d, load).ok())
}
pub fn run(fixture: bool) -> Result<()> {
    // Its own process: read the Glass slider and glass level (the shell's load is not shared).
    glass_sys::tint::load();
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Games));
    let tone = glass_ui::Tone::windows().ground();
    // Its cards thin with the glass, so a moved slider makes it again.
    let theme = std::cell::RefCell::new(Theme::new(tone, 0, false));
    let dir = games_dir()?;
    let (prefs, scanned) = if fixture {
        (
            Prefs::memory(&[
                (
                    "games_folders",
                    r"D:\Games|D:\Emulators|E:\Indie builds|F:\Game jams",
                ),
                ("games_ignored", "manual:x|manual:y"),
            ]),
            pictures::titles(),
        )
    } else {
        (
            open_prefs(&dir)?,
            // `remember` fills it; a worker looks at the stores and folders again.
            vec![],
        )
    };
    let mut s = State::new(
        prefs,
        scanned,
        fixture,
        if fixture { pictures::NOW } else { now() },
    );
    // Workers post to `tx`; one small thread forwards each message and wakes the UI thread,
    // so an idle window sleeps until something happens instead of polling.
    let (tx, inbox) = mpsc::channel::<Msg>();
    let (forward, rx) = mpsc::channel::<Msg>();
    let wake = glass_sys::preview::wake();
    std::thread::spawn(move || {
        for m in inbox {
            if forward.send(m).is_err() {
                break;
            }
            wake();
        }
    });
    let library = dir.join("library.txt");
    if !fixture {
        remember(&mut s, &library, covers_dir());
    }
    // Read while the graphics device and the window are made, which takes longer.
    let percent = glass_sys::preview::display().percent;
    let mut covers = first_covers(&s, &tx, percent as f32 / 100.);
    let ui = Ui::new()?;
    let (tree, keys) = build(&ui, &theme.borrow(), &s, &covers)?;
    let anim = Anim::load();
    let mut host = ui.host(Kind::Popup, &tree, 0, false)?;
    covers.scale = host.scale();
    let _quiet = Quiet;
    let [x, y] = origin(ui::W, ui::H, host.scale());
    host.place([x, y], ui::RADIUS, 0)?;
    // The shell's glass, out of the picture this window's own is cut from.
    let plate = if fixture {
        None
    } else {
        PLATE.announce(host.hwnd());
        PLATE.take()
    };
    // Dark or light from what is behind it, before the first frame; it stays while open.
    let tone = if fixture {
        tone
    } else {
        let [w, h] = [ui::W, ui::H].map(|v| (v as f32 * host.scale()) as i32);
        glass_ui::tone_at([x, y, w, h], host.scale()).ground()
    };
    theme.replace(Theme::new(tone, 0, false));
    let mut w = Window::new(host, keys, theme.borrow().control, anim.clone());
    // `lean_to` decides; a move costs one pass of this loop.
    w.input.report_moves(true);
    let redraw = |w: &mut Window, s: &State, covers: &Covers, animate: bool| -> Result<()> {
        let (tree, keys) = build(&ui, &theme.borrow(), s, covers)?;
        let folders = folder_top(&tree);
        w.dismissed = still_dismissed(w.dismissed, s.sheet.as_ref());
        w.field = s
            .editing()
            .and_then(|(id, ..)| crate::edit::bounds(&tree, id).map(|r| (id, r)));
        w.locate(s, &tree, &covers.rows);
        w.sheet_cover = tree.rect_of(ui::SHEET_COVER);
        let moved = w.moved(&tree);
        if animate {
            let m = w
                .anim
                .get(Preset::Default, std::mem::replace(&mut w.glide, "windows"));
            w.host.animate_tree(tree, m)?;
            w.hop(&moved)?;
        } else {
            w.host.set_tree(tree)?;
        }
        w.keys = keys;
        w.band(s.sheet.as_ref(), folders, 0)?;
        w.edges();
        w.bind(s, &covers.rows)
    };
    // Covers that are ready are in the first frame; the others fade in. Over the shell's glass
    // the first frame is what stands there, with no wait, and every cover fades in.
    let mut later = match plate {
        None => ready(&mut covers, &rx),
        Some(_) => vec![],
    };
    redraw(&mut w, &s, &covers, false)?;
    if plate.is_none() {
        w.host.transition(
            ui::ROOT,
            OPEN,
            false,
            w.anim.get(Preset::Default, "windows"),
        )?;
    }
    let focus = w.host.show_menu()?;
    if let Some(plate) = plate {
        plate::ask_aside(plate, false);
        plate::end(plate)?;
    }
    if !fixture {
        crate::sys::ask_on_close(w.host.hwnd());
        // A second start finds it by this name and closes it.
        crate::sys::name_window(w.host.hwnd(), crate::WINDOW);
        // The window stands: only now what its first frame does not show. The scan took the
        // disk and the processor from the pictures while the window was being made.
        glass_ui::flush_frame()?;
        scan(&mut s, &tx, library.clone());
        // Sessions outlive the window and tell it what changed while it is open.
        let tx = std::sync::Mutex::new(tx.clone());
        crate::session::listen(Some(Box::new(move |n| {
            let _ = tx
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .send(Msg::Session(n));
        })));
    }
    (s.saved_key, s.plans) = if fixture {
        (true, pictures::plans())
    } else {
        (crate::sys::key().is_some(), crate::sys::plans())
    };
    if fixture {
        s.rates = vec![60, 120];
    } else {
        let tx = tx.clone();
        std::thread::spawn(move || tx.send(Msg::Rates(crate::sys::rates())));
    }
    let mut sheet_open = false;
    // Which look for captures is the newest; an older worker stops.
    let looks = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    // One drag out per press.
    let mut dragged = false;
    let mut prompt: Option<(Host, Input, String)> = None;
    // A dismissed learn card runs its exit, then its host goes.
    let mut leaving: Option<(Host, glass_ui::Done)> = None;
    let mut version = glass_sys::tint::generation();
    // A game was started: the window leaves when its card has hopped.
    let mut closing: Option<Instant> = None;
    // The held press began on empty space: Enter and Space on it close nothing.
    let mut empty = false;
    let mut sheet_left: Option<Instant> = None;
    let _tint_watch = level_watch(
        (!fixture).then(glass_core::settings_dir).flatten(),
        glass_sys::tint::load,
    );
    'window: loop {
        let mut dirty = false;
        let current = glass_sys::tint::generation();
        let refreshed = std::mem::replace(&mut version, current) != current;
        if refreshed {
            theme.replace(Theme::new(tone, 0, false));
        }
        for m in std::mem::take(&mut later).into_iter().chain(rx.try_iter()) {
            match m {
                Msg::Covers(tag, v) if tag == s.scans => {
                    s.found.extend(v);
                    s.refresh();
                }
                Msg::Scanned(tag, v) if tag == s.scans => {
                    s.rescanned(v);
                    s.status = "Library is up to date".into();
                    let games: Vec<String> = s.titles.iter().map(|t| t.key.clone()).collect();
                    let chosen = s.keep_files();
                    let covers_dir = dir.join("covers");
                    std::thread::spawn(move || crate::covers::tidy(&covers_dir, &games, &chosen));
                    // Saved by the shell; asked now that the library says what is known.
                    if !fixture
                        && prompt.is_none()
                        && s.learn()
                        && let Some(d) = crate::session::dir()
                        && let Ok(Some((exe, secs))) = crate::model::update(&d, |p| {
                            crate::session::take_offer(p, |exe, _| !s.listed(exe))
                        })
                    {
                        let _ = tx.send(Msg::Session(crate::session::Note::Offer(exe, secs)));
                    }
                }
                Msg::Scanned(..) | Msg::Covers(..) => continue,
                Msg::Cover(k, p, b) => {
                    // Shown a few per frame below. One that cannot be read is drawn now: its
                    // "no picture" sign, not an empty place.
                    dirty |= b.is_none();
                    covers.arrived(k, p, b);
                    continue;
                }
                Msg::Options(k, wide, files, options, loaded) => {
                    s.found_art(k, wide, files, options, loaded);
                }
                Msg::Own(k, wide, got) => match (&mut s.sheet, got) {
                    (
                        Some(Sheet::Covers {
                            key,
                            wide: open,
                            files,
                            options,
                            pick,
                            ..
                        }),
                        Some((file, b)),
                    ) if *key == k && *open == wide => {
                        // The chooser shows eight: the file takes the last place.
                        files.truncate(7);
                        options.truncate(7);
                        files.push(file);
                        options.push(b);
                        *pick = files.len() - 1;
                        s.status = "Picture from your PC selected".into();
                    }
                    (_, None) => {
                        s.status = "Couldn't read the image. Choose an image under 8 MB".into();
                    }
                    _ => {}
                },
                Msg::Picked(kind, Some(path)) => match (&mut s.sheet, kind) {
                    (Some(Sheet::Add { fields, cover, .. }), Pick::Program) => {
                        if fields[0].is_empty() {
                            fields[0] = model::guess_name(&path);
                        }
                        fields[1] = path;
                        let _ = cover;
                    }
                    (Some(Sheet::Add { cover, .. }), Pick::Picture) => *cover = Some(path),
                    (Some(Sheet::Covers { key, wide, .. }), Pick::Picture) => {
                        let (tx, key, covers_dir) = (tx.clone(), key.clone(), dir.join("covers"));
                        let wide = *wide;
                        let size = option_size(covers.scale, wide);
                        std::thread::spawn(move || {
                            let _com = glass_sys::status::Worker::new();
                            let got =
                                crate::covers::own(&key, std::path::Path::new(&path), &covers_dir)
                                    .ok()
                                    .and_then(|f| {
                                        let b = crate::sys::decode(&f, size.0, size.1, size.2);
                                        if b.is_none() {
                                            let _ = std::fs::remove_file(&f);
                                        }
                                        Some((f.to_string_lossy().into_owned(), b?))
                                    });
                            let _ = tx.send(Msg::Own(key, wide, got));
                        });
                    }
                    (_, Pick::Folder) if !s.prefs.set_of("games_folders").contains(&path) => {
                        let r = s.prefs.flip("games_folders", &path);
                        s.write(r);
                        scan(&mut s, &tx, library.clone());
                    }
                    _ => {}
                },
                Msg::Picked(_, None) => {}
                Msg::Moments(key, list) => s.found_moments(&key, list),
                Msg::Session(crate::session::Note::Changed) => {
                    // The session wrote the file: show its play time and last start.
                    if let Some(d) = crate::session::dir()
                        && let Ok(p) =
                            Prefs::open(&d, Some(std::path::Path::new(glass_core::V1_SETTINGS)))
                    {
                        s.prefs = p;
                        s.refresh();
                    }
                }
                Msg::Session(crate::session::Note::Failed) => {
                    closing = None;
                    if s.getting.take().is_some() {
                        s.sheet = None;
                    }
                    s.status = "Couldn't start the game".into();
                }
                Msg::Session(crate::session::Note::Started(missed)) => {
                    if s.started(&missed) {
                        closing = Some(Instant::now());
                    }
                }
                Msg::Rates(v) => s.rates = v,
                Msg::Session(crate::session::Note::GpuKept(gpu)) => {
                    let name = if gpu == 0 { "Eco" } else { "the RTX" };
                    s.status = format!("Couldn't give back {name}");
                }
                Msg::Session(crate::session::Note::Offer(exe, secs)) => {
                    let known = s.listed(&exe);
                    let windows = std::env::var("SystemRoot").unwrap_or_default();
                    if prompt.is_none()
                        && model::worth(
                            &exe,
                            u64::from(secs),
                            known,
                            &s.prefs.set_of("games_ignored"),
                            &windows,
                        )
                    {
                        let name = model::guess_name(&exe);
                        let (tree, _) = ui::learn_prompt(&ui, &theme.borrow(), &name, secs / 60)?;
                        let h = as_popup(|| {
                            let size = tree.size();
                            let mut h = ui.host(Kind::Bar, &tree, 0, false)?;
                            let r = glass_sys::desktop::work_area().unwrap_or_default();
                            let px = |v: f32| (v * h.scale()) as i32;
                            let at = [r.right - px(376.), r.top + px(16.)];
                            let [pw, ph] = [size.0, size.1].map(|v| px(v as f32));
                            h.place(at, 20., 0)?;
                            // Its own corner decides its look, not the window's.
                            if !fixture {
                                let s = h.scale();
                                let own = glass_ui::tone_at([at[0], at[1], pw, ph], s).ground();
                                let t = Theme::new(own, 0, false);
                                h.set_tree(ui::learn_prompt(&ui, &t, &name, secs / 60)?.0)?;
                            }
                            h.transition(
                                ui::ROOT,
                                Appear {
                                    ms: 220.,
                                    offset: [0., -16.],
                                    scale: 1.,
                                    ..Appear::ENTER
                                },
                                false,
                                w.anim.get(Preset::Default, "windows"),
                            )?;
                            h.show_inactive()?;
                            Ok(h)
                        })?;
                        prompt = Some((h, Input::default(), exe));
                    }
                }
                Msg::Status(text) => s.status = text,
            }
            dirty = true;
        }
        if covers.reveal(REVEAL) {
            dirty = true;
        }
        let mut events: Vec<(usize, Option<Event>)> = vec![];
        let mut typed = None;
        if let (Some((id, text, secret)), Some((fid, rect))) = (s.editing(), w.field)
            && id == fid
            && w.dismissed != Some(id)
            && Instant::now() >= w.calm
            && !dirty
            // A kept sheet must not take the keyboard back from the app now in front.
            && crate::sys::foreground_is_ours()
        {
            let theme = *theme.borrow();
            let bg = theme.edit_box();
            // Buttons behind the box keep their hover.
            let behind = std::cell::RefCell::new((
                &mut w.input,
                Hover {
                    lifts: &mut w.lifts,
                    plays: &w.plays,
                    hover: &mut w.hover,
                    anim: &w.anim,
                    close: w.close,
                },
            ));
            let (t, end) = crate::edit::type_in_with(
                &mut w.host,
                rect,
                "Text",
                &text,
                secret,
                bg,
                theme.ink,
                &Default::default(),
                &|host, msg| {
                    let (input, hover) = &mut *behind.borrow_mut();
                    // Cosmetic: a failed tint must not end typing.
                    let _ = input.pointer(host, &w.keys, msg, |host, e| {
                        if let Event::Hover(h) = e {
                            let _ = hover.to(host, h);
                        }
                        Ok(())
                    });
                },
            )?;
            use crate::edit::End;
            if matches!(end, End::Escape | End::Away | End::Left) {
                w.dismissed = Some(id);
            }
            typed = Some(s.edited(&t, end));
            events.push((0, None));
        }
        {
            let mut hosts: Vec<(&mut Input, &mut Host, &[usize])> =
                vec![(&mut w.input, &mut w.host, &w.keys)];
            let learn_keys = [ui::LEARN_ADD, ui::LEARN_LATER, ui::LEARN_NEVER];
            if let Some((h, i, _)) = &mut prompt {
                hosts.push((i, h, &learn_keys));
            }
            while let Some((which, e)) = Input::pump(&mut hosts)? {
                events.push((which, Some(e)));
            }
        }
        for (which, e) in events {
            // `None`: typing ended in the native box; its result takes the same path as a click.
            let effect = if let Some(e) = e {
                if which == 1 {
                    if let (Event::Activate(id), Some((_, _, exe))) = (e, &prompt) {
                        let exe = exe.clone();
                        if id == ui::LEARN_ADD {
                            let r = s
                                .prefs
                                .save_manual(None, &exe, &model::guess_name(&exe), "");
                            s.write(r);
                        } else if id == ui::LEARN_NEVER
                            && let Some(g) = games::manual([&exe, "x", ""])
                        {
                            let r = s.prefs.flip("games_ignored", &g.key);
                            s.write(r);
                        }
                        dismiss(&mut prompt, &mut leaving, &w.anim)?;
                        dirty = true;
                    } else if matches!(e, Event::Close) {
                        dismiss(&mut prompt, &mut leaving, &w.anim)?;
                    }
                    continue;
                }
                let asked = s.query.clone();
                let effect = match e {
                    Event::Close if s.sheet.is_some() => {
                        s.step_out();
                        Effect::Redraw
                    }
                    // shortcut: Alt+F4 looks like Esc here and clears first too; tell them apart
                    // in glass-ui if that bothers him.
                    Event::Close if !s.query.is_empty() => {
                        s.clear_search();
                        Effect::Redraw
                    }
                    Event::Close => Effect::Close,
                    Event::Hover(h) => {
                        let h = w.unless_away(h);
                        w.hover(h)?;
                        w.wash_under(&s, &covers)?;
                        if let Some(id) = h {
                            w.lean_to(id, w.input.position())?;
                        }
                        Effect::None
                    }
                    Event::Move(id) if w.away(id) => Effect::None,
                    Event::Move(id) => {
                        w.lean_to(id, w.input.position())?;
                        Effect::None
                    }
                    Event::Press(id) => {
                        dragged = false;
                        let left = sheet_left.map(|t| t.elapsed());
                        empty = arms(id, w.input.position(), &w.solid, left);
                        w.press(id, true)?;
                        Effect::None
                    }
                    Event::Drag(id, ..) if (ui::MOMENT..ui::MOMENT + 6).contains(&id) => {
                        if !std::mem::replace(&mut dragged, true)
                            && !fixture
                            && let Some(m) = s.moment(id - ui::MOMENT)
                        {
                            // Blocks until dropped; a copy, the file stays.
                            glass_sys::live::drag_out(w.host.hwnd(), &m.path);
                            w.let_go()?;
                        }
                        Effect::None
                    }
                    // Released after the pointer moved > 3 px, or cancelled: spring the held one back.
                    Event::Release(_) | Event::Cancel => {
                        empty = false;
                        w.let_go()?;
                        Effect::None
                    }
                    Event::Activate(ui::PAGE) if !std::mem::take(&mut empty) => Effect::None,
                    Event::Activate(id) => {
                        w.press(id, false)?;
                        w.glide = glide(id);
                        if w.dismissed == Some(id) {
                            w.dismissed = None;
                        }
                        if id == ui::LAYOUT
                            || (ui::CHIP..ui::CHIP + 3).contains(&id)
                            || (ui::SORT..ui::SORT + 3).contains(&id)
                        {
                            w.scroll_to_top()?;
                        }
                        if !s.query.is_empty() && s.sheet.is_none() {
                            // The next Space types, it does not press this again.
                            w.input.set_navigation_focus(None);
                        }
                        // An Enter that pressed it and is still held starts no game and does
                        // not press the next page's "Done".
                        s.entered |= crate::sys::enter_held();
                        s.act(id, false)
                    }
                    Event::Context(id) => s.act(id, true),
                    Event::Character(c) => {
                        if s.sheet.is_none() {
                            // Or Enter and Space would press what was clicked last.
                            w.input.set_navigation_focus(None);
                        }
                        s.type_char(c)
                    }
                    Event::Wheel(_, d) => {
                        // The card a returning cover is flying to moves away.
                        if s.flying.as_ref().is_some_and(|f| f.home) {
                            w.end_flight(&mut s, true)?;
                            dirty = true;
                        }
                        // The grid, or the folder list in settings; other sheets don't scroll.
                        if let Some(scroll) = w.input.scroller() {
                            scroll.wheel(
                                d as i32,
                                d % 120 != 0,
                                w.host.scale(),
                                w.anim.get(Preset::Default, "scroll"),
                            )?;
                        }
                        Effect::None
                    }
                    _ => Effect::None,
                };
                if s.query != asked {
                    w.scroll_to_top()?;
                }
                effect
            } else {
                typed.take().unwrap_or(Effect::None)
            };
            match effect {
                Effect::None => {}
                Effect::Close => break 'window,
                Effect::Redraw => dirty = true,
                // Already leaving: a second click must not start the game again.
                Effect::Launch(_) if closing.is_some() || s.getting.is_some() => {}
                Effect::Launch(key) if s.waits(&key) => {
                    if launch(&mut s, &key) {
                        s.getting = Some(key);
                    }
                    dirty = true;
                }
                Effect::Launch(key) => {
                    let mut hops = false;
                    // The card hops: never beside a second cover.
                    w.end_flight(&mut s, true)?;
                    if s.visible().iter().any(|t| t.key == key) {
                        hops = w.launch_bounce(ui::card(&key));
                        w.anim.refresh();
                    }
                    let started = launch(&mut s, &key);
                    closing = close_at(started, hops, Instant::now());
                    dirty = s.sheet.is_none() || s.fixture;
                }
                Effect::OpenFolder(folder) => {
                    // The window is topmost: it leaves so Explorer can be seen.
                    if !fixture
                        && std::path::Path::new(&folder).is_dir()
                        && crate::sys::launch(&folder, None, None)
                    {
                        break 'window;
                    }
                    if !fixture {
                        s.status = "Couldn't open the folder".into();
                        dirty = true;
                    }
                }
                Effect::OpenMoment(i) => {
                    // Its viewer comes to the front, so this window leaves as for any other app.
                    if !fixture
                        && let Some(m) = s.moment(i)
                        && !crate::sys::launch(&m.path.to_string_lossy(), None, None)
                    {
                        s.status = "Couldn't open the picture".into();
                        dirty = true;
                    }
                }
                Effect::Pick(kind) => {
                    if fixture {
                        s.status = "Preview: file pickers are off".into();
                    } else {
                        let tx = tx.clone();
                        let owner = w.host.hwnd().0 as isize;
                        let rx = crate::sys::pick(kind == Pick::Folder, owner);
                        std::thread::spawn(move || {
                            if let Ok(p) = rx.recv() {
                                let _ = tx.send(Msg::Picked(kind, p));
                            }
                        });
                    }
                }
                Effect::FindCovers(key, wide) => {
                    let size = option_size(covers.scale, wide);
                    let found = if fixture {
                        let options = (0..6)
                            .map(|i| art::cover(i + 3, size.0, size.1, size.2))
                            .collect();
                        let files = (0..6).map(|i| format!("fixture:{}", i + 3)).collect();
                        Some((files, options))
                    } else {
                        None
                    };
                    let game = s.title(&key).map(|t| games::Game {
                        location: t.location.clone(),
                        ..coverless(t)
                    });
                    if let Some(game) = game {
                        // The sheet opens at once and says it is looking.
                        s.sheet = Some(Sheet::Covers {
                            key,
                            wide,
                            loading: true,
                            loaded: true,
                            files: vec![],
                            options: vec![],
                            pick: 0,
                        });
                        dirty = true;
                        if let Some((files, options)) = found {
                            s.found_art(game.key, wide, files, options, true);
                        } else {
                            s.own_choice(&game.key, wide);
                            let chosen = s.chosen(&game.key, wide);
                            let (tx, covers_dir) = (tx.clone(), dir.join("covers"));
                            std::thread::spawn(move || {
                                let _com = glass_sys::status::Worker::new();
                                let (mut files, loaded) =
                                    crate::covers::find(&game, &covers_dir, wide);
                                crate::covers::as_chosen(&mut files, chosen.as_deref());
                                let (mut keep, mut options) = (vec![], vec![]);
                                for f in files {
                                    if let Some(b) = crate::sys::decode(&f, size.0, size.1, size.2)
                                    {
                                        keep.push(f.to_string_lossy().into_owned());
                                        options.push(b);
                                    }
                                }
                                let _ =
                                    tx.send(Msg::Options(game.key, wide, keep, options, loaded));
                            });
                        }
                    }
                }
                Effect::Rescan => {
                    if fixture {
                        s.rescanned(pictures::titles());
                        s.status = "Library is up to date".into();
                        dirty = true;
                    } else {
                        s.status = "Scanning…".into();
                        scan(&mut s, &tx, library.clone());
                    }
                }
                Effect::SaveKey(key) => {
                    let ok = fixture || crate::sys::save_key(&key);
                    s.saved_key |= ok;
                    s.sheet = Some(Sheet::Settings {
                        key: if ok {
                            KeyEntry::Saved
                        } else {
                            KeyEntry::Editing(key)
                        },
                    });
                    s.status = if ok {
                        "Key saved".into()
                    } else {
                        "That key wasn't saved; check it and try again".into()
                    };
                    dirty = true;
                }
            }
        }
        // After the events: a press and its release can arrive together.
        s.enter_released(crate::sys::enter_held());
        // V1 Deactivated: a click outside (another app comes to the front) closes it with its
        // exit. Its own pickers, typing box and cards are this process.
        let away = focus.lost() && !crate::sys::foreground_is_ours();
        if leaves(
            away,
            s.sheet.as_ref(),
            glass_sys::desktop::game_holds_screen,
        ) {
            break 'window;
        }
        if crate::sys::close_asked() || closing.is_some_and(|t| Instant::now() >= t) {
            break 'window;
        }
        // Rows follow the scroll: cards (and their covers) exist only for what is on screen.
        // The tracker wakes this loop on every position change (touch, pen, wheel glide):
        // no polling while it moves.
        if let Some(sc) = w.input.scroller() {
            sc.changed();
        }
        let pos = w.grid();
        let rows = visible_rows(&s, pos, w.host.scale());
        let shifted = rows != covers.rows;
        covers.rows = rows;
        let open = s.sheet.is_some();
        if w.landed() {
            w.end_flight(&mut s, false)?;
            dirty = true;
        }
        s.drop_moments();
        if let Some(key) = s.look.take() {
            use std::sync::atomic::Ordering::Relaxed;
            let mine = looks.fetch_add(1, Relaxed) + 1;
            if fixture {
                let list = pictures::moments(s.now, covers.scale);
                s.found_moments(&key, list);
            } else if let Some(name) = s.title(&key).map(|t| t.name.clone()) {
                let (tx, looks, scale) = (tx.clone(), looks.clone(), covers.scale);
                let sessions = s.prefs.sessions_of(&key);
                std::thread::spawn(move || {
                    let still = || looks.load(Relaxed) == mine;
                    let list = crate::sys::moments(&key, &name, &sessions, scale, still);
                    let _ = tx.send(Msg::Moments(key, list));
                });
            }
        }
        if dirty || shifted || refreshed {
            // Covers that arrived or changed are fetched before the frame that shows them.
            want(&mut covers, &s);
            w.plan_flight(&mut s, &covers, sheet_open)?;
            redraw(&mut w, &s, &covers, dirty)?;
            w.step_back(open)?;
            w.steer_flight(&mut s)?;
            if open && !sheet_open {
                let m = w.anim.get(Preset::Default, "windows");
                w.host.transition(ui::PANEL, SHEET_IN, false, m)?;
                w.host.stagger(ui::SCRIM, 0, false, m)?;
                if m.live || m.fade {
                    w.calm = Instant::now() + Duration::from_millis(450);
                }
            }
            w.wash_under(&s, &covers)?;
            if sheet_open && !open {
                sheet_left = Some(Instant::now());
            }
            sheet_open = open;
        }
        let mut wait = Duration::from_secs(60);
        if covers.queued() > 0 {
            wait = wait.min(Duration::from_millis(16));
        }
        // Kept open over another app: look for a game taking the screen.
        if away {
            wait = wait.min(Duration::from_millis(500));
        }
        if let Some(left) = w.landing() {
            wait = wait.min(left);
        }
        if let Some(t) = closing {
            wait = wait.min(t.saturating_duration_since(Instant::now()));
        }
        if let Some((_, done)) = &leaving {
            if done.finished() {
                leaving = None;
            } else {
                wait = wait.min(done.left());
            }
        }
        Input::wait(&w.host, wait)?;
    }
    // A game in front makes the exit instant.
    w.anim.refresh();
    let m = w.anim.get(Preset::Default, "windows");
    // On its way out: what opens over it reads what lies behind both.
    w.host.out_of_reads(true);
    let done = w.host.batched(|h| h.transition(ui::ROOT, CLOSE, true, m))?;
    dismiss(&mut prompt, &mut leaving, &w.anim)?;
    // The compositor's batch end decides when both exits are over (the pump is woken then).
    loop {
        while w.input.poll(&mut w.host, &[])?.is_some() {}
        let toast = leaving.as_ref().map_or(Duration::ZERO, |(_, d)| d.left());
        if done.finished() && toast.is_zero() {
            break;
        }
        Input::wait(&w.host, done.left().max(toast))?;
    }
    // A dropped host releases its layers and trims the device (glass-ui).
    drop((w, leaving, covers));
    Ok(())
}
/// Send the learn card off with its exit; it is dropped once that has run.
fn dismiss<'a>(
    prompt: &mut Option<(Host<'a>, Input, String)>,
    leaving: &mut Option<(Host<'a>, glass_ui::Done)>,
    anim: &Anim,
) -> Result<()> {
    if let Some((mut h, ..)) = prompt.take() {
        let m = anim.get(Preset::Default, "windows");
        let done = h.batched(|h| h.transition(ui::ROOT, TOAST_OUT, true, m))?;
        *leaving = Some((h, done));
    }
    Ok(())
}

/// Memory of the real window (hidden, nothing on screen) at 200 %: 150 made-up games with
/// generated covers, the soft edges and every lift bound, no wallpaper. The grid is scrolled to
/// the middle and the end, as the owner would. Measured against a warm glass-ui host, then over
/// 50 open/close cycles.
pub fn memory(report: &std::path::Path) -> Result<String> {
    const GAMES: usize = 150;
    let mb = |b: usize| b as f64 / 1048576.;
    let ui = Ui::new()?;
    let theme = Theme::new(0x30343c, 0, false);
    let settle = |host: &Host| -> Result<()> {
        let end = Instant::now() + Duration::from_millis(250);
        while Instant::now() < end {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(10))?;
        }
        Ok(())
    };
    // Warm: glass-ui's device, fonts and one material host, as any V2 surface has.
    let warm = {
        let tree = glass_ui::Node::leaf(320, 200, glass_ui::Paint::Empty)?
            .material(glass_ui::Material::default());
        ui.host(Kind::Popup, &tree, 200, false)?
    };
    settle(&warm)?;
    let base = glass_sys::sample()?;
    // Opens the window, scrolls it to the middle and the end, closes it. Returns the
    // largest sample while open and the covers held at the end.
    let open = || -> Result<((usize, usize), usize)> {
        let mut s = State::new(
            Prefs::memory(&[]),
            pictures::many(GAMES),
            true,
            pictures::NOW,
        );
        s.plans = pictures::plans();
        let (tx, rx) = mpsc::channel::<Msg>();
        let mut covers = cache(&tx);
        let (tree, keys) = build(&ui, &theme, &s, &covers)?;
        let host = ui.host(Kind::Popup, &tree, 200, false)?;
        covers.scale = host.scale();
        let mut w = Window::new(
            host,
            keys,
            theme.control,
            Anim {
                windows: true,
                ..Anim::default()
            },
        );
        let mut peak = (0, 0);
        for step in 0..3 {
            if step > 0 {
                let scroll = w.input.scroller().ok_or("no scroller")?;
                let to = scroll.limit() * step as f32 / 2.;
                scroll.drag_to(to)?;
                covers.rows = rows_at(to, w.host.scale());
            }
            fill(&mut covers, &s, &rx);
            // As the window does: a few covers per frame.
            while covers.reveal(REVEAL) {
                let (tree, keys) = build(&ui, &theme, &s, &covers)?;
                w.host.set_tree(tree)?;
                w.keys = keys;
                Input::pump(&mut [])?;
                Input::wait(&w.host, Duration::from_millis(16))?;
            }
            let (tree, keys) = build(&ui, &theme, &s, &covers)?;
            w.host.set_tree(tree)?;
            w.keys = keys;
            w.band(None, None, 0)?;
            w.edges();
            w.bind(&s, &covers.rows)?;
            settle(&w.host)?;
            let now = glass_sys::sample()?;
            if now.private_working_set > peak.0 {
                peak = (now.private_working_set, now.private_commit);
            }
        }
        Ok((peak, covers.len()))
    };
    let (opened, held) = open()?;
    // Closed samples after 2 s: the driver retires a closed window's allocations lazily.
    for _ in 0..8 {
        settle(&warm)?;
    }
    let closed = glass_sys::sample()?;
    let mut cycles = vec![];
    for i in 2..=50 {
        open()?;
        if [10, 25, 50].contains(&i) {
            for _ in 0..8 {
                settle(&warm)?;
            }
            cycles.push(glass_sys::sample()?.private_working_set);
        }
    }
    let d = |v: usize, from: usize| mb(v) - mb(from);
    let text = format!(
        "games-window memory (hidden, 200 %, {GAMES} games, generated covers, scrolled top / middle / end, no wallpaper)\n\
         warm glass-ui host: private working set {:.1} MB, private commit {:.1} MB\n\
         window open (largest of the three scroll positions): {:+.1} MB working set, {:+.1} MB commit over warm ; covers held at the end: {held}\n\
         2 s after closing: {:+.1} MB (goal: within +8 MB)\n\
         after 10 / 25 / 50 open/close cycles: {}\n",
        mb(base.private_working_set),
        mb(base.private_commit),
        d(opened.0, base.private_working_set),
        d(opened.1, base.private_commit),
        d(closed.private_working_set, base.private_working_set),
        cycles
            .iter()
            .map(|c| format!("{:+.1} MB", d(*c, base.private_working_set)))
            .collect::<Vec<_>>()
            .join(" / "),
    );
    std::fs::write(report, &text)?;
    Ok(text)
}
/// Every cover the screen wants, decoded before the frame (hidden checks and the proof).
fn fill(covers: &mut Covers, s: &State, rx: &mpsc::Receiver<Msg>) {
    want(covers, s);
    let end = Instant::now() + Duration::from_secs(10);
    while covers.waiting() > 0 && Instant::now() < end {
        if let Ok(Msg::Cover(k, p, b)) = rx.recv_timeout(Duration::from_millis(100)) {
            covers.arrived(k, p, b);
        }
    }
}
/// On-screen smoothness proof (under 30 s, made-up games, nothing launched, no focus taken):
/// hover lifts, a launch hop, the settings sheet, a switch, a sort change and a scroll,
/// counted against DWM's missed and dropped frames. Stops if the owner touches the mouse or
/// keyboard or anything goes fullscreen. The glass samples only the synthetic wallpaper.
pub fn proof(report: &std::path::Path) -> Result<String> {
    use glass_ui::diagnostics as dx;
    let tick = dx::last_input()?;
    let mut full = glass_sys::desktop::Fullscreen::default();
    let begin = Instant::now();
    let mut guard = move || -> Result<()> {
        if dx::last_input()? != tick {
            return Err("stopped: the mouse or keyboard was used".into());
        }
        if full.active(&[])? {
            return Err("stopped: something is fullscreen".into());
        }
        if begin.elapsed() > Duration::from_secs(30) {
            return Err("stopped: over 30 s".into());
        }
        Ok(())
    };
    guard()?;
    let ui = Ui::new_proof()?;
    let wall = art::wallpaper(false, (ui::W + 48) * 2, (ui::H + 48) * 2);
    let theme = Theme::new(art::tone(&wall), 0, false);
    let mut s = State::new(Prefs::memory(&[]), pictures::titles(), true, pictures::NOW);
    s.plans = pictures::plans();
    let (tx, rx) = mpsc::channel::<Msg>();
    let mut covers = cache(&tx);
    let scene = |s: &State, c: &Covers| -> Result<(glass_ui::Node, Vec<usize>)> {
        let (tree, keys) = build(&ui, &theme, s, c)?;
        Ok((pictures::scene(&wall, tree, 24)?, keys))
    };
    let (tree, keys) = scene(&s, &covers)?;
    // Full motion whatever the owner's switches say: this run measures the animations.
    let anim = Anim {
        windows: true,
        ..Anim::default()
    };
    let mut host = ui.host(Kind::Bar, &tree, 0, false)?;
    covers.scale = host.scale();
    fill(&mut covers, &s, &rx);
    covers.reveal(usize::MAX);
    host.place(origin(ui::W + 48, ui::H + 48, host.scale()), ui::RADIUS, 0)?;
    let mut w = Window::new(host, keys, theme.control, anim.clone());
    let redraw = |w: &mut Window, s: &State, c: &Covers, animate: bool| -> Result<()> {
        let (tree, keys) = scene(s, c)?;
        let folders = folder_top(&tree);
        if animate {
            let m = w
                .anim
                .get(Preset::Default, std::mem::replace(&mut w.glide, "windows"));
            w.host.animate_tree(tree, m)?;
        } else {
            w.host.set_tree(tree)?;
        }
        w.keys = keys;
        w.band(s.sheet.as_ref(), folders, 24)?;
        w.edges();
        w.step_back(s.sheet.is_some())?;
        w.bind(s, &c.rows)
    };
    redraw(&mut w, &s, &covers, false)?;
    let pause = |w: &mut Window, ms: u64, guard: &mut dyn FnMut() -> Result<()>| -> Result<()> {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            guard()?;
            while w.input.poll(&mut w.host, &[])?.is_some() {}
            Input::wait(
                &w.host,
                end.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(16)),
            )?;
        }
        Ok(())
    };
    w.host.show_inactive()?;
    w.host.transition(
        ui::ROOT,
        OPEN,
        false,
        w.anim.get(Preset::Default, "windows"),
    )?;
    pause(&mut w, 900, &mut guard)?;
    let mode = dx::display_mode(&w.host)?;
    let before = glass_sys::sample()?;
    let (m0, d0) = dx::presentation_counts()?;
    let t0 = Instant::now();
    let cards = s.cards(&(0..1));
    for &card in &cards {
        w.hover(Some(card))?;
        pause(&mut w, 160, &mut guard)?;
    }
    w.hover(Some(cards[2]))?;
    w.press(cards[2], true)?;
    pause(&mut w, 90, &mut guard)?;
    w.press(cards[2], false)?;
    if let Effect::Launch(key) = s.act(cards[2], false) {
        launch(&mut s, &key);
        w.launch_bounce(cards[2]);
    }
    pause(&mut w, 900, &mut guard)?;
    w.hover(None)?;
    for id in [ui::GEAR, ui::SHOW_HIDDEN, ui::SET_SORT + 1, ui::OK] {
        let was = s.sheet.is_some();
        s.act(id, false);
        redraw(&mut w, &s, &covers, true)?;
        if s.sheet.is_some() && !was {
            w.host.transition(
                ui::PANEL,
                SHEET_IN,
                false,
                w.anim.get(Preset::Default, "windows"),
            )?;
            w.host
                .stagger(ui::SCRIM, 0, false, w.anim.get(Preset::Default, "windows"))?;
        }
        pause(&mut w, 700, &mut guard)?;
    }
    for d in [-360., 360.] {
        if let Some(scroll) = w.input.scroller() {
            scroll.scroll_by(d * w.host.scale(), anim.get(Preset::Default, "scroll"))?;
        }
        pause(&mut w, 800, &mut guard)?;
    }
    let busy = t0.elapsed();
    let (m1, d1) = dx::presentation_counts()?;
    pause(&mut w, 600, &mut guard)?;
    let mid = glass_sys::sample()?;
    // At rest the window sleeps in one wait: no timers, no polling.
    Input::wait(&w.host, Duration::from_secs(3))?;
    guard()?;
    let after = glass_sys::sample()?;
    let idle_cpu = (after.cpu - mid.cpu).as_secs_f64() / 3.0 * 100.;
    let text = format!(
        "p7-games --proof: {} Hz, {:.1} s of animation (6 hover lifts, launch hop, sheet open, switch, sort glide, sheet close, 2 scrolls)\n\
         missed frames {}, dropped frames {}\n\
         private working set {:.1} MB -> {:.1} MB, CPU at rest {:.2} %\n",
        mode.hz,
        busy.as_secs_f32(),
        m1.saturating_sub(m0),
        d1.saturating_sub(d0),
        before.private_working_set as f64 / 1048576.,
        after.private_working_set as f64 / 1048576.,
        idle_cpu,
    );
    std::fs::write(report, &text)?;
    Ok(text)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_saved_games_level_reaches_an_open_window() {
        use glass_sys::tint;
        let dir = std::env::temp_dir().join(format!("glass-games-level-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("glass-v2-settings.txt");
        let read = file.clone();
        let _watch = level_watch(Some(dir.clone()), move || {
            tint::load_levels(&std::fs::read_to_string(&read).unwrap_or_default())
        });
        let before = tint::generation();
        std::fs::write(dir.join("new"), "glass_liquid=40").expect("write");
        std::fs::rename(dir.join("new"), &file).expect("rename");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while tint::liquid() != 40 && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let seen = (tint::generation() != before, tint::liquid());
        tint::load_levels("");
        let _ = std::fs::remove_dir_all(dir);
        assert_eq!(seen, (true, 40));
        // An open window takes the new inner fills too, not only the new plate.
        let source = include_str!("app.rs");
        assert!(source.contains(concat!("theme.replace(", "Theme::new(tone, 0, false))")));
    }
    #[test]
    fn continue_playing_and_found_covers() {
        let mut s = State::new(Prefs::memory(&[]), pictures::titles(), true, pictures::NOW);
        let first = model::recent(&s.titles)[0].key.clone();
        assert_eq!(s.act(ui::pill(&first), false), Effect::Launch(first));
        assert_eq!(s.act(ui::pill("no such game"), false), Effect::None);
        let key = ui::hero(&s.visible()).expect("played game").key.clone();
        assert_eq!(s.act(ui::HERO_PLAY, false), Effect::Launch(key.clone()));
        assert!(
            wanted(&s, &(0..4))
                .iter()
                .any(|(k, _)| k == &format!("hero:{key}"))
        );
        assert_eq!(s.act(ui::HERO_PLAN, false), Effect::Redraw);
        assert!(matches!(s.sheet,Some(Sheet::Game{key:ref k,..}) if *k==key));
        s.sheet = None;
        // A found cover fills only a game with none, and survives a re-merge.
        let bare = s
            .titles
            .iter()
            .find(|t| t.cover.is_none())
            .map(|t| t.key.clone());
        let own = s
            .titles
            .iter()
            .find(|t| t.cover.is_some())
            .map(|t| t.key.clone());
        for k in bare.iter().chain(&own) {
            s.found.insert(k.clone(), "found.img".into());
        }
        s.refresh();
        if let Some(k) = bare {
            assert_eq!(
                s.title(&k).and_then(|t| t.cover.as_deref()),
                Some("found.img")
            );
        }
        if let Some(k) = own {
            assert_ne!(
                s.title(&k).and_then(|t| t.cover.as_deref()),
                Some("found.img")
            );
        }
    }
    /// The hidden 150-game memory check (`cargo test --release -p games-window -- --ignored`).
    #[test]
    #[ignore]
    fn memory_check() {
        let dir = std::env::temp_dir().join("games-window-memory");
        std::fs::create_dir_all(&dir).expect("dir");
        eprint!("{}", memory(&dir.join("memory.txt")).expect("memory"));
    }
    /// The hidden picture set (`--ignored`), into `GW_PICTURES` or the temp folder.
    #[test]
    #[ignore]
    fn pictures_check() {
        let dir = std::env::var_os("GW_PICTURES").map_or_else(
            || std::env::temp_dir().join("games-window-pictures"),
            Into::into,
        );
        for name in pictures::render(&dir).expect("pictures") {
            eprintln!("{name}");
        }
    }
    fn state() -> State {
        State::new(Prefs::memory(&[]), pictures::titles(), true, pictures::NOW)
    }
    /// The drop lifts only on another pick, not on open, a repaint or a click on the same one;
    /// the soft edges stay on while nothing moves and come back after a sheet had the scroll.
    #[test]
    fn a_drop_hops_on_a_new_pick_and_the_edges_stay_soft() -> Result<()> {
        use windows_core::Interface as _;
        let ui = Ui::new_proof()?;
        let theme = Theme::new(0x30343c, 0, false);
        let mut s = state();
        let covers = cache(&mpsc::channel().0);
        let (tree, keys) = build(&ui, &theme, &s, &covers)?;
        let host = ui.host(Kind::Popup, &tree, 100, false)?;
        let anim = Anim {
            windows: true,
            ..Anim::default()
        };
        let mut w = Window::new(host, keys, theme.control, anim);
        let show = |w: &mut Window, s: &State| -> Result<Vec<[usize; 2]>> {
            let (tree, _) = build(&ui, &theme, s, &covers)?;
            let (moved, folders) = (w.moved(&tree), folder_top(&tree));
            let m = w.anim.get(Preset::Default, "switches");
            w.host.animate_tree(tree, m)?;
            w.hop(&moved)?;
            w.band(s.sheet.as_ref(), folders, 0)?;
            w.edges();
            Ok(moved)
        };
        let inset = |w: &Window| -> Result<f32> {
            let clip = w.host.layer(ui::VIEW)?.Clip()?;
            let clip: windows::UI::Composition::InsetClip = clip.cast()?;
            Ok(clip.TopInset()?)
        };
        assert!(show(&mut w, &s)?.is_empty(), "not on open");
        assert_eq!(inset(&w)?, 32.);
        assert!(show(&mut w, &s)?.is_empty(), "not on a repaint");
        let was = Sort::ALL.iter().position(|o| *o == s.sort()).expect("sort");
        let next = (was + 1) % 3;
        s.act(ui::SORT + was, false);
        assert!(show(&mut w, &s)?.is_empty(), "not on the same pick");
        s.act(ui::SORT + next, false);
        let hop = [ui::drop_of(ui::SORT), ui::word_of(ui::SORT, next)];
        assert_eq!(show(&mut w, &s)?, [hop]);
        for id in [ui::GEAR, ui::OK] {
            s.act(id, false);
            assert!(show(&mut w, &s)?.is_empty());
            assert_eq!(inset(&w)?, 32., "soft under a sheet and after it");
        }
        Ok(())
    }
    /// "Plugged in / On battery" and every other segmented control, in the pixels of a hidden
    /// window: the option under the pointer lights, only there, and goes out again.
    #[test]
    fn every_segment_lights_under_the_pointer() -> Result<()> {
        fn siblings(n: &glass_ui::Node, id: usize) -> Option<&[glass_ui::Node]> {
            if n.children().iter().any(|c| c.key() == Some(id)) {
                return Some(n.children());
            }
            n.children().iter().find_map(|c| siblings(c, id))
        }
        let ui = Ui::new_proof()?;
        let theme = Theme::new(0x30343c, 0, false);
        let mut s = state();
        s.plans = vec![(2, "Silent".into()), (0, "Gaming".into())];
        s.rates = vec![60, 120];
        let covers = cache(&mpsc::channel().0);
        let game = (s.titles.iter())
            .find(|t| t.watchable())
            .ok_or("a watchable game")?;
        let card = ui::card(&game.key);
        let library = build(&ui, &theme, &s, &covers)?;
        s.act(ui::GEAR, false);
        let settings = build(&ui, &theme, &s, &covers)?;
        s.act(ui::OK, false);
        s.act(card, true);
        s.act(ui::CHANGE, false);
        let (tree, profile) = build(&ui, &theme, &s, &covers)?;
        let mut found = vec![];
        let scenes = [(&library.0, &library.1), (&settings.0, &settings.1)];
        for (tree, id) in (scenes.into_iter().chain([(&tree, &profile)]))
            .flat_map(|(tree, keys)| keys.iter().map(move |id| (tree, *id)))
        {
            let Some(plate) = ui::hover_plate(id) else {
                continue;
            };
            assert!(tree.rect_of(id).is_some(), "{id}");
            assert_eq!(tree.rect_of(plate), tree.rect_of(id), "{id}");
            let base = (ui::segments().filter(|b| *b <= id).max()).ok_or("a control")?;
            let row = siblings(tree, id).ok_or("a row")?;
            let at = |k| row.iter().position(|n| n.key() == Some(k));
            let [plate, drop, option] = [plate, ui::drop_of(base), id].map(at);
            assert!(
                plate.is_some() && plate < drop && drop < option,
                "{id}: {plate:?} {drop:?} {option:?}"
            );
            found.push(base);
        }
        for base in [ui::SORT, ui::SET_SORT, ui::ON] {
            assert!(found.contains(&base), "{base}");
        }
        assert!(
            found.iter().any(|b| ui::picked(*b).is_some()),
            "a value's row"
        );

        let host = ui.host(Kind::Popup, &tree, 100, false)?;
        let anim = Anim {
            windows: true,
            ..Anim::default()
        };
        let mut w = Window::new(host, profile, theme.control, anim);
        let mut o = glass_ui::diagnostics::Observer::proof(&w.host)?;
        // The last frame shown in the next `ms`.
        let mut last = vec![];
        let mut watch = |ms: u64| -> Result<Vec<u8>> {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                glass_ui::flush_frame()?;
                o.inspect_fixture(None, |_, _, px| last = px.to_vec())?;
            }
            Ok(last.clone())
        };
        // Pixels that differ by `by` levels or more in any channel.
        let changed = |a: &[u8], b: &[u8], by: u8| {
            assert_eq!(a.len(), b.len());
            let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
            a.iter()
                .zip(b)
                .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) >= by))
                .count()
        };
        let mut rest = watch(400)?;
        for _ in 0..10 {
            let next = watch(100)?;
            if std::mem::replace(&mut rest, next) == rest {
                break;
            }
        }
        assert!(!rest.is_empty(), "no frame");
        let [.., wide, high] = tree.rect_of(ui::ON + 1).ok_or("On battery")?;
        let area = (wide * high) as f32 * w.host.scale().powi(2);
        w.hover(Some(ui::ON + 1))?;
        let lit = changed(&rest, &watch(250)?, 4);
        assert!(
            lit > 0 && lit as f32 <= 1.3 * area,
            "{lit} pixels lit, the option has {area}"
        );
        w.hover(None)?;
        assert_eq!(changed(&rest, &watch(350)?, 2), 0, "out again");
        // The sheet closes under the pointer.
        w.hover(Some(ui::ON + 1))?;
        s.sheet = None;
        let (tree, _) = build(&ui, &theme, &s, &covers)?;
        let m = w.anim.get(Preset::Default, "windows");
        w.host.animate_tree(tree, m)?;
        w.hover(None)
    }
    #[test]
    fn rows_follow_scroll() {
        // 150 games: only the rows on screen (plus one each side) get cards and covers.
        let mut s = State::new(Prefs::memory(&[]), pictures::many(150), true, pictures::NOW);
        assert_eq!(rows_at(0., 2.), 0..4);
        // Scrolled ten rows (at 200 %): rows 9-12 show, 8 and 13 are ready.
        let rows = rows_at(2. * 10. * ui::ROW as f32, 2.);
        assert_eq!(rows, 8..14);
        let w = wanted(&s, &rows);
        assert_eq!(w.len(), 6 * ui::COLS);
        assert_eq!(w[0].0, s.visible()[8 * ui::COLS].key);
        // The last row is never past the end; an open game sheet keeps its own cover.
        assert_eq!(wanted(&s, &(24..27)).len(), 150 - 24 * ui::COLS);
        s.sheet = Some(Sheet::Game {
            key: s.visible()[0].key.clone(),
            args: String::new(),
            focus: false,
        });
        assert_eq!(wanted(&s, &(24..27)).len(), 150 - 24 * ui::COLS + 1);
        // Cards exist only for those rows.
        s.sheet = None;
        let (tx, _rx) = mpsc::channel();
        let mut c = cache(&tx);
        c.rows = 9..13;
        // Only one test makes a glass-ui `Ui`: a second on another test thread crashes.
        let ui = Ui::new_proof().expect("ui");
        let theme = Theme::new(0x30343c, 0, false);
        let (_, keys) = build(&ui, &theme, &s, &c).expect("tree");
        let newest = model::recent(&s.titles)[0].key.clone();
        assert!(keys.contains(&ui::pill(&newest)), "a pill is its game's");
        let cards: Vec<usize> = (keys.into_iter())
            .filter(|k| (ui::CARD..ui::PILL).contains(k))
            .collect();
        assert_eq!(cards.len(), 4 * ui::COLS);
        assert_eq!(cards, s.cards(&(9..13)));
        assert_eq!(cards[0], s.card_at(9 * ui::COLS));
        // Settings with five folders: every one listed and removable, the sheet fits the window.
        let _ = s
            .prefs
            .set("games_folders", "D:\\A|D:\\B|D:\\C|D:\\D|D:\\E");
        s.act(ui::GEAR, false);
        let (tree, keys) = build(&ui, &theme, &s, &c).expect("fits");
        assert!(keys.contains(&(ui::FOLDER + 4)) && folder_top(&tree).is_some());
        // Press (here: one Ui per test binary): a held button springs back on a drifted
        // release or a cancel even after the pointer left it; round icons sink deepest.
        s.sheet = None;
        let (tree, keys) = build(&ui, &theme, &s, &c).expect("tree");
        let host = ui
            .host(Kind::Popup, &tree, 200, false)
            .expect("hidden host");
        let mut w = Window::new(host, keys, theme.control, Anim::default());
        // Only the artwork springs above the shadow. The title and duration
        // occupy the rest of the static card even on a 200% display.
        w.bind(&s, &c.rows).expect("bind cards");
        let first = cards[0];
        let poster = w
            .host
            .layer(first + ui::LIFT)
            .expect("poster")
            .Size()
            .expect("size");
        assert!((poster.Y - ui::COVER[1] as f32 * w.host.scale()).abs() <= 1.);
        w.hover(Some(first)).expect("cover relief");
        w.press(first, true).expect("press poster");
        w.hover(None).expect("left poster");
        w.let_go().expect("release poster");
        // "Game covers": the cover turns toward the pointer; off = it stays flat.
        w.locate(&s, &tree, &c.rows);
        let [x, y, ..] = w.covers_at[&first];
        let [cw, ch] = ui::COVER.map(|v| v as f32);
        let right = [x as f32 + cw, y as f32 + ch / 2.];
        let top = [x as f32 + cw / 2., y as f32];
        w.anim.windows = true;
        assert_eq!(w.lean_to(first, right).expect("lean"), Some([0., LEAN]));
        assert_eq!(w.lean_to(first, top).expect("lean"), Some([LEAN, 0.]));
        for (key, value) in [("anim_cover_tilt", "0"), ("reduce_motion", "1")] {
            w.anim.keys = [(key.to_owned(), value.to_owned())].into();
            assert_eq!(w.lean_to(first, right).expect("flat"), None, "{key}");
        }
        w.anim.keys.clear();
        w.anim.battery = true;
        assert_eq!(w.lean_to(first, right).expect("battery"), None);
        assert_eq!(w.lean_to(ui::GEAR, right).expect("no cover"), None);
        w.press(ui::GEAR, true).expect("press");
        assert!(w.held == Some(ui::GEAR) && w.presses.contains_key(&ui::GEAR));
        w.hover(None).expect("left");
        w.let_go().expect("release");
        assert_eq!(w.held, None);
        w.let_go().expect("nothing held");
        assert_eq!(
            (press_depth(ui::CLOSE), press_depth(ui::GEAR)),
            (0.94, 0.94)
        );
        assert_eq!((press_depth(ui::ADD), press_depth(ui::CHIP)), (0.96, 0.96));
    }
    /// The steps of `run` up to the frame that has every cover, hidden, on pictures from disk.
    #[test]
    fn a_window_opens_with_its_covers() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("gw-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let library = dir.join("library.txt");
        model::save_library(&library, &library_of(&dir, 12)?)?;
        let start = Instant::now();
        let ms = || start.elapsed().as_millis();
        let mut s = State::new(Prefs::memory(&[]), vec![], false, pictures::NOW);
        remember(&mut s, &library, None);
        let (tx, rx) = mpsc::channel::<Msg>();
        let mut covers = first_covers(&s, &tx, 2.);
        assert_eq!(covers.waiting(), 13, "asked for before there is a window");
        let theme = Theme::new(0x30343c, 0, false);
        let ui = Ui::new()?;
        let mut host = ui.host(Kind::Popup, &build(&ui, &theme, &s, &covers)?.0, 200, false)?;
        let made = ms();
        assert!(ready(&mut covers, &rx).is_empty());
        let read = ms();
        assert_eq!(covers.queued(), 0, "nothing read is held back");
        host.set_tree(build(&ui, &theme, &s, &covers)?.0)?;
        let (first, had) = (ms(), covers.len());
        assert!(had >= 6, "the banner and the first row, {had}");
        eprintln!("window made {made} ms, pictures in {read} ms");
        fill(&mut covers, &s, &rx);
        let decoded = ms();
        while covers.reveal(REVEAL) {
            host.set_tree(build(&ui, &theme, &s, &covers)?.0)?;
        }
        eprintln!(
            "first frame {first} ms with {had} of 13 pictures, all decoded {decoded} ms, all in {} ms",
            ms()
        );
        assert_eq!(covers.len(), 13);
        Ok(std::fs::remove_dir_all(&dir)?)
    }
    /// The shell's glass is the window's first frame: the same words at the same places, no
    /// picture read for it, and the window over it neither opens again nor waits for pictures.
    #[test]
    fn the_plate_is_the_windows_first_frame() -> Result<()> {
        fn circle(n: &glass_ui::Node) -> bool {
            n.key()
                .is_some_and(|k| k >= ui::CARD && k & 0xf == ui::PLAY)
                && n.size() == (48, 48)
        }
        fn circles(n: &glass_ui::Node) -> usize {
            usize::from(circle(n)) + n.children().iter().map(circles).sum::<usize>()
        }
        fn same(a: &glass_ui::Node, b: &glass_ui::Node) -> bool {
            (a.key(), a.size()) == (b.key(), b.size())
                && a.children().len() == b.children().len()
                && a.children()
                    .iter()
                    .zip(b.children())
                    .all(|(a, b)| same(a, b))
        }
        let ui = Ui::new_proof()?;
        let theme = Theme::new(0x30343c, 0, false);
        let s = state();
        let (tx, _rx) = mpsc::channel::<Msg>();
        let plate = places(&s);
        assert!(plate.waiting() > 0);
        let window = first_covers(&s, &tx, 1.);
        let first = plate_tree(&ui, &theme, &s, &plate)?;
        assert!(same(
            &first,
            &build_with(&ui, &theme, &s, &window, false)?.0
        ));
        // White play circles stood on every empty cover until the window came.
        assert!(circles(&build(&ui, &theme, &s, &window)?.0) > 0);
        assert_eq!(circles(&first), 0);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!((plate.len(), plate.queued()), (0, 0), "nothing is read");
        let source = include_str!("app.rs");
        let run = source.split_once("pub fn run(fixture").ok_or("run")?.1;
        let at = |what: &str| run.find(what).ok_or(what.to_owned());
        assert!(at("PLATE.take()")? < at("tone_at(")?);
        assert!(at("if plate.is_none() {")? < at("OPEN,")?);
        let shown = at("w.host.show_menu()?")?;
        assert!(shown < at("plate::ask_aside(plate, false)")? && shown < at("plate::end(")?);
        Ok(())
    }
    #[test]
    fn the_first_frame_has_the_grids_shape() -> Result<()> {
        // The plates where a picture of this size is still to come.
        fn places(n: &glass_ui::Node, faint: u32, size: (u32, u32)) -> usize {
            let me = n.size() == size
                && matches!(n.paint(), glass_ui::Paint::Rect { argb, .. } if *argb == faint);
            let below = n.children().iter().map(|c| places(c, faint, size));
            usize::from(me) + below.sum::<usize>()
        }
        let ui = Ui::new_proof()?;
        let theme = Theme::new(0x30343c, 0, false);
        let mut s = state();
        s.titles.retain(|t| t.cover.is_some());
        let covers = first_covers(&s, &mpsc::channel().0, 1.);
        let list = build(&ui, &theme, &s, &covers)?.0;
        // No list yet: the same shape under "Looking for your games".
        s.looking = true;
        let cards = s.cards(&(0..1));
        s.refresh();
        assert!(s.visible().is_empty());
        let none = build(&ui, &theme, &s, &covers)?.0;
        let cover = (ui::COVER[0], ui::COVER[1]);
        for tree in [&list, &none] {
            assert!(places(tree, theme.faint, cover) >= ui::COLS);
        }
        let at = |tree: &glass_ui::Node, id| tree.rect_of(id).map(|r| [r[0], r[1]]);
        assert!(at(&list, ui::BANNER).is_some());
        assert_eq!(at(&none, ui::SOON), at(&list, ui::BANNER));
        for (i, card) in cards.iter().enumerate() {
            assert_eq!(at(&none, ui::SOON + 1 + i), at(&list, *card), "{i}");
        }
        Ok(())
    }
    /// A made-up library of `n` games with Steam-sized pictures on disk.
    fn library_of(dir: &std::path::Path, n: usize) -> Result<Vec<Title>> {
        let _com = glass_sys::status::Worker::new();
        (0..n)
            .map(|i| {
                let file = dir.join(format!("{i}.png"));
                let b = art::cover(i, 600, 900, 0.);
                glass_ui::diagnostics::png(&file, 600, 900, b.bgra.to_vec())?;
                Ok(Title {
                    key: format!("steam:{i}"),
                    name: format!("Game {i}"),
                    cover: Some(file.to_string_lossy().into_owned()),
                    last: pictures::NOW - 1000 * (i as u64 + 1),
                    ..Title::default()
                })
            })
            .collect()
    }
    #[test]
    fn the_first_frame_has_the_last_scans_library_and_banner() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("gw-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (file, covers) = (dir.join("library.txt"), dir.join("covers"));
        std::fs::create_dir_all(&covers)?;
        // A game added by hand and played a while ago took the banner until the scan was in.
        let prefs = || {
            let mut p = Prefs::memory(&[]);
            let key = p.save_manual(None, r"D:\By hand\a.exe", "By hand", "")?;
            p.mark_started(&key, 1_000_000_000)?;
            std::io::Result::Ok(p)
        };
        let shown = |s: &State| {
            let hero = ui::hero_for(&s.visible(), s.pin()).map(|t| t.key.clone());
            let all: Vec<Title> = s.visible().into_iter().cloned().collect();
            (hero, all)
        };
        // The first open on a PC says that it looks, and offers no banner it would take back.
        let mut first = State::new(prefs()?, vec![], false, pictures::NOW);
        remember(&mut first, &file, Some(covers.clone()));
        assert!(first.looking && first.visible().is_empty());
        let scan: Vec<Title> = (pictures::titles().into_iter())
            .filter(|t| !t.is_manual())
            // What a scan never knows.
            .map(|t| Title {
                week: 0,
                fav: false,
                hidden: false,
                ..t
            })
            .collect();
        first.rescanned(scan.clone());
        assert!(!first.looking);
        model::save_library(&file, &scan)?;
        let mut next = State::new(prefs()?, vec![], false, pictures::NOW);
        remember(&mut next, &file, Some(covers.clone()));
        assert_eq!(shown(&next), shown(&first));
        assert!(shown(&next).0.is_some_and(|k| k.starts_with("steam:")));
        // A cover fetched before is there too.
        let bare = (next.titles.iter().find(|t| t.cover.is_none())).ok_or("no bare game")?;
        let key = bare.key.clone();
        let name = format!("{:016x}-0.img", crate::covers::fingerprint(&key));
        std::fs::write(covers.join(&name), b"x")?;
        remember(&mut next, &file, Some(covers));
        let cover = next.title(&key).and_then(|t| t.cover.clone());
        assert!(cover.is_some_and(|c| c.ends_with(&name)));
        Ok(std::fs::remove_dir_all(&dir)?)
    }
    #[test]
    fn the_header_counts_what_shows_and_a_loading_cover_is_no_grey_block() -> Result<()> {
        fn all<'a>(n: &'a glass_ui::Node, out: &mut Vec<&'a glass_ui::Node>) {
            out.push(n);
            n.children().iter().for_each(|c| all(c, out));
        }
        let ui = Ui::new_proof()?;
        let theme = Theme::new(0x30343c, 0, false);
        // Nobody listens: every picture stays on its way.
        let mut covers = cache(&mpsc::channel().0);
        let mut s = state();
        want(&mut covers, &s);
        let bare = s.titles.iter().position(|t| t.cover.is_none());
        let bare = s.titles[bare.ok_or("bare")?].key.clone();
        let look = |s: &State, covers: &Covers| -> Result<((u32, u32), Vec<bool>)> {
            let tree = build(&ui, &theme, s, covers)?.0;
            let mut nodes = vec![];
            all(&tree, &mut nodes);
            let count = nodes.iter().find(|n| n.key() == Some(14)).ok_or("count")?;
            // The grey placeholder of each card that shows, in the grid's order.
            let grey = (s.cards(&(0..1)).iter())
                .map(|c| nodes.iter().any(|n| n.key() == Some(c + 2)))
                .collect();
            Ok((count.size(), grey))
        };
        // The words are only in the layout: compare their size.
        let words = |s: &str| ui.label(s, 13., 400, 160, false, 0).map(|n| n.size());
        let (count, grey) = look(&s, &covers)?;
        assert_eq!(count, words(&format!("{} games", s.visible().len()))?);
        assert!(grey.iter().all(|g| !g), "{grey:?}");
        s.query = s.title(&bare).ok_or("bare")?.name.clone();
        assert_eq!(s.visible().len(), 1);
        assert_eq!(look(&s, &covers)?, (words("1 game")?, vec![true]));
        s.query = "zzqx".into();
        assert_eq!(look(&s, &covers)?.0, words("0 games")?);
        Ok(())
    }
    fn typed(s: &mut State, text: &str) {
        for c in text.encode_utf16() {
            s.type_char(c);
        }
    }
    #[test]
    fn typing_finds_a_game_and_enter_plays_it_once() {
        let mut s = state();
        let all: Vec<String> = s.visible().iter().map(|t| t.name.clone()).collect();
        assert_eq!(s.type_char(13), Effect::None, "nothing typed");
        assert_eq!(s.type_char(32), Effect::None, "no leading space");
        let name = all.last().expect("games").clone();
        let first = name.chars().next().expect("letter").to_string();
        typed(&mut s, &first.to_lowercase());
        let one = s.visible().len();
        assert!(one > 0 && one < all.len() && s.visible().iter().any(|t| t.name == name));
        typed(&mut s, &name[first.len()..]);
        assert_eq!(s.visible()[0].name, name);
        let key = s.visible()[0].key.clone();
        assert_eq!(s.type_char(13), Effect::Launch(key.clone()));
        s.enter_released(true);
        assert_eq!(s.type_char(13), Effect::None, "a held Enter repeats");
        // Let go (the start failed, or a sheet took that Enter): the next one plays.
        s.enter_released(false);
        assert_eq!(s.type_char(13), Effect::Launch(key.clone()));
        // Another search: Enter works again.
        assert_eq!(s.type_char(8), Effect::Redraw);
        assert!(matches!(s.type_char(13), Effect::Launch(_)));
        for _ in 0..name.chars().count() {
            s.type_char(8);
        }
        assert_eq!((s.query.as_str(), s.visible().len()), ("", all.len()));
        assert_eq!(s.type_char(8), Effect::None);
        // Nothing found: Enter plays nothing, Clear brings everything back.
        typed(&mut s, "zzqx");
        assert!(s.visible().is_empty());
        assert_eq!(s.type_char(13), Effect::None);
        assert_eq!(s.act(ui::CLEAR, false), Effect::Redraw);
        assert_eq!(s.visible().len(), all.len());
        typed(&mut s, &"w".repeat(80));
        assert_eq!(s.query.len(), 64);
    }
    #[test]
    fn a_sheet_keeps_the_typing_and_its_enter() {
        let mut s = state();
        s.act(ui::ADD, false);
        typed(&mut s, "ab");
        assert_eq!(s.query, "");
        assert!(matches!(&s.sheet, Some(Sheet::Add { fields, .. }) if fields[0] == "ab"));
        // Enter saves the typed options; held on, it must not start the game found before.
        s.sheet = None;
        let name = s.visible()[0].name.clone();
        typed(&mut s, &name);
        s.act(s.card_at(0), true);
        s.act(ui::ARGS, false);
        assert_eq!(s.edited("-w", crate::edit::End::Enter), Effect::Redraw);
        assert!(s.sheet.is_none());
        assert_eq!(s.type_char(13), Effect::None);
    }
    #[test]
    fn a_search_shows_no_banner_and_keeps_its_picture() -> Result<()> {
        let ui = Ui::new_proof()?;
        let theme = Theme::new(0x30343c, 0, false);
        let covers = cache(&mpsc::channel().0);
        let mut s = state();
        let hero = wanted(&s, &(0..4))[0].clone();
        assert!(hero.0.starts_with("hero:"));
        for query in ["zzqx".to_string(), "W".repeat(64), "a".into()] {
            s.query = query;
            let (tree, keys) = build(&ui, &theme, &s, &covers)?;
            assert_eq!(pictures::check(&tree, ""), None);
            assert!(tree.rect_of(ui::BANNER).is_none());
            assert_eq!(keys.contains(&ui::CLEAR), s.visible().is_empty());
            assert_eq!(wanted(&s, &(0..4))[0], hero);
        }
        Ok(())
    }
    #[test]
    fn close_add_and_inert_launch() {
        let mut s = state();
        assert_eq!(s.act(ui::CLOSE, false), Effect::Close);
        let key = s.visible()[0].key.clone();
        assert_eq!(s.act(s.card_at(0), false), Effect::Launch(key.clone()));
        assert!(!launch(&mut s, &key));
        assert!(!crate::session::busy() && s.prefs.get("games_last").is_empty());
        assert_eq!(s.act(ui::ADD, false), Effect::Redraw);
        use crate::edit::End;
        assert_eq!(s.editing().map(|e| e.0), Some(ui::FIELD));
        s.edited("C:\\X.exe", End::Tab); // name, then Tab to the location
        assert_eq!(s.editing().map(|e| e.0), Some(ui::FIELD + 1));
        s.edited("", End::Left);
        assert!(s.editing().is_none());
        s.act(ui::FIELD + 1, false);
        for c in "C:\\X.ex".encode_utf16() {
            s.type_char(c); // the drawn-field fallback still types
        }
        assert_eq!(s.edited("C:\\X.exe", End::Enter), Effect::Redraw);
        assert!(
            s.sheet.is_none()
                && s.titles
                    .iter()
                    .any(|t| t.is_manual() && t.name == "C:\\X.exe")
        );
    }
    #[test]
    fn game_sheet_and_settings() {
        let mut s = state();
        assert_eq!(s.act(s.card_at(1), true), Effect::Redraw);
        let key = match &s.sheet {
            Some(Sheet::Game { key, .. }) => key.clone(),
            _ => panic!("game sheet"),
        };
        s.act(ui::FAV, false);
        s.act(ui::ARGS, false);
        for c in "-dx12".encode_utf16() {
            s.type_char(c);
        }
        assert_eq!(s.act(ui::OK, false), Effect::Redraw);
        assert_eq!(s.prefs.args(&key), "-dx12");
        s.act(ui::GEAR, false);
        // The key box never disappears: Replace turns it into an editing field.
        s.act(ui::KEY_SAVE, false);
        assert!(
            matches!(&s.sheet, Some(Sheet::Settings { key: KeyEntry::Editing(v) }) if v.is_empty())
        );
        for c in "abc123".encode_utf16() {
            s.type_char(c);
        }
        assert_eq!(s.type_char(13), Effect::SaveKey("abc123".into()));
        s.act(ui::SHOW_HIDDEN, false);
        assert!(s.prefs.on("games_showhidden"));
        // Every folder is removable, the fifth as much as the first.
        let five = "D:\\A|D:\\B|D:\\C|D:\\D|D:\\E";
        let _ = s.prefs.set("games_folders", five);
        s.act(ui::FOLDER + 4, false);
        assert_eq!(s.prefs.set_of("games_folders").len(), 4);
        assert!(!s.prefs.set_of("games_folders").contains("D:\\E"));
    }
    /// The id of this choice in a side's row.
    fn choice(side: usize, row: usize, i: usize) -> usize {
        (ui::S..ui::VALUES_END)
            .find(|id| ui::picked(*id) == Some((side, row, i)))
            .expect("a choice")
    }
    #[test]
    fn a_profile_is_picked_for_each_side_and_goes_back_to_its_game() {
        let mut s = state();
        s.plans = vec![(2, "Silent".into()), (0, "Gaming".into())];
        s.rates = vec![60, 120];
        let t = (s.titles.iter())
            .find(|t| t.watchable())
            .expect("a watchable game")
            .clone();
        s.act(ui::card(&t.key), true);
        s.act(ui::ARGS, false);
        s.edited("-w", crate::edit::End::Away);
        s.look = None;
        s.act(ui::CHANGE, false);
        assert!(matches!(&s.sheet, Some(Sheet::Profile { key, on: 0 }) if *key == t.key));
        assert_eq!(s.when(&t), ["Nothing changes"]);
        for (row, i) in [(0, 2), (1, 4), (2, 2), (3, 1), (4, 7)] {
            assert_eq!(s.act(choice(0, row, i), false), Effect::Redraw);
        }
        let ac = model::Side {
            mode: Some(0),
            cap: Some(90),
            hz: 120,
            gpu: Some(0),
            lid: 7,
        };
        assert_eq!(s.prefs.profile(&t.key), [ac, model::Side::default()]);
        assert_eq!(s.when(&t).len(), 2);
        s.act(ui::ON + 1, false);
        s.act(choice(1, 2, 1), false);
        assert_eq!(s.prefs.profile(&t.key)[1].hz, 60);
        s.act(ui::ON, false);
        s.act(ui::SAME, false);
        assert_eq!(s.prefs.profile(&t.key), [ac; 2]);
        assert_eq!(s.when(&t).len(), 1);
        // The first choice of every row leaves it alone again.
        for row in 0..5 {
            s.act(choice(0, row, 0), false);
        }
        assert_eq!(s.prefs.profile(&t.key), [model::Side::default(), ac]);
        // A rate this screen does not have now stays in the list, on its place.
        s.rates = vec![60, 144];
        assert_eq!(s.rates_for(&ac), [60, 120, 144]);
        // Blank space changes nothing; Esc and Done lead back to the game.
        s.act(ui::PANEL, false);
        assert_eq!(s.prefs.profile(&t.key), [model::Side::default(), ac]);
        s.step_out();
        assert!(matches!(&s.sheet, Some(Sheet::Game { key, args, .. })
            if *key == t.key && args == "-w"));
        s.act(ui::CHANGE, false);
        s.act(ui::PLAN_OK, false);
        assert!(matches!(&s.sheet, Some(Sheet::Game { .. })));
        // So does Enter, once the one that pressed "Change" is let go.
        s.act(ui::CHANGE, false);
        s.entered = true;
        s.type_char(13);
        assert!(matches!(&s.sheet, Some(Sheet::Profile { .. })));
        s.enter_released(false);
        s.type_char(13);
        assert!(matches!(&s.sheet, Some(Sheet::Game { .. })));
        s.step_out();
        assert!(s.sheet.is_none());
        // A preview never reaches the hardware, and the switch turns all of it off.
        s.prefs.set_profile(&t.key, &[ac; 2]).expect("saved");
        assert!(!s.waits(&t.key) && !launch(&mut s, &t.key));
        s.prefs.set("games_profiles", "0").expect("saved");
        assert_eq!(s.when(&t), ["Off in Settings, Games"]);
        assert_eq!(s.prefs.profile(&t.key), [ac; 2], "the choices stay");
    }
    #[test]
    fn the_window_says_what_did_not_work_and_closes_when_all_did() {
        let mut s = state();
        assert!(!s.started(&[]), "nobody waited: it closes on its own");
        s.getting = Some("a".into());
        assert!(s.started(&[]) && s.getting.is_none());
        s.getting = Some("a".into());
        s.act(s.card_at(1), true);
        assert!(!s.started(&["the GPU", "the FPS cap"]));
        assert!(s.sheet.is_none());
        assert_eq!(s.problem(), "Couldn't set the GPU and the FPS cap");
    }
    #[test]
    fn a_click_outside_keeps_a_sheet_but_a_game_always_closes() {
        let mut s = state();
        let no = || false;
        assert!(leaves(true, None, no), "plain grid");
        assert!(!leaves(false, None, || true), "still in front");
        for (open, then) in [
            (ui::ADD, None),
            (s.card_at(0), None),
            (ui::GEAR, Some(ui::KEY_SAVE)),
        ] {
            s.sheet = None;
            s.act(open, open >= ui::CARD);
            if let Some(id) = then {
                s.act(id, false);
            }
            assert!(!leaves(true, s.sheet.as_ref(), no), "kept: {open}");
            assert!(leaves(true, s.sheet.as_ref(), || true), "game: {open}");
        }
        s.sheet = None;
        s.act(ui::GEAR, false);
        assert!(leaves(true, s.sheet.as_ref(), no), "settings holds nothing");
    }
    #[test]
    fn escape_closes_add_and_leaves_the_key_field() {
        use crate::edit::End;
        let mut s = state();
        s.act(ui::ADD, false);
        assert_eq!(s.edited("x", End::Escape), Effect::Redraw);
        assert!(s.sheet.is_none());
        s.act(ui::GEAR, false);
        s.act(ui::KEY_SAVE, false);
        s.edited("abc", End::Escape);
        assert!(matches!(
            s.sheet,
            Some(Sheet::Settings {
                key: KeyEntry::Missing
            })
        ));
        assert_eq!(
            still_dismissed(Some(ui::KEY_FIELD), s.sheet.as_ref()),
            Some(ui::KEY_FIELD)
        );
        assert_eq!(still_dismissed(Some(ui::FIELD), None), None);
    }
    #[test]
    fn blank_sheet_space_and_the_banner_are_targets_that_do_not_sink() {
        let mut s = state();
        s.act(s.card_at(1), true);
        assert_eq!(s.act(ui::PANEL, false), Effect::None);
        assert!(matches!(s.sheet, Some(Sheet::Game { .. })));
        assert!(
            ![ui::PAGE, ui::PANEL, ui::SCRIM, ui::BANNER]
                .into_iter()
                .any(sinks)
        );
        assert!(sinks(ui::OK));
        s.sheet = None;
        assert_eq!(s.act(ui::BANNER, false), Effect::None);
        assert!(s.sheet.is_none());
        assert_eq!(s.act(ui::BANNER, true), Effect::Redraw);
        assert!(matches!(s.sheet, Some(Sheet::Game { .. })));
    }
    #[test]
    fn a_click_on_blank_sheet_space_or_the_banner_finds_it() -> Result<()> {
        let ui = Ui::new_proof()?;
        let theme = Theme::new(0x30343c, 0, false);
        let mut s = state();
        let covers = cache(&mpsc::channel().0);
        let (tree, keys) = build(&ui, &theme, &s, &covers)?;
        let [x, y, w, _] = tree.rect_of(ui::BANNER).expect("banner");
        assert_eq!(
            tree.hit((x + w - 20) as i32, (y + 20) as i32, &keys),
            Some(ui::BANNER)
        );
        s.act(s.card_at(1), true);
        let (tree, keys) = build(&ui, &theme, &s, &covers)?;
        let [x, y, ..] = tree.rect_of(ui::PANEL).expect("panel");
        assert_eq!(
            tree.hit((x + 6) as i32, (y + 140) as i32, &keys),
            Some(ui::PANEL)
        );
        Ok(())
    }
    #[test]
    fn a_click_on_empty_space_closes_and_on_anything_else_does_not() -> Result<()> {
        let ui = Ui::new_proof()?;
        let theme = Theme::new(0x30343c, 0, false);
        let mut s = state();
        s.status = "Couldn't start the game".into();
        let covers = cache(&mpsc::channel().0);
        let (tree, keys) = build(&ui, &theme, &s, &covers)?;
        let solid: Vec<_> = (ui::SOLID.iter())
            .filter_map(|&k| tree.rect_of(k))
            .collect();
        assert_eq!(solid.len(), 3, "search, the problem and the sort switch");
        let closes = |x: u32, y: u32| {
            let id = tree.hit(x as i32, y as i32, &keys);
            id.is_some_and(|id| blank(id, [x as f32, y as f32], &solid))
        };
        for (x, y) in [(6, 6), (6, ui::H - 6), (ui::W / 2, 8), (ui::W - 6, 300)] {
            assert!(closes(x, y), "{x},{y} is empty");
        }
        // Between two covers.
        let [x, y, w, _] = tree.rect_of(s.card_at(0)).expect("a cover");
        assert!(closes(x + w + 8, y + 40));
        // Every corner and the middle of all that is there: covers, buttons, fields.
        let there = keys.iter().filter(|&&k| k != ui::PAGE);
        let there = there.filter_map(|&k| tree.rect_of(k));
        for [x, y, w, h] in there.chain(solid.iter().copied()) {
            for (x, y) in [
                (x, y),
                (x + w - 1, y),
                (x, y + h - 1),
                (x + w - 1, y + h - 1),
                (x + w / 2, y + h / 2),
            ] {
                assert!(!closes(x, y), "{x},{y} holds something");
            }
        }
        assert_eq!(s.act(ui::PAGE, true), Effect::None, "a right-click");
        assert_eq!(s.act(ui::PAGE, false), Effect::Close);
        // Behind a sheet the page answers nothing.
        s.act(ui::GEAR, false);
        let (_, keys) = build(&ui, &theme, &s, &covers)?;
        assert!(!keys.contains(&ui::PAGE));
        Ok(())
    }
    #[test]
    fn play_closes_after_the_hop_and_only_once_started() {
        let t = Instant::now();
        assert_eq!(close_at(false, true, t), None);
        assert_eq!(close_at(true, false, t), Some(t));
        assert_eq!(close_at(true, true, t), Some(t + HOP));
    }
    #[test]
    fn choosing_artwork_keeps_the_typed_launch_options() {
        let mut s = state();
        s.act(s.card_at(1), true);
        let Some(Sheet::Game { key, .. }) = &s.sheet else {
            panic!("game sheet")
        };
        let key = key.clone();
        s.act(ui::ARGS, false);
        s.edited("-dx12", crate::edit::End::Away);
        s.act(ui::CHOOSE_BANNER, false);
        assert_eq!(s.prefs.args(&key), "-dx12");
    }
    #[test]
    fn a_problem_shows_until_the_next_action() {
        let mut s = state();
        s.status = "Library is up to date".into();
        assert_eq!(s.problem(), "");
        s.status = "Couldn't start the game".into();
        assert_eq!(s.problem(), "Couldn't start the game");
        s.act(ui::LAYOUT, false);
        assert_eq!(s.problem(), "");
    }
    #[test]
    fn an_added_game_is_edited_and_keeps_its_choices() {
        let mut s = state();
        let key = s
            .prefs
            .save_manual(None, r"C:\A\old.exe", "Old", "-w")
            .expect("saved");
        let _ = s.prefs.set_cover(&key, Some("fixture:1"));
        let _ = s.prefs.set_hero(&key, Some("fixture:2"));
        let plan = model::Side {
            mode: Some(2),
            ..model::Side::default()
        };
        let _ = s.prefs.set_profile(&key, &[plan; 2]);
        s.refresh();
        let i = s
            .visible()
            .iter()
            .position(|t| t.key == key)
            .expect("shown");
        s.act(s.card_at(i), true);
        assert_eq!(
            s.act(ui::OPEN_FOLDER, false),
            Effect::OpenFolder(r"C:\A".into())
        );
        s.act(s.card_at(i), true);
        assert_eq!(s.act(ui::EDIT, false), Effect::Redraw);
        let Some(Sheet::Add { fields, .. }) = &mut s.sheet else {
            panic!("edit sheet")
        };
        assert_eq!(fields.clone(), ["Old", r"C:\A\old.exe", "-w"]);
        fields[1] = r"C:\B\new.exe".into();
        assert_eq!(s.act(ui::OK, false), Effect::Redraw);
        let new = games::manual([r"C:\B\new.exe", "x", ""]).expect("game").key;
        assert!(s.title(&key).is_none() && s.title(&new).is_some());
        assert_eq!(s.prefs.cover(&new).as_deref(), Some("fixture:1"));
        assert_eq!(s.prefs.hero(&new).as_deref(), Some("fixture:2"));
        assert_eq!(s.prefs.profile(&new), [plan; 2]);
        assert_eq!(s.prefs.args(&new), "-w");
        // A change of letter case only is the same game: nothing is dropped.
        let _ = s
            .prefs
            .save_manual(Some(r"C:\B\new.exe"), r"C:\B\NEW.exe", "Old", "-w");
        assert_eq!(s.prefs.cover(&new).as_deref(), Some("fixture:1"));
    }
    #[test]
    fn a_wash_needs_motion_and_glass() {
        assert_eq!(wash_target(Some(7), true, false), Some(7));
        assert_eq!(wash_target(Some(7), false, false), None);
        assert_eq!(wash_target(Some(7), true, true), None);
        assert_eq!(wash_target(None, true, false), None);
        let mut s = state();
        let key = s.visible()[2].key.clone();
        assert_eq!(s.under(s.card_at(2)), Some(key.as_str()));
        assert_eq!(s.under(ui::GEAR), None);
        assert_eq!(s.under(ui::pill(&key)), None);
        s.act(s.card_at(2), true);
        assert_eq!(s.under(s.card_at(2)), None, "a page is open");
    }
    #[test]
    fn a_games_page_looks_for_its_captures_once() {
        let mut s = state();
        let key = s.visible()[0].key.clone();
        let steam = key.starts_with("steam:");
        let _ = s.prefs.set("games_moments", "0");
        s.act(s.card_at(0), true);
        assert!(s.moments.is_none() && s.look.is_none(), "switched off");
        s.sheet = None;
        let _ = s.prefs.set("games_moments", "1");
        if !steam {
            s.act(s.card_at(0), true);
            assert!(s.moments.is_none(), "never played from here");
            s.sheet = None;
        }
        s.prefs.add_session(&key, 100, 5).expect("session");
        s.act(s.card_at(0), true);
        assert_eq!(s.look.take().as_deref(), Some(key.as_str()));
        assert!(matches!(&s.moments, Some((k, None)) if *k == key));
        s.act(ui::FAV, false);
        s.drop_moments();
        assert!(s.look.is_none() && s.moments.is_some(), "one look per page");
        s.found_moments("another", pictures::moments(s.now, 1.));
        assert!(s.moment(0).is_none(), "late, for another game");
        s.found_moments(&key, pictures::moments(s.now, 1.));
        assert!(s.moment(5).is_some() && s.moment(6).is_none());
        assert_eq!(s.act(ui::MOMENT + 5, false), Effect::OpenMoment(5));
        assert!(s.sheet.is_some());
        s.act(ui::OK, false);
        s.drop_moments();
        assert!(s.moments.is_none(), "freed with its page");
        s.found_moments(&key, pictures::moments(s.now, 1.));
        assert!(s.moments.is_none());
    }
    #[test]
    fn a_chosen_picture_is_named_not_counted() {
        assert_eq!(
            ui::cover_note(Some(r"C:\Pictures\box.png")),
            ("Cover picture chosen", "box.png")
        );
        assert_eq!(ui::cover_note(None).0, "No cover yet");
    }
    #[test]
    fn a_second_start_closes_the_open_window() -> Result<()> {
        let ui = Ui::new_proof()?;
        let tree = build(
            &ui,
            &Theme::new(0x30343c, 0, false),
            &state(),
            &cache(&mpsc::channel().0),
        )?
        .0;
        let host = ui.host(Kind::Popup, &tree, 100, false)?;
        // Never "Games": the owner's own window may be open while tests run.
        let title = format!("GamesCloseTest{}", std::process::id());
        crate::sys::ask_on_close(host.hwnd());
        assert!(!crate::sys::close_window(&title), "not named yet");
        crate::sys::name_window(host.hwnd(), &title);
        assert!(
            !crate::sys::is_front(&title),
            "a hidden window is never in front"
        );
        assert!(crate::sys::close_window(&title));
        let mut input = Input::default();
        let mut host = host;
        while input.poll(&mut host, &[])?.is_some() {}
        assert!(crate::sys::close_asked());
        Ok(())
    }
    #[test]
    fn banner_pick_applies_and_resets() {
        let mut s = state();
        let key = ui::hero_for(&s.visible(), "")
            .expect("banner game")
            .key
            .clone();
        let at = s.visible().iter().position(|t| t.key == key).unwrap_or(0);
        let cover = s.title(&key).and_then(|t| t.cover.clone());
        let hero = |s: &State| {
            wanted(s, &(0..4))
                .into_iter()
                .find(|(k, _)| k.starts_with("hero:"))
                .and_then(|w| w.1)
        };
        let sheet = |key: &str| Sheet::Covers {
            key: key.into(),
            wide: true,
            loading: false,
            loaded: true,
            files: vec!["fixture:3".into(), "fixture:4".into()],
            options: vec![art::cover(3, 8, 2, 0.), art::cover(4, 8, 2, 0.)],
            pick: 0,
        };
        assert_eq!(s.act(s.card_at(at), true), Effect::Redraw);
        assert_eq!(
            s.act(ui::CHOOSE_BANNER, false),
            Effect::FindCovers(key.clone(), true)
        );
        s.sheet = Some(sheet(&key));
        s.act(ui::OPTION + 1, false);
        s.act(ui::OK, false);
        assert_eq!(s.prefs.hero(&key).as_deref(), Some("fixture:4"));
        assert_eq!(s.prefs.cover(&key), None);
        assert_eq!(hero(&s).as_deref(), Some("wide:fixture:4"));
        // A chosen file that is gone falls back to the automatic art.
        s.prefs
            .set_hero(&key, Some("no-such-file.img"))
            .expect("set");
        assert_eq!(hero(&s), cover);
        s.prefs.set_hero(&key, Some("fixture:4")).expect("set");
        s.sheet = Some(sheet(&key));
        s.act(ui::RESET, false);
        assert_eq!(s.prefs.hero(&key), None);
        assert_eq!(hero(&s), cover);
    }
    #[test]
    fn late_art_never_reopens_a_sheet() {
        let mut s = state();
        let key = s.visible()[0].key.clone();
        let tile = || art::cover(1, 8, 2, 0.);
        let found = || (vec!["a".to_string(), "b".to_string()], vec![tile(), tile()]);
        let (files, options) = found();
        s.found_art(key.clone(), true, files, options, true);
        assert!(s.sheet.is_none());
        let loading = |key: &str| Sheet::Covers {
            key: key.into(),
            wide: true,
            loading: true,
            loaded: true,
            files: vec!["own".into()],
            options: vec![tile()],
            pick: 0,
        };
        s.sheet = Some(loading(&key));
        // A cover search never fills a banner chooser.
        let (files, options) = found();
        s.found_art(key.clone(), false, files, options, true);
        assert!(matches!(s.sheet, Some(Sheet::Covers { loading: true, .. })));
        let (files, options) = found();
        s.found_art(key.clone(), true, files, options, true);
        // The file picked meanwhile survives, last and still picked.
        assert!(
            matches!(&s.sheet, Some(Sheet::Covers { loading: false, files, options, pick: 2, .. })
            if files.as_slice() == ["a", "b", "own"] && options.len() == 3)
        );
        // Nothing picked from the PC: the stored banner is the one ringed.
        s.prefs.set_hero(&key, Some("b")).expect("set");
        let mut empty = loading(&key);
        if let Sheet::Covers { files, options, .. } = &mut empty {
            files.clear();
            options.clear();
        }
        s.sheet = Some(empty);
        let (files, options) = found();
        s.found_art(key, true, files, options, true);
        assert!(matches!(s.sheet, Some(Sheet::Covers { pick: 1, .. })));
    }
    #[test]
    fn empty_chooser_says_why() {
        assert!(art_note(true, false, true).0.starts_with("Looking"));
        let no_key = art_note(false, false, false);
        assert!(no_key.0.contains("key") && no_key.1.contains("Games settings"));
        let offline = art_note(false, true, false);
        assert!(offline.0.starts_with("Couldn't") && offline.1.contains("connection"));
        assert!(art_note(false, true, true).0.starts_with("No artwork"));
        assert_eq!(option_size(1., true), (328, 66, 12.));
        assert_eq!(option_size(2., false), (192, 288, 24.));
    }
    #[test]
    fn chosen_banners_survive_tidy() {
        let mut s = state();
        let key = s.visible()[0].key.clone();
        s.prefs.set_hero(&key, Some("banner.img")).expect("set");
        assert!(s.keep_files().iter().any(|f| f == "banner.img"));
    }
    #[test]
    fn a_chosen_cover_survives_a_scan_without_its_game() {
        let dir = std::env::temp_dir().join(format!("gw-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("0123456789abcdef-own1.img");
        std::fs::write(&file, b"mine").expect("file");
        let mut s = state();
        s.prefs
            .set_cover("steam:not-installed", Some(&file.to_string_lossy()))
            .expect("set");
        crate::covers::tidy(&dir, &[], &s.keep_files());
        assert!(file.is_file(), "the chosen cover was deleted");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_picked_download_is_stored_as_its_own_copy() {
        let dir = std::env::temp_dir().join(format!("gw-pick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let mut s = state();
        let key = s.visible()[0].key.clone();
        let stem = format!("{:016x}", crate::covers::fingerprint(&key));
        let download = dir.join(format!("{stem}-1.img"));
        let path = download.to_string_lossy().into_owned();
        std::fs::write(&download, b"picked").expect("file");
        s.sheet = Some(Sheet::Covers {
            key: key.clone(),
            wide: false,
            loading: false,
            loaded: true,
            files: vec![path.clone()],
            options: vec![],
            pick: 0,
        });
        s.act(ui::OK, false);
        let kept = s.prefs.cover(&key).expect("stored");
        // A later download lands in the same place.
        std::fs::write(&download, b"another").expect("file");
        assert_eq!(std::fs::read(&kept).expect("kept"), b"picked");
        // A choice saved by an older build is copied before the next download.
        s.prefs.set_hero(&key, Some(&path)).expect("set");
        s.own_choice(&key, true);
        let hero = s.prefs.hero(&key).expect("stored");
        assert!(
            hero != path && std::path::Path::new(&hero).is_file(),
            "{hero}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn animation_switches() {
        let keys = Anim::parse(
            "\u{feff}anim_dock_launch=0\nreduce_motion=0\nbar_size=40\nANIM_Buttons = 1\n",
        );
        assert_eq!(keys.len(), 3);
        let mut a = Anim {
            keys,
            windows: true,
            ..Anim::default()
        };
        assert!(a.get(Preset::Bouncy, "dock_launch").instant);
        assert!(a.get(Preset::Snappy, "buttons").live);
        a.battery = true;
        assert!(!a.get(Preset::Default, "windows").live);
        a.battery = false;
        a.keys.insert("reduce_motion".into(), "1".into());
        assert!(a.get(Preset::Default, "windows").fade);
        a.keys.clear();
        a.game = true;
        assert!(a.get(Preset::Default, "scroll").instant);
        assert_eq!((glide(ui::FAV), glide(ui::GEAR)), ("switches", "windows"));
    }
    #[test]
    fn exit_motion_follows_the_switches() {
        let mut a = Anim {
            windows: true,
            ..Anim::default()
        };
        let m = |a: &Anim| a.get(Preset::Default, "windows");
        // Exits run shorter than the open, and the toast leaves slower than the window.
        const { assert!(CLOSE.ms < OPEN.ms && TOAST_OUT.ms > CLOSE.ms) };
        assert_eq!(m(&a).speed, 1.);
        a.keys.insert("anim_windows_speed".into(), "2".into());
        assert_eq!(m(&a).speed, 2.);
        a.keys.insert("reduce_motion".into(), "1".into());
        assert!(m(&a).fade);
        a.keys.insert("anim_windows".into(), "0".into());
        assert!(m(&a).instant);
    }
}

/// The corner prompt is a pop-up, not the Games window: live glass, no still of the screen.
fn as_popup<T>(show: impl FnOnce() -> Result<T>) -> Result<T> {
    use glass_sys::tint;
    let was = tint::draw_as(Some(tint::Surface::Menus));
    let shown = show();
    tint::draw_as(was);
    shown
}
#[test]
fn the_corner_prompt_draws_as_a_live_pop_up() {
    use glass_sys::tint::{self, Surface};
    tint::draw_as(Some(Surface::Games));
    let inside = as_popup(|| Ok(tint::drawing()));
    assert_eq!(inside.ok().flatten(), Some(Surface::Menus));
    assert!(as_popup(|| Err::<(), _>("failed".into())).is_err());
    assert_eq!(tint::drawing(), Some(Surface::Games));
    tint::draw_as(None);
    let source = include_str!("app.rs");
    let prompt = source.split("ui::learn_prompt(").nth(1).unwrap_or("");
    assert!(prompt[..300].contains("as_popup(||"));
}
