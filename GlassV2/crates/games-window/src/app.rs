//! The window's state machine (`State`, testable without a window) and its runtime (`run`).
use crate::{
    art::{self, Bitmap},
    model::{self, Filter, Prefs, Sort, Title},
    pictures, ui,
    ui::{Key, Result, Theme},
};
use glass_ui::{Appear, Event, Host, Input, Kind, Motion, Preset, Transform, Ui};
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
        files: Vec<String>,
        options: Vec<Bitmap>,
        pick: usize,
    },
    Add {
        fields: [String; 3],
        focus: Option<usize>,
        cover: Option<String>,
        error: String,
    },
    Settings {
        key: KeyEntry,
    },
    Game {
        key: String,
        args: String,
        focus: bool,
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
    FindCovers(String),
    Rescan,
    SaveKey(String),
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
    /// Rescans asked for; a result tagged with an older number is dropped.
    pub scans: u64,
    scanned: Vec<Title>,
    /// Covers found for games with none of their own (SteamGridDB, cached): game -> file.
    pub found: HashMap<String, String>,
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
            scans: 0,
            scanned,
            found: HashMap::new(),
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
        self.titles = model::sorted(merged, self.sort());
    }
    pub fn rescanned(&mut self, scanned: Vec<Title>) {
        self.scanned = scanned;
        self.refresh();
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
    pub fn visible(&self) -> Vec<&Title> {
        model::shown(&self.titles, self.filter, self.prefs.on("games_showhidden"))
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
    pub fn act(&mut self, id: usize, context: bool) -> Effect {
        use ui::*;
        if self.sheet.is_none() && matches!(id, HERO_PLAY | HERO_PLAN) {
            let visible = self.visible();
            let Some(game) = hero_for(&visible, self.pin()) else {
                return Effect::None;
            };
            if id == HERO_PLAY && !context {
                return Effect::Launch(game.key.clone());
            }
            let key = game.key.clone();
            self.sheet = Some(Sheet::Game {
                args: self.prefs.args(&key),
                key,
                focus: false,
            });
            return Effect::Redraw;
        }
        if context {
            if let Some(i) = id.checked_sub(CARD).map(|v| v / STRIDE)
                && let Some(t) = self.visible().get(i)
            {
                let (key, args) = (t.key.clone(), self.prefs.args(&t.key));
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
            CLOSE => Effect::Close,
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
            _ if (RECENT..RECENT + 3).contains(&id) => model::recent(&self.titles)
                .get(id - RECENT)
                .map_or(Effect::None, |t| Effect::Launch(t.key.clone())),
            _ if id >= CARD => {
                let i = (id - CARD) / STRIDE;
                self.visible()
                    .get(i)
                    .map_or(Effect::None, |t| Effect::Launch(t.key.clone()))
            }
            _ => Effect::None,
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
                    key, files, pick, ..
                },
                OK,
            ) => {
                // Nothing to use (none found, none chosen from a file): only closes.
                if let Some(file) = files.get(*pick) {
                    let r = self.prefs.set_cover(key, Some(file));
                    self.write(r);
                }
                return Effect::Redraw;
            }
            (Sheet::Covers { .. }, CHOOSE_FILE) => Effect::Pick(Pick::Picture),
            (Sheet::Covers { key, .. }, RESET) => {
                let r = self.prefs.set_cover(key, None);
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
                    ..
                },
                OK,
            ) => {
                let name = if fields[0].trim().is_empty() {
                    model::guess_name(fields[1].trim())
                } else {
                    fields[0].clone()
                };
                match self.prefs.save_manual(None, &fields[1], &name, &fields[2]) {
                    Ok(key) => {
                        let r = self.prefs.set_cover(&key, cover.as_deref());
                        self.write(r);
                        return if cover.is_none() && !self.fixture {
                            Effect::FindCovers(key)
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
                if !self.fixture {
                    crate::session::learn(self.learn());
                }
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
                return Effect::Launch(key.clone());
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
            (Sheet::Game { key, .. }, _) if (PLAN..PLAN + 6).contains(&id) => {
                let slot = (id > PLAN)
                    .then(|| self.plans.get(id - PLAN - 1).map(|p| p.0))
                    .flatten();
                let r = self.prefs.set_plan(key, slot);
                self.write(r);
                Effect::Redraw
            }
            (Sheet::Game { key, .. }, CHOOSE_COVER) => Effect::FindCovers(key.clone()),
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
        if end != End::Escape
            && let Some(s) = self.target()
        {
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
        let Some(s) = self.target() else {
            return Effect::None;
        };
        match c {
            8 => {
                s.pop();
            }
            22 => {
                if let Some(text) = glass_sys::lyrics_paste::read() {
                    s.extend(
                        text.chars()
                            .filter(|c| !c.is_control())
                            .take(512 - s.chars().count().min(512)),
                    );
                }
            }
            13 => {
                let id = if matches!(self.sheet, Some(Sheet::Settings { .. })) {
                    ui::KEY_SAVE
                } else {
                    ui::OK
                };
                return self.act(id, false);
            }
            _ => match char::from_u32(u32::from(c)) {
                Some(ch) if !ch.is_control() && s.chars().count() < 512 => s.push(ch),
                _ => return Effect::None,
            },
        }
        Effect::Redraw
    }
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
    crate::session::play(t, state.prefs.args(key), state.prefs.plan(key));
    true
}
/// A chooser option's pixels: 96x144 DIP, 12 DIP corners.
fn option_size(scale: f32) -> (u32, u32, f32) {
    (
        (96. * scale).round() as u32,
        (144. * scale).round() as u32,
        12. * scale,
    )
}
pub enum Msg {
    /// A rescan's results, tagged so an older scan finishing late is dropped.
    Scanned(u64, Vec<Title>),
    /// Found covers for games with none (game, file), tagged like `Scanned`.
    Covers(u64, Vec<(String, String)>),
    /// A decoded cover: game, the file it came from, the picture (none if unreadable).
    Cover(String, String, Option<Bitmap>),
    Options(String, Vec<String>, Vec<Bitmap>),
    /// A picture chosen from a file for the cover chooser: its copy and preview, or none.
    Own(String, Option<(String, Bitmap)>),
    Picked(Pick, Option<String>),
    Session(crate::session::Note),
    Status(String),
}

struct Window<'a> {
    host: Host<'a>,
    input: Input,
    keys: Vec<usize>,
    /// Springs per card and button, each with the layer it drives: kept across redraws
    /// while that layer lives, so a hover or press in flight keeps its velocity.
    lifts: HashMap<usize, (ContainerVisual, Transform)>,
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
    fade: Option<crate::fade::Fade>,
    /// Input shifts hits in one band by its scroll: (top DIP, frame id) or none.
    band: Option<(u32, usize)>,
    /// The grid's scroll while a sheet has the band, and when it was given back.
    grid_at: f32,
    restored: Option<Instant>,
}
impl<'a> Window<'a> {
    fn new(host: Host<'a>, keys: Vec<usize>, close: u32, anim: Anim) -> Self {
        Self {
            host,
            input: Input::default(),
            keys,
            lifts: HashMap::new(),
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
            band: None,
            grid_at: 0.,
            restored: None,
        }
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
    /// After every tree change: the mask sits right above the viewport, under any sheet.
    fn edges(&mut self) {
        self.fade = None;
        if !self.anim.get(Preset::Default, "scroll").instant {
            self.fade = crate::fade::Fade::attach(&self.host, ui::VIEW, ui::ROWS, 32.).ok();
        }
    }
}
/// Steam, Epic and every games folder on a worker; the window keeps answering meanwhile.
fn scan(s: &mut State, tx: &mpsc::Sender<Msg>) {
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
            .map(|t| games::Game {
                key: t.key.clone(),
                name: t.name.clone(),
                location: String::new(),
                cover: None,
            })
            .collect();
        if tx.send(Msg::Scanned(tag, v)).is_err() || todo.is_empty() {
            return;
        }
        let Some(dir) = covers_dir() else { return };
        // Covers fetched before show at once; the rest come from SteamGridDB, as V1 did on
        // every open (no key, offline or nothing found: the placeholder stays).
        let (old, new): (Vec<_>, Vec<_>) = todo
            .into_iter()
            .partition(|g| crate::covers::cached(&g.key, &dir).is_some());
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
fn over(top: u32, bottom: u32) -> u32 {
    let a = (top >> 24) as f32 / 255.;
    let ch = |sh: u32| {
        let (t, b) = ((top >> sh) & 0xff, (bottom >> sh) & 0xff);
        ((t as f32 * a + b as f32 * (1. - a)).round() as u32) << sh
    };
    0xff000000 | ch(16) | ch(8) | ch(0)
}
/// Which switch a tree change animates: controls that glide obey "Switches".
fn glide(id: usize) -> &'static str {
    let switch = id == ui::LAYOUT
        || (ui::SORT..ui::SORT + 3).contains(&id)
        || (ui::CHIP..ui::CHIP + 3).contains(&id)
        || (ui::SET_SORT..ui::SET_SORT + 3).contains(&id)
        || (ui::PLAN..ui::PLAN + 6).contains(&id)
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
    if !s.compact()
        && rows.start == 0
        && let Some(t) = ui::hero_for(&visible, s.pin())
    {
        out.insert(0, (format!("hero:{}", t.key), t.cover.clone()));
    }
    if let Some(Sheet::Game { key, .. }) = &s.sheet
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
    let visible = s.visible();
    let cover = |g: &Title| c.get(&g.key);
    let grid = ui::Grid {
        compact: s.compact(),
        pinned: s.pin(),
        titles: &visible,
        counts: s.counts(),
        sort: s.sort(),
        filter: s.filter,
        now: s.now,
        cover: &cover,
        play: &|_| true,
        rows: c.rows.clone(),
        recent: &model::recent(&s.titles),
        banner: ui::hero_for(&visible, s.pin()).and_then(|g| c.get(&format!("hero:{}", g.key))),
    };
    let thumb = |k: &str| c.get(k);
    let plans: Vec<(u8, &str)> = s.plans.iter().map(|(i, n)| (*i, n.as_str())).collect();
    let folders: Vec<String> = s.prefs.set_of("games_folders").into_iter().collect();
    let sheet = match &s.sheet {
        None => None,
        Some(Sheet::Covers {
            key, options, pick, ..
        }) => Some(ui::covers(
            ui,
            t,
            s.title(key).map_or("", |g| g.name.as_str()),
            options,
            *pick,
        )?),
        Some(Sheet::Add {
            fields,
            focus,
            error,
            cover,
            ..
        }) => {
            let f = [fields[0].as_str(), fields[1].as_str(), fields[2].as_str()];
            let note = if cover.is_some() { 1 } else { 0 };
            Some(ui::add_game(
                ui,
                t,
                &ui::AddView {
                    fields: f,
                    focus: *focus,
                    cover: None,
                    found: note,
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
                    plans: &plans,
                    plan: s.prefs.plan(key),
                    now: s.now,
                },
            )?),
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
        let n = s.visible().len();
        let live: Vec<usize> = ((rows.start * s.cols()).min(n)..(rows.end * s.cols()).min(n))
            .map(ui::card)
            .collect();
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
    fn hover(&mut self, next: Option<usize>) -> Result<()> {
        let snappy = self.anim.get(Preset::Snappy, "buttons");
        let scale = self.host.scale();
        if let Some(old) = self.hover.take() {
            if let Some((_, l)) = self.lifts.get_mut(&old) {
                self.host.tint(old + ui::SHADE, 0, snappy)?;
                l.target([0., 0.], [1., 1.], snappy)?;
            }
            if let Some(p) = self.plays.get(&old) {
                p.opacity(0., snappy)?;
            }
            if old == ui::CLOSE {
                self.host.tint(ui::CLOSE, self.close_fill(), snappy)?;
            }
        }
        if let Some(id) = next {
            if let Some((_, l)) = self.lifts.get_mut(&id) {
                self.host.tint(id + ui::SHADE, 0x33000000, snappy)?;
                l.target([0., -4. * scale], [1.03, 1.03], snappy)?;
            }
            if let Some(p) = self.plays.get(&id) {
                p.opacity(1., snappy)?;
            }
            if id == ui::CLOSE {
                self.host.tint(ui::CLOSE, 0xffff5f57, snappy)?;
            }
        }
        self.hover = next;
        Ok(())
    }
    /// Spring the held button back: released after the pointer moved > 3 px, or cancelled.
    fn let_go(&mut self) -> Result<()> {
        match self.held {
            Some(id) => self.press(id, false),
            None => Ok(()),
        }
    }
    fn close_fill(&self) -> u32 {
        self.close
    }
    fn press(&mut self, id: usize, down: bool) -> Result<()> {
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
    fn launch_bounce(&mut self, id: usize) {
        let m = self.anim.get(Preset::Bouncy, "dock_launch");
        if !m.live {
            return;
        }
        let s = self.host.scale();
        let rest = if self.hover == Some(id) { -4. * s } else { 0. };
        if let Some((_, l)) = self.lifts.get_mut(&id) {
            let keys = [
                ([0., -22. * s], 220.),
                ([0., 0.], 470.),
                ([0., -12. * s], 680.),
                ([0., rest], 900.),
            ];
            let _ = l.hop(&keys, m);
        }
    }
}

/// Open the Games window. `fixture`: synthetic library, inert launches, no file or key writes.
pub fn run(fixture: bool) -> Result<()> {
    // Its own process: read the Glass slider and glass level (the shell's load is not shared).
    glass_sys::tint::load();
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Games));
    let ui = Ui::new()?;
    let tone = glass_sys::preview::wallpaper_tone().unwrap_or(0x30343c);
    let theme = Theme::new(tone, 0, false);
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("no local folder")?
        .join(r"GlassV2\Games");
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
            Prefs::open(&dir, Some(std::path::Path::new(glass_core::V1_SETTINGS)))?,
            // Games added by hand show at once; the stores and folders arrive from a worker.
            vec![],
        )
    };
    let mut s = State::new(
        prefs,
        scanned,
        fixture,
        if fixture { pictures::NOW } else { now() },
    );
    s.saved_key = if fixture {
        true
    } else {
        crate::sys::key().is_some()
    };
    s.plans = if fixture {
        pictures::plans()
    } else {
        crate::sys::plans()
    };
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
    if !fixture {
        scan(&mut s, &tx);
        // Sessions outlive the window and tell it what changed while it is open.
        let tx = std::sync::Mutex::new(tx.clone());
        crate::session::listen(Some(Box::new(move |n| {
            let _ = tx
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .send(Msg::Session(n));
        })));
        crate::session::learn(s.learn());
    }
    for (exe, secs) in crate::session::offers() {
        let _ = tx.send(Msg::Session(crate::session::Note::Offer(exe, secs)));
    }
    let mut covers = cache(&tx);
    covers.rows = visible_rows(&s, 0., 1.);
    let (tree, keys) = build(&ui, &theme, &s, &covers)?;
    let anim = Anim::load();
    let mut host = ui.host(Kind::Popup, &tree, 0, false)?;
    covers.scale = host.scale();
    let _quiet = Quiet;
    host.place(origin(ui::W, ui::H, host.scale()), ui::RADIUS, 0)?;
    let mut w = Window::new(host, keys, theme.control, anim.clone());
    want(&mut covers, &s);
    let redraw = |w: &mut Window, s: &State, covers: &Covers, animate: bool| -> Result<()> {
        let (tree, keys) = build(&ui, &theme, s, covers)?;
        let folders = folder_top(&tree);
        w.field = s
            .editing()
            .and_then(|(id, ..)| crate::edit::bounds(&tree, id).map(|r| (id, r)));
        if animate {
            let m = w
                .anim
                .get(Preset::Default, std::mem::replace(&mut w.glide, "windows"));
            w.host.animate_tree(tree, m)?;
        } else {
            w.host.set_tree(tree)?;
        }
        w.keys = keys;
        w.band(s.sheet.as_ref(), folders, 0)?;
        w.edges();
        w.bind(s, &covers.rows)
    };
    redraw(&mut w, &s, &covers, false)?;
    w.host.transition(
        ui::ROOT,
        OPEN,
        false,
        w.anim.get(Preset::Default, "windows"),
    )?;
    let focus = w.host.show_menu()?;
    if !fixture {
        crate::sys::ask_on_close(w.host.hwnd());
    }
    let mut sheet_open = false;
    let mut prompt: Option<(Host, Input, String)> = None;
    // A dismissed learn card runs its exit, then its host goes.
    let mut leaving: Option<(Host, glass_ui::Done)> = None;
    let mut version = glass_sys::tint::generation();
    let _tint_watch = if fixture {
        None
    } else {
        glass_core::settings_dir()
            .and_then(|dir| glass_sys::preview::Changes::new(&dir, glass_sys::tint::load).ok())
    };
    'window: loop {
        let mut dirty = false;
        let current = glass_sys::tint::generation();
        let refreshed = std::mem::replace(&mut version, current) != current;
        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Covers(tag, v) if tag == s.scans => {
                    s.found.extend(v);
                    s.refresh();
                }
                Msg::Scanned(tag, v) if tag == s.scans => {
                    s.rescanned(v);
                    s.status = "Library is up to date".into();
                    let games: Vec<String> = s.titles.iter().map(|t| t.key.clone()).collect();
                    let chosen: Vec<String> =
                        s.titles.iter().filter_map(|t| t.cover.clone()).collect();
                    let covers_dir = dir.join("covers");
                    std::thread::spawn(move || crate::covers::tidy(&covers_dir, &games, &chosen));
                }
                Msg::Scanned(..) | Msg::Covers(..) => continue,
                Msg::Cover(k, p, b) => {
                    // Shown a few per frame below.
                    covers.arrived(k, p, b);
                    continue;
                }
                Msg::Options(k, files, options) => {
                    // V1's picker: it opens even with nothing found, so a file can still be used.
                    if files.is_empty() {
                        s.status = if s.saved_key {
                            "No covers found: choose a file".into()
                        } else {
                            "Add a SteamGridDB key in Settings, or choose a file".into()
                        };
                    }
                    let chosen = s.prefs.cover(&k);
                    let pick = files
                        .iter()
                        .position(|f| Some(f) == chosen.as_ref())
                        .unwrap_or(0);
                    s.sheet = Some(Sheet::Covers {
                        key: k,
                        files,
                        options,
                        pick,
                    });
                }
                Msg::Own(k, got) => match (&mut s.sheet, got) {
                    (
                        Some(Sheet::Covers {
                            key,
                            files,
                            options,
                            pick,
                        }),
                        Some((file, b)),
                    ) if *key == k => {
                        // The chooser shows eight: the file takes the last place.
                        files.truncate(7);
                        options.truncate(7);
                        files.push(file);
                        options.push(b);
                        *pick = files.len() - 1;
                        s.status = "Picture from your PC selected".into();
                    }
                    (_, None) => {
                        s.status = "Couldn't read the image. Choose an image under 6 MB".into();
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
                    (Some(Sheet::Covers { key, .. }), Pick::Picture) => {
                        let (tx, key, covers_dir) = (tx.clone(), key.clone(), dir.join("covers"));
                        let size = option_size(covers.scale);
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
                            let _ = tx.send(Msg::Own(key, got));
                        });
                    }
                    (_, Pick::Folder) if !s.prefs.set_of("games_folders").contains(&path) => {
                        let r = s.prefs.flip("games_folders", &path);
                        s.write(r);
                        scan(&mut s, &tx);
                    }
                    _ => {}
                },
                Msg::Picked(_, None) => {}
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
                    s.status = "Couldn't start the game".into();
                }
                Msg::Session(crate::session::Note::Offer(exe, secs)) => {
                    let known = s.titles.iter().any(|t| {
                        t.location.eq_ignore_ascii_case(&exe)
                            || t.folder.as_ref().is_some_and(|f| {
                                exe.to_lowercase().starts_with(&format!(
                                    "{}\\",
                                    f.trim_end_matches('\\').to_lowercase()
                                ))
                            })
                    });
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
                        let (tree, _) =
                            ui::learn_prompt(&ui, &theme, &model::guess_name(&exe), secs / 60)?;
                        let mut h = ui.host(Kind::Bar, &tree, 0, false)?;
                        h.exclude_capture()?;
                        let r = glass_sys::desktop::work_area().unwrap_or_default();
                        h.place(
                            [
                                r.right - (376. * h.scale()) as i32,
                                r.top + (16. * h.scale()) as i32,
                            ],
                            20.,
                            0,
                        )?;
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
        {
            let bg = over(theme.field, theme.sheet);
            let (t, end) =
                crate::edit::type_in(&mut w.host, rect, "Text", &text, secret, bg, theme.ink)?;
            if matches!(end, crate::edit::End::Escape | crate::edit::End::Away) {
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
                match e {
                    Event::Close if s.sheet.is_some() => {
                        s.sheet = None;
                        Effect::Redraw
                    }
                    Event::Close => Effect::Close,
                    Event::Hover(h) => {
                        w.hover(h)?;
                        Effect::None
                    }
                    Event::Press(id) => {
                        w.press(id, true)?;
                        Effect::None
                    }
                    // Released after the pointer moved > 3 px, or cancelled: spring the held one back.
                    Event::Release(_) | Event::Cancel => {
                        w.let_go()?;
                        Effect::None
                    }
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
                            w.hover(None)?;
                            w.grid_at = 0.;
                            w.restored = Some(Instant::now());
                            if let Some(sc) = w.input.scroller() {
                                sc.drag_to(0.)?;
                            }
                        }
                        s.act(id, false)
                    }
                    Event::Context(id) => s.act(id, true),
                    Event::Character(c) => s.type_char(c),
                    Event::Wheel(_, d) => {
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
                }
            } else {
                typed.take().unwrap_or(Effect::None)
            };
            match effect {
                Effect::None => {}
                Effect::Close => break 'window,
                Effect::Redraw => dirty = true,
                Effect::Launch(key) => {
                    if let Some(i) = s.visible().iter().position(|t| t.key == key) {
                        w.launch_bounce(ui::card(i));
                        w.anim.refresh();
                    }
                    launch(&mut s, &key);
                    dirty = s.sheet.is_none() || s.fixture;
                }
                Effect::Pick(kind) => {
                    if fixture {
                        s.status = "Preview: file pickers are off".into();
                    } else {
                        let tx = tx.clone();
                        let rx = crate::sys::pick(kind == Pick::Folder);
                        std::thread::spawn(move || {
                            if let Ok(p) = rx.recv() {
                                let _ = tx.send(Msg::Picked(kind, p));
                            }
                        });
                    }
                }
                Effect::FindCovers(key) => {
                    let options_size = option_size(covers.scale);
                    if fixture {
                        let options = (0..6)
                            .map(|i| {
                                art::cover(i + 3, options_size.0, options_size.1, options_size.2)
                            })
                            .collect();
                        s.sheet = Some(Sheet::Covers {
                            key,
                            files: (0..6).map(|i| format!("fixture:{}", i + 3)).collect(),
                            options,
                            pick: 0,
                        });
                        dirty = true;
                    } else if let Some(t) = s.title(&key) {
                        let game = games::Game {
                            key: t.key.clone(),
                            name: t.name.clone(),
                            location: t.location.clone(),
                            cover: None,
                        };
                        let (tx, covers_dir) = (tx.clone(), dir.join("covers"));
                        s.status = "Looking for covers…".into();
                        std::thread::spawn(move || {
                            let _com = glass_sys::status::Worker::new();
                            let files = crate::covers::find(&game, &covers_dir);
                            let (mut keep, mut options) = (vec![], vec![]);
                            for f in files {
                                if let Some(b) = crate::sys::decode(
                                    &f,
                                    options_size.0,
                                    options_size.1,
                                    options_size.2,
                                ) {
                                    keep.push(f.to_string_lossy().into_owned());
                                    options.push(b);
                                }
                            }
                            let _ = tx.send(Msg::Options(game.key, keep, options));
                        });
                    }
                }
                Effect::Rescan => {
                    if fixture {
                        s.rescanned(pictures::titles());
                        s.status = "Library is up to date".into();
                        dirty = true;
                    } else {
                        s.status = "Scanning…".into();
                        scan(&mut s, &tx);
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
        // V1 Deactivated: a click outside (another app comes to the front) closes it with its
        // exit. Its own pickers, typing box and cards are this process; typing keeps it (V1 editor).
        if focus.lost() && s.editing().is_none() && !crate::sys::foreground_is_ours() {
            break 'window;
        }
        if crate::sys::close_asked() {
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
        if dirty || shifted || refreshed {
            // Covers that arrived or changed are fetched before the frame that shows them.
            want(&mut covers, &s);
            redraw(&mut w, &s, &covers, dirty)?;
            if open && !sheet_open {
                let m = w.anim.get(Preset::Default, "windows");
                w.host.transition(ui::PANEL, SHEET_IN, false, m)?;
                w.host.stagger(ui::SCRIM, 0, false, m)?;
                if m.live || m.fade {
                    w.calm = Instant::now() + Duration::from_millis(450);
                }
            }
            sheet_open = open;
        }
        let mut wait = Duration::from_secs(60);
        if covers.queued() > 0 {
            wait = wait.min(Duration::from_millis(16));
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
    let m = w.anim.get(Preset::Default, "windows");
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
            .material(glass_ui::Material::default())
            .readable_tint();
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
    for i in 0..6 {
        w.hover(Some(ui::card(i)))?;
        pause(&mut w, 160, &mut guard)?;
    }
    w.hover(Some(ui::card(2)))?;
    w.press(ui::card(2), true)?;
    pause(&mut w, 90, &mut guard)?;
    w.press(ui::card(2), false)?;
    if let Effect::Launch(key) = s.act(ui::card(2), false) {
        launch(&mut s, &key);
        w.launch_bounce(ui::card(2));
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
    fn continue_playing_and_found_covers() {
        let mut s = State::new(Prefs::memory(&[]), pictures::titles(), true, pictures::NOW);
        let first = model::recent(&s.titles)[0].key.clone();
        assert_eq!(s.act(ui::RECENT, false), Effect::Launch(first));
        assert_eq!(s.act(ui::RECENT + 5, false), Effect::None);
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
        let cards: Vec<usize> = keys.into_iter().filter(|k| *k >= ui::CARD).collect();
        assert_eq!(cards.len(), 4 * ui::COLS);
        assert_eq!(cards[0], ui::card(9 * ui::COLS));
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
    #[test]
    fn close_add_and_inert_launch() {
        let mut s = state();
        assert_eq!(s.act(ui::CLOSE, false), Effect::Close);
        let key = s.visible()[0].key.clone();
        assert_eq!(s.act(ui::card(0), false), Effect::Launch(key.clone()));
        assert!(!launch(&mut s, &key));
        assert!(!crate::session::busy() && s.prefs.get("games_last").is_empty());
        assert_eq!(s.act(ui::ADD, false), Effect::Redraw);
        use crate::edit::End;
        assert_eq!(s.editing().map(|e| e.0), Some(ui::FIELD));
        s.edited("C:\\X.exe", End::Tab); // name, then Tab to the location
        assert_eq!(s.editing().map(|e| e.0), Some(ui::FIELD + 1));
        s.edited("discarded", End::Escape);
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
        assert_eq!(s.act(ui::card(1), true), Effect::Redraw);
        let key = match &s.sheet {
            Some(Sheet::Game { key, .. }) => key.clone(),
            _ => panic!("game sheet"),
        };
        s.act(ui::FAV, false);
        s.act(ui::PLAN + 2, false);
        s.act(ui::ARGS, false);
        for c in "-dx12".encode_utf16() {
            s.type_char(c);
        }
        assert_eq!(s.act(ui::OK, false), Effect::Redraw);
        assert_eq!(
            (s.prefs.args(&key).as_str(), s.prefs.plan(&key)),
            ("-dx12", None)
        );
        s.plans = vec![(2, "Silent".into()), (0, "Gaming".into())];
        s.act(ui::card(1), true);
        s.act(ui::PLAN + 2, false);
        assert_eq!(s.prefs.plan(&key), Some(0));
        s.act(ui::OK, false);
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
