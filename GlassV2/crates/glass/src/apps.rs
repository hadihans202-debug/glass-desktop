//! Launchpad. A clipped three-page strip lives on one compositor transform.
//! The catalog, icon atlas and game matching never block pointer input.
mod folders;
mod store;
use crate::Result;
use dock::folder as looks;
use folders::{FOLDER, Library, Profile};
use games_window::ui::Theme;
use glass_core::dock::Edge;
use glass_sys::folder_look::{Look, Looks};
use glass_sys::{
    apps,
    catalog::{self, App, Index, Launch, Update},
    desktop, preview,
};
use glass_ui::{
    Appear, Curve, Event, Host, Input, Kind, Material, Motion, Node, Paint, Preset, Role,
    Transform, Ui,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
const CHIP: usize = 20;
/// The glass plate: full-screen open 350 ms `enter`, close 280 ms `exit`, from/to 1.04.
const PLATE: usize = 1;
const OPEN: Appear = Appear {
    ms: 350.,
    delay: 0.,
    offset: [0., 0.],
    scale: 1.04,
    curve: Curve::Enter,
};
const CLOSE: Appear = Appear {
    ms: 280.,
    curve: Curve::Exit,
    ..OPEN
};
/// Owner pick: each tile grows 0.6 -> 1 and fades in over 220 ms, 30 ms later per
/// row; four steps at most keep the whole stagger within 350 ms.
fn tile_in(n: usize) -> Appear {
    Appear {
        ms: 220.,
        delay: (n / COLS).min(4) as f32 * 30.,
        scale: 0.6,
        curve: Curve::Out,
        ..OPEN
    }
}
const SEARCH: usize = 10;
const VIEW: usize = 11;
const STRIP: usize = 12;
const BACK: usize = 13;
/// The open folder's own dim, plate, title and icon strip, over a grid that stays put.
const DIM: usize = 14;
const FOLDER_PLATE: usize = 15;
const TITLE: usize = 16;
const FOLDER_VIEW: usize = 17;
const FOLDER_STRIP: usize = 18;
/// Longest wait for the app list before the grid says that it is loading.
const HOLD: Duration = Duration::from_millis(700);
const DOT: usize = 100;
/// The one lit page dot; it glides between pages instead of a colour swap.
const DOT_ON: usize = 99;
const TILE: usize = 1 << 24;
/// A tile's lift shadow (key SHADOW + item) and its colour while held.
const SHADOW: usize = 5 * TILE;
/// The rest of a tile, keyed by its app too: a part without a key is taken over by the next
/// tile's when the list changes, so a name stood under another app's icon and then flew.
const LABEL: usize = 6 * TILE;
const NAME: usize = 7 * TILE;
const NEW_DOT: usize = 8 * TILE;
const GLYPH: usize = 9 * TILE;
/// The small icons on a folder, by the app they show (real, still loading, its glyph).
const MINI: usize = 10 * TILE;
const MINI_WAIT: usize = 11 * TILE;
const MINI_GLYPH: usize = 12 * TILE;
/// One set of keys for a tile. A tile that may not glide to its new place takes the next of
/// [`SETS`]: for the window it is another tile, so it fades out here and in there.
const SET: usize = 16 * TILE;
const SETS: usize = 4;
/// What a folder's look adds to its tile: `looks::LAYERS` keys in each of the tile's sets.
const LOOK: usize = SETS * SET;
/// A folder's right-click menu: `folders.rs` runs all but the last row, which opens the colours
/// and symbols. Its rows' keys are the ones `Grid::choose` takes.
const FOLDER_MENU: [&str; 4] = ["Open", "Ungroup", "Rename", "Colour and symbol"];
const MENU_ROW: usize = 40;
const PICK: usize = 1 << 20;
const PICK_PLATE: usize = PICK - 1;
/// The layer that a menu's window opens and closes with.
const CARD: usize = PICK - 2;
/// Glass round the picker's cells.
const PICK_PAD: [u32; 2] = [16, 22];
const MENU_PAD: u32 = 10;
/// Menu: in from 0.92 with a 150 ms fade, out 120 ms to 0.96 (spec).
const CARD_IN: Appear = Appear {
    scale: 0.92,
    ..Appear::ENTER
};
const CARD_OUT: Appear = Appear {
    scale: 0.96,
    ..Appear::EXIT
};
/// The line that says why the grid is empty, and its words.
const EMPTY: usize = 30;
const EMPTY_TEXT: usize = 31;
/// A tile a filter takes away: gone before the ones that stay move over its place.
const TILE_OUT: Appear = Appear {
    ms: 80.,
    curve: Curve::Out,
    ..Appear::EXIT
};
const LIFT: u32 = 0x2a000000;
const CHIPS: [&str; 5] = ["All", "Recent", "Games", "Office", "Tools"];
const COLS: usize = 6;
const TOP: u32 = 132;
type Areas = Vec<(usize, [u32; 4])>;
type Options = BTreeMap<String, String>;

pub(crate) use store::icon;
/// A test's app with an icon in the store.
#[cfg(test)]
pub(crate) fn keep_icon(index: &Index, i: usize) {
    store::put(index, &[(i, 1, vec![9; 4].into())], 64);
}
/// Tests of the one icon store hold this: one that empties it must not run beside another.
#[cfg(test)]
pub(crate) static ONE_STORE: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Other tests look at made-up apps too.
#[cfg(test)]
pub(crate) fn forget_icons() {
    store::forget()
}
fn id(app: &App) -> &str {
    match &app.launch {
        Launch::AppId(id) => id,
        Launch::File(path) => path.to_str().unwrap_or(app.identity().0),
        _ => app.identity().0,
    }
}
fn office(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    matches!(
        name.strip_prefix("microsoft ").unwrap_or(&name),
        "word"
            | "excel"
            | "powerpoint"
            | "outlook"
            | "outlook (classic)"
            | "outlook (new)"
            | "onenote"
            | "access"
            | "publisher"
            | "visio"
            | "project"
    ) || matches!(
        name.split(|c: char| !c.is_alphanumeric() && c != '_')
            .next(),
        Some("libreoffice" | "openoffice" | "wps")
    )
}
pub(crate) fn tool(app: &App, win: &str) -> bool {
    let name = app.name.to_ascii_lowercase();
    let target = app.identity().0;
    let compact = name.trim_end_matches(".exe").replace([' ', '_', '-'], "");
    matches!(
        compact.as_str(),
        "applypatch" | "windowsappcertkit" | "windowsappcertificationkit"
    ) || TOOL_NAMES.contains(&name.as_str())
        || TOOL_WORDS.iter().any(|w| name.contains(w))
        || target.ends_with(".msc")
        || target.ends_with(".cpl")
        || (!win.is_empty() && target.starts_with(win) && !name.contains("explorer"))
}
fn options() -> Options {
    options_from(&glass_sys::settings_text())
}
#[test]
fn spaced_settings_lines_reach_apps() {
    let opts = options_from("\u{feff}reduce_motion = 1\r\nglass_colour = ruby");
    assert_eq!(value(&opts, "reduce_motion"), "1");
    assert_eq!(value(&opts, "glass_colour"), "ruby");
}
fn options_from(text: &str) -> Options {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .filter(|(k, _)| {
            k.starts_with("apps_")
                || k.starts_with("anim")
                || matches!(
                    *k,
                    "recent"
                        | "games_folders"
                        | "reduce_motion"
                        | "glass_colour"
                        | "glass_material"
                )
        })
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}
fn value<'a>(opts: &'a Options, key: &str) -> &'a str {
    opts.get(key).map_or("", String::as_str)
}
fn recent(text: &str, apps: &[App]) -> Vec<usize> {
    let mut out = vec![];
    for item in text.split('|').take(40) {
        if let Some((key, t)) = item.rsplit_once('*')
            && t.parse::<u64>().is_ok()
            && let Some(i) = apps
                .iter()
                .position(|app| id(app).eq_ignore_ascii_case(key))
            && !out.contains(&i)
        {
            out.push(i)
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    cell: u32,
    row: u32,
    rows: usize,
}
impl Geometry {
    fn fit(w: u32, h: u32) -> Result<Self> {
        if w < 560 || h < 310 {
            return Err("Apps needs more workspace".into());
        }
        let rows = ((h - TOP - 72) / 117).clamp(1, 5);
        Ok(Self {
            cell: ((w - 48) / 6).min(140),
            row: ((h - TOP - 72) / rows).min(134),
            rows: rows as usize,
        })
    }
    fn icon(self) -> u32 {
        (self.row - 48).min(self.cell - 20).min(72)
    }
    fn capacity(self) -> usize {
        COLS * self.rows
    }
    fn width(self) -> u32 {
        self.cell * 6 + 48
    }
    fn height(self) -> u32 {
        TOP + self.row * self.rows as u32 + 48
    }
    fn slot(self, n: usize) -> [u32; 4] {
        [
            (n % COLS) as u32 * self.cell,
            (n / COLS) as u32 * self.row,
            self.cell,
            self.row,
        ]
    }
}
/// The tiles on both pages that can glide from the old place to the new one without touching
/// another tile on the way (they all move on one spring, so side by side is no crossing).
fn glides(geo: Geometry, old: &[usize], new: &[usize]) -> HashSet<usize> {
    let place = |n: usize| {
        let [x, y, ..] = geo.slot(n);
        [x as f32, y as f32]
    };
    let room = [geo.cell as f32 - 16., geo.row as f32 - 16.];
    let from: HashMap<_, _> = old
        .iter()
        .enumerate()
        .map(|(n, &i)| (i, place(n)))
        .collect();
    let mut stay: HashSet<_> = new
        .iter()
        .copied()
        .filter(|i| from.contains_key(i))
        .collect();
    // When two are in each other's room, as a part of the way.
    let meet = |a: [[f32; 2]; 2], b: [[f32; 2]; 2]| {
        let (mut start, mut end) = (0f32, 1f32);
        for axis in 0..2 {
            let gap = a[0][axis] - b[0][axis];
            let step = a[1][axis] - b[1][axis] - gap;
            if step == 0. {
                if gap.abs() >= room[axis] {
                    return None;
                }
                continue;
            }
            let at = [(-room[axis] - gap) / step, (room[axis] - gap) / step];
            start = start.max(at[0].min(at[1]));
            end = end.min(at[0].max(at[1]));
        }
        (start < end).then_some(start)
    };
    loop {
        let worst = new
            .iter()
            .enumerate()
            .filter(|(_, i)| stay.contains(i))
            .filter_map(|(n, i)| {
                let way = [from[i], place(n)];
                let far = (way[0][0] - way[1][0]).hypot(way[0][1] - way[1][1]);
                let hit = far > 0.
                    && new.iter().enumerate().any(|(m, j)| {
                        let to = place(m);
                        i != j
                            && if stay.contains(j) {
                                meet(way, [from[j], to]).is_some()
                            } else {
                                // One that arrives where this one stood waits until it left.
                                meet(way, [to, to]).is_some_and(|at| at > 0.)
                            }
                    });
                hit.then_some((far, *i))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, i)) = worst else { return stay };
        stay.remove(&i);
    }
}
/// The open right-click menu of a folder, or (`picking`) its colours and symbols. It stands in
/// for `Library::menu`, which stays open under it.
#[derive(Clone, Copy)]
struct Dress {
    folder: usize,
    xy: [u32; 2],
    picking: bool,
    /// The row or cell under the pointer.
    hot: Option<usize>,
}
/// The folder melting into a new look: which pick it is and when its light has crossed.
#[derive(Clone, Copy)]
struct Melt {
    folder: usize,
    turn: usize,
    until: Instant,
}
struct Grid {
    looks: Arc<Looks>,
    dress: Option<Dress>,
    melt: Option<Melt>,
    /// Picks so far.
    turn: usize,
    lib: Library,
    geo: Geometry,
    index: Arc<Index>,
    items: Vec<usize>,
    tools: HashSet<usize>,
    recent: Vec<usize>,
    usage: Vec<u32>,
    games: HashSet<usize>,
    chip: usize,
    query: Vec<u16>,
    page: usize,
    base: usize,
    loaded: bool,
    paused: bool,
    lifted: Option<usize>,
    /// The plate is up but its first page is still on its way: no tiles or message yet.
    held: bool,
    fixture: bool,
    icons: HashMap<usize, Paint>,
    /// Apps Windows gave no picture for: they show the general app sign.
    bare: HashSet<usize>,
    front: HashSet<usize>,
    tiles: HashMap<usize, Node>,
    /// The key set each tile wears (none: the first).
    sets: HashMap<usize, usize>,
    /// What was on screen before the filters since the last tree: items, page and base.
    before: Option<(Vec<usize>, usize, usize)>,
    theme: Theme,
}
impl Grid {
    fn new(geo: Geometry, fixture: bool, theme: Theme) -> Self {
        let mut grid = Self {
            looks: if fixture {
                Looks::open(None)
            } else {
                glass_sys::folder_look::live()
            },
            dress: None,
            melt: None,
            turn: 0,
            lib: Library::default(),
            geo,
            fixture,
            theme,
            index: Arc::default(),
            items: vec![],
            tools: HashSet::new(),
            recent: vec![],
            usage: vec![],
            games: HashSet::new(),
            chip: 0,
            query: vec![],
            page: 0,
            base: 0,
            loaded: false,
            paused: false,
            lifted: None,
            held: false,
            icons: HashMap::new(),
            bare: HashSet::new(),
            front: HashSet::new(),
            tiles: HashMap::new(),
            sets: HashMap::new(),
            before: None,
        };
        if fixture {
            let names: Vec<_> = (0..216)
                .map(|i| {
                    fixture_name(i).map_or_else(
                        || {
                            if i < 29 {
                                format!("Design {i:03}")
                            } else {
                                format!("Studio{i:03}")
                            }
                        },
                        str::to_owned,
                    )
                })
                .collect();
            grid.index = Arc::new(Index::named_fixture(
                &names.iter().map(String::as_str).collect::<Vec<_>>(),
            ));
            grid.loaded = true;
            grid.recent = vec![2, 0, 3];
            grid.games.insert(11);
            grid.tools.insert(4);
            grid.group(&Options::new());
            grid.lib.dots.insert(3);
        }
        grid
    }
    /// The screen gave another layout: drop everything sized for the old one.
    fn fit(&mut self, geo: Geometry) -> bool {
        if self.geo == geo {
            return false;
        }
        self.geo = geo;
        self.tiles.clear();
        self.icons.clear();
        self.front.clear();
        (self.page, self.base) = (0, 0);
        true
    }
    fn retheme(&mut self, theme: Theme) -> bool {
        if !crate::restyled(&self.theme, &theme) {
            return false;
        }
        self.theme = theme;
        self.tiles.clear();
        true
    }
    fn set_index(&mut self, index: Arc<Index>, prefs: &Options) {
        let win = std::env::var("WINDIR").unwrap_or_default().to_lowercase();
        if self.loaded
            && self.index.apps().len() == index.apps().len()
            && self
                .index
                .apps()
                .iter()
                .zip(index.apps())
                .all(|(a, b)| a.identity() == b.identity() && a.name == b.name && a.same_art(b))
        {
            return;
        }
        self.tools = index
            .apps()
            .iter()
            .enumerate()
            .filter_map(|(i, a)| tool(a, &win).then_some(i))
            .collect();
        let history = crate::search::recent();
        let map: HashMap<_, _> = index
            .apps()
            .iter()
            .enumerate()
            .map(|(i, a)| (crate::search::token(a), i))
            .collect();
        self.usage = vec![0; index.apps().len()];
        self.recent.clear();
        for i in history
            .iter()
            .filter_map(|id| map.get(id))
            .copied()
            .chain(recent(value(prefs, "recent"), index.apps()))
        {
            self.usage[i] += 1;
            if !self.recent.contains(&i) {
                self.recent.push(i);
            }
        }
        let new_ids: HashMap<_, _> = index
            .apps()
            .iter()
            .enumerate()
            .map(|(i, a)| (id(a), i))
            .collect();
        self.icons = std::mem::take(&mut self.icons)
            .into_iter()
            .filter_map(|(i, icon)| {
                let old = self.index.apps().get(i)?;
                let next = *new_ids.get(id(old))?;
                old.same_art(&index.apps()[next]).then_some((next, icon))
            })
            .collect();
        self.tiles.clear();
        self.games.clear();
        self.bare.clear();
        self.front.clear();
        self.index = index;
        self.loaded = true;
        self.group(prefs);
        // The numbers of the old list mean other apps now.
        self.before = None;
    }
    /// The layer of a tile's part: `key` in the set its tile wears.
    fn on(&self, key: usize) -> usize {
        key + self.sets.get(&(key % TILE)).map_or(0, |set| set * SET)
    }
    /// A filter gave the page a new order: only the tiles with a free way glide, every other
    /// one leaves where it is and arrives where it belongs.
    fn part_ways(&mut self) {
        let Some((items, page, _)) = self.before.take() else {
            return;
        };
        let cap = self.geo.capacity();
        let old: Vec<_> = items.into_iter().skip(page * cap).take(cap).collect();
        let glide = glides(self.geo, &old, self.page_at(self.page));
        let end = ((self.base + 3) * cap).min(self.items.len());
        for &i in &self.items[(self.base * cap).min(end)..end] {
            if !glide.contains(&i) {
                let set = self.sets.entry(i).or_default();
                *set = (*set + 1) % SETS;
                self.tiles.remove(&i);
            }
        }
    }
    fn filter(&mut self) {
        let was = (std::mem::take(&mut self.items), self.page, self.base);
        self.before.get_or_insert(was);
        let apps = self.index.apps();
        if self.lib.revealing {
            self.items = self.lib.hidden.iter().copied().collect();
            self.items.sort_unstable();
            self.page = 0;
            self.base = 0;
            return;
        }
        self.items = if let Some(key) = self.lib.opened {
            self.lib.members(key).to_vec()
        } else if self.chip == 0 && self.query.is_empty() {
            self.lib.all(apps.len(), &self.tools)
        } else if !self.query.is_empty() {
            let query = String::from_utf16_lossy(&self.query);
            crate::search::ranked(&self.index, &query, &self.usage)
        } else if self.chip == 1 {
            self.recent.clone()
        } else {
            (0..apps.len())
                .filter(|i| match self.chip {
                    2 => self.games.contains(i),
                    3 => !self.tools.contains(i) && office(&apps[*i].name),
                    4 => self.tools.contains(i),
                    _ => !self.tools.contains(i),
                })
                .collect()
        };
        self.items.retain(|i| !self.lib.hidden.contains(i));
        self.page = 0;
        self.base = 0;
    }
    fn edit(&mut self, c: u16) -> bool {
        if c == 8 {
            if let Some(unit) = self.query.pop() {
                if (0xdc00..=0xdfff).contains(&unit) {
                    self.query.pop();
                }
            } else {
                return false;
            }
        } else if c >= 32
            && c != 127
            && self.query.len() < 128
            && !(self.query.len() == 127 && (0xd800..=0xdbff).contains(&c))
            && (!(0xdc00..=0xdfff).contains(&c)
                || self
                    .query
                    .last()
                    .is_some_and(|n| (0xd800..=0xdbff).contains(n)))
        {
            self.query.push(c)
        } else {
            return false;
        }
        self.filter();
        true
    }
    /// The grid can be drawn: the apps are known. Their icons come in as they load.
    fn ready(&self) -> bool {
        self.fixture || self.paused || self.loaded
    }
    /// The strip that pages now: the open folder's, else the grid's.
    fn strip(&self) -> usize {
        if self.lib.opened.is_some() {
            FOLDER_STRIP
        } else {
            STRIP
        }
    }
    fn count(&self) -> usize {
        self.items.len().div_ceil(self.geo.capacity()).max(1)
    }
    fn page_at(&self, p: usize) -> &[usize] {
        let start = (p * self.geo.capacity()).min(self.items.len());
        &self.items[start..(start + self.geo.capacity()).min(self.items.len())]
    }
    fn next(&self, d: isize) -> usize {
        self.page.saturating_add_signed(d).min(self.count() - 1)
    }
    fn shift(&self, scale: f32) -> f32 {
        -((self.page - self.base) as f32) * ((self.geo.width() - 48) as f32 * scale).round()
    }
    /// Where page `i`'s dot sits on the plate (DIP), while the dots show.
    fn dot_at(&self, i: usize) -> Option<[u32; 2]> {
        let dots = self.dots();
        if (self.lib.opened.is_some() && self.count() == 1) || !dots.contains(&i) {
            return None;
        }
        let (w, h) = (self.geo.width(), self.geo.height());
        Some([
            (w - dots.len() as u32 * 22) / 2 + 7 + (i - dots.start) as u32 * 22,
            h - 30,
        ])
    }
    fn dots(&self) -> std::ops::Range<usize> {
        let max = 21.min(self.count());
        let first = self.page.saturating_sub(max / 2).min(self.count() - max);
        first..first + max
    }
    fn folder_bounds(&self) -> [u32; 4] {
        let g = self.geo;
        let n = self.items.len().clamp(1, g.capacity());
        let cols = if n <= 4 {
            n
        } else if n <= 8 {
            4
        } else {
            COLS
        };
        let w = g.cell * cols as u32 + 32;
        let h = g.row * n.div_ceil(cols) as u32 + 88;
        [(g.width() - w) / 2, (g.height() - h) / 2, w, h]
    }
    fn slot(&self, n: usize) -> [u32; 4] {
        if self.lib.opened.is_none() {
            return self.geo.slot(n);
        }
        let [x, y, w, _] = self.folder_bounds();
        let cols = (w - 32) / self.geo.cell;
        [
            x - 8 + (n as u32 % cols) * self.geo.cell,
            y + 72 + (n as u32 / cols) * self.geo.row,
            self.geo.cell,
            self.geo.row,
        ]
    }
    fn regions(&self) -> Areas {
        let g = self.geo;
        if self.lib.menu.is_some() {
            // It has its own window (`Cards`); a click beside it closes it.
            return vec![(BACK, [0, 0, g.width(), g.height()])];
        }
        let mut areas = vec![(SEARCH, [(g.width() - 460) / 2, 22, 460, 46])];
        for i in 0..5 {
            areas.push((
                CHIP + i,
                [(g.width() - 410) / 2 + 82 * i as u32, 78, 82, 34],
            ))
        }
        if self.lib.opened.is_some() {
            let [x, y, w, _] = self.folder_bounds();
            areas = vec![(TITLE, [x + 16, y + 12, w - 32, 48])];
        } else if self.lib.revealing {
            areas.clear();
        }
        for (i, &app) in self.page_at(self.page).iter().enumerate() {
            let [x, y, w, h] = self.slot(i);
            areas.push((
                TILE + app,
                [
                    24 + x + 8,
                    if self.lib.opened.is_some() {
                        y + 4
                    } else {
                        TOP + y + 4
                    },
                    w - 16,
                    h - 8,
                ],
            ));
        }
        for (n, i) in self.dots().enumerate() {
            if self.lib.opened.is_some() && self.count() == 1 {
                break;
            }
            areas.push((
                DOT + i,
                [
                    (g.width() - self.dots().len() as u32 * 22) / 2 + n as u32 * 22,
                    g.height() - 42,
                    22,
                    32,
                ],
            ))
        }
        areas.push((BACK, [0, 0, g.width(), g.height()]));
        areas
    }
}
const TOOL_WORDS: &[&str] = &[
    "bug report",
    "install manager",
    "software update",
    "privacy view",
    "updater",
    "diagnostic",
    "driver",
    "(32-bit",
    "(64-bit",
    "repair",
    "setup",
    "help",
    "support",
    "feedback",
    "get started",
    "tips",
    "safe mode",
    "debug",
    "reset",
    "skinned",
    "kernel",
    "preferences",
    "health check",
    "control panel",
    "audio console",
    "back up",
    "backup",
    "shared albums",
];
const TOOL_NAMES: &[&str] = &[
    "character map",
    "component services",
    "computer management",
    "control panel",
    "defragment and optimise drives",
    "defragment and optimize drives",
    "disk clean-up",
    "disk cleanup",
    "event viewer",
    "iscsi initiator",
    "local security policy",
    "odbc data sources (32-bit)",
    "odbc data sources (64-bit)",
    "performance monitor",
    "print management",
    "recovery drive",
    "registry editor",
    "resource monitor",
    "services",
    "system configuration",
    "system information",
    "task scheduler",
    "windows fax and scan",
    "windows memory diagnostic",
    "windows powershell ise",
    "windows powershell ise (x86)",
    "windows powershell (x86)",
    "windows media player legacy",
    "xps viewer",
    "steps recorder",
    "quick assist",
    "remote desktop connection",
    "on-screen keyboard",
    "magnifier",
    "narrator",
    "windows speech recognition",
    "math input panel",
    "wordpad",
    "command prompt",
    "windows powershell",
    "click to do",
    "family",
    "windows backup",
    "windows tools",
    "dev home",
    "altserver",
    "alternative a2dp driver",
    "live captions",
    "voice access",
    "windows security",
    "phone link",
    "media player legacy",
    "run",
    "sharemouse.exe",
    "git cmd",
    "git gui",
    "power automate",
    "translucenttb",
    "nilesoft shell",
    "quicklook",
    "lghub",
    "lightshot",
    "microsoft defender",
    "myasus",
    "iloader",
    "sticky notes",
    "office language preferences",
    "game bar",
    "xbox game bar",
];

fn rect(w: u32, h: u32, fill: u32, radius: f32) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: fill,
            radius,
            border: None,
        },
    )?
    .continuous(true))
}
fn center(w: u32, h: u32, n: Node) -> (u32, u32, Node) {
    let (nw, nh) = n.size();
    (w.saturating_sub(nw) / 2, h.saturating_sub(nh) / 2, n)
}
fn fixture_name(i: usize) -> Option<&'static str> {
    [
        "Assistant",
        "Browser Home",
        "Browser Work",
        "Chat",
        "PowerShell",
        "Calendar",
        "Camera",
        "Clock",
        "Contacts",
        "Files",
        "Gallery",
        "Games",
        "Mail",
        "Maps",
        "Music",
        "Notes",
        "OneNote",
        "Outlook",
        "Photos",
        "Podcasts",
        "Recorder",
        "Settings",
        "Studio",
        "Weather",
        "Word",
        "Workspace",
    ]
    .get(i)
    .copied()
}
fn placeholder(ui: &Ui, i: usize, d: u32, key: usize) -> Result<Node> {
    const COLORS: [u32; 12] = [
        0xff8051de, 0xff0184ca, 0xff166be5, 0xff0eb969, 0xff48505e, 0xffeb5058, 0xff657186,
        0xff2a303e, 0xffef8550, 0xff3aa5df, 0xffd44f89, 0xff5156c6,
    ];
    const GLYPHS: [char; 26] = [
        '\u{E945}', '\u{E774}', '\u{E8B7}', '\u{E8F2}', '\u{E756}', '\u{E787}', '\u{E722}',
        '\u{E823}', '\u{E77B}', '\u{E8B7}', '\u{E91B}', '\u{E7FC}', '\u{E715}', '\u{E707}',
        '\u{E8D6}', '\u{E70F}', '\u{E70B}', '\u{E715}', '\u{EB9F}', '\u{E8D6}', '\u{E720}',
        '\u{E713}', '\u{E790}', '\u{E706}', '\u{E8A5}', '\u{E821}',
    ];
    let glyph = ui
        .symbol(GLYPHS[i % GLYPHS.len()], d as f32 * 0.51, 0xffffffff)?
        .keyed(key);
    Ok(rect(d, d, COLORS[i % 12], d as f32 * 0.235)?.with_children(vec![center(d, d, glyph)])?)
}
impl Grid {
    fn name(&self, i: usize) -> &str {
        self.lib
            .name(i)
            .unwrap_or_else(|| &self.index.apps()[i].name)
    }
    // Keep labels legible even when a clear plate sits over opposite-tone content.
    fn label_fill(&self) -> u32 {
        if self.theme.light {
            0x99ffffff
        } else {
            0x990e1119
        }
    }
    fn tile(&mut self, ui: &Ui, i: usize) -> Result<Node> {
        if let Some(node) = self.tiles.get(&i) {
            return Ok(node.clone());
        }
        let g = self.geo;
        let d = g.icon();
        let mut icon = self.icon(ui, i, d, self.on(GLYPH + i))?;
        if i >= FOLDER {
            icon = self.wear(ui, i, d, icon)?;
        }
        let label = ui
            .label(
                &self.name(i).replace(['\r', '\n'], " "),
                12.5,
                500,
                g.cell - 12,
                false,
                self.theme.ink,
            )?
            .keyed(self.on(NAME + i));
        // The placeholder and the real icon have their own keys under one stable
        // group (the launch swell's layer), so a late icon crossfades in.
        let real = i < FOLDER && self.icons.contains_key(&i);
        let icon = Node::leaf(d, d, Paint::Empty)?
            .keyed(self.on(2 * TILE + i))
            .with_children(vec![(
                0,
                0,
                icon.keyed(self.on((if real { 3 } else { 4 }) * TILE + i)),
            )])?;
        // Every tile keeps a clear lift shadow: holding a tile tints it in place
        // (no tree rebuild), letting go fades it out.
        let shadow = rect(
            d + 4,
            d + 4,
            if self.lifted == Some(i) { LIFT } else { 0 },
            d as f32 * 0.24 + 2.,
        )?
        .keyed(self.on(SHADOW + i));
        let (w, h) = label.size();
        let label = rect(w + 12, h + 4, self.label_fill(), 8.)?
            .keyed(self.on(LABEL + i))
            .with_children(vec![(6, 2, label)])?;
        let mut parts = vec![
            ((g.cell - d) / 2 - 2, 16, shadow),
            ((g.cell - d) / 2, 12, icon),
            ((g.cell - label.size().0) / 2, 20 + d, label),
        ];
        if self.lib.dots.contains(&i)
            || self
                .lib
                .members(i)
                .iter()
                .any(|app| self.lib.dots.contains(app))
        {
            parts.push((
                (g.cell + d) / 2 - 6,
                10,
                rect(10, 10, 0xff087cff, 5.)?.keyed(self.on(NEW_DOT + i)),
            ))
        }
        let node = Node::leaf(g.cell, g.row, Paint::Empty)?
            .keyed(self.on(TILE + i))
            .leaving(TILE_OUT)
            .accessible(self.name(i), Role::Button)
            .with_children(parts)?;
        self.tiles.insert(i, node.clone());
        Ok(node)
    }
    fn tree(&mut self, ui: &Ui, single: bool) -> Result<Node> {
        self.before = None;
        // Its light is off the tile: the next picture of the folder is without it.
        if let Some(m) = self.melt.take_if(|m| Instant::now() >= m.until) {
            self.tiles.remove(&m.folder);
        }
        let t = self.theme;
        let g = self.geo;
        let (w, h) = (g.width(), g.height());
        let mut parts = vec![];
        let text = if self.query.is_empty() {
            "Search Apps".to_owned()
        } else {
            String::from_utf16_lossy(&self.query)
        };
        let label = ui.label(
            &text,
            17.,
            400,
            396,
            false,
            if self.query.is_empty() {
                t.muted
            } else {
                t.ink
            },
        )?;
        let lens = ui.symbol('\u{E721}', 18., t.muted)?;
        let field = rect(
            460,
            46,
            if t.light {
                t.field
            } else {
                games_window::ui::thin(0xbb141822)
            },
            23.,
        )?;
        parts.push((
            (w - 460) / 2,
            22,
            field
                .keyed(SEARCH)
                .accessible(&text, Role::Button)
                .with_children(vec![
                    (18, (46 - lens.size().1) / 2, lens),
                    (49, (46 - label.size().1) / 2, label),
                ])?,
        ));
        for (n, title) in CHIPS.iter().enumerate() {
            let selected = self.chip == n && self.query.is_empty();
            let label = ui.label(
                title,
                13.5,
                if selected { 600 } else { 500 },
                76,
                false,
                if selected { 0xffffffff } else { t.ink },
            )?;
            let chip = rect(
                78,
                32,
                if selected {
                    0xff086ad7
                } else {
                    self.label_fill()
                },
                16.,
            )?
            .keyed(CHIP + n)
            .accessible(title, Role::Button)
            .with_children(vec![center(78, 32, label)])?;
            parts.push(((w - 410) / 2 + 2 + n as u32 * 82, 79, chip));
        }
        let width = w - 48;
        let opened = self.lib.opened.is_some();
        let mut keep = HashSet::new();
        // Under an open folder the grid stays exactly as it was.
        let under = if opened {
            let cap = g.capacity();
            let items = self.lib.background.clone();
            let mut tiles = vec![];
            for (n, i) in items
                .into_iter()
                .enumerate()
                .skip(self.lib.parent_base * cap)
                .take(3 * cap)
            {
                let [x, y, _, _] = g.slot(n % cap);
                let page = (n / cap - self.lib.parent_base) as u32;
                tiles.push((x + page * width, y, self.tile(ui, i)?));
                keep.insert(i);
            }
            let pages = tiles.len().div_ceil(cap).max(1) as u32;
            Some(
                Node::leaf(width * pages, h - TOP - 48, Paint::Empty)?
                    .keyed(STRIP)
                    .with_children(tiles)?
                    .horizontal_viewport(width)?
                    .keyed(VIEW),
            )
        } else {
            None
        };
        let height = if opened { h } else { h - TOP - 48 };
        let mut tiles = vec![];
        let first = if single { self.page } else { self.base };
        let pages = if single {
            1
        } else {
            (self.count() - first).min(3)
        };
        for p in 0..pages {
            for (n, i) in self.page_at(first + p).to_vec().into_iter().enumerate() {
                let [x, y, _, _] = self.slot(n);
                if !self.held {
                    tiles.push((x + p as u32 * width, y, self.tile(ui, i)?));
                }
                keep.insert(i);
            }
        }
        self.tiles.retain(|key, _| keep.contains(key));
        if self.items.is_empty() && !self.held {
            let text = if self.paused {
                "Paused while a game is running"
            } else if !self.loaded {
                "Loading Apps…"
            } else if self.query.is_empty() {
                "No apps in this category"
            } else {
                "No matching apps"
            };
            let label = ui
                .label(text, 17., 500, width - 24, false, t.ink)?
                .keyed(EMPTY_TEXT);
            let (lw, lh) = label.size();
            tiles.push(center(
                width,
                height,
                rect(lw + 24, lh + 12, self.label_fill(), 12.)?
                    .keyed(EMPTY)
                    .with_children(vec![(12, 6, label)])?,
            ));
        }
        let strip = Node::leaf(width * pages as u32, height, Paint::Empty)?
            .keyed(self.strip())
            .with_children(tiles)?
            .horizontal_viewport(width)?
            .keyed(if opened { FOLDER_VIEW } else { VIEW });
        if self.lib.revealing {
            parts.clear();
            let label = ui.label(
                "Hidden apps · Choose one to restore",
                18.,
                600,
                w - 60,
                false,
                t.ink,
            )?;
            parts.push(center(w, TOP, label));
        }
        if let Some(key) = self.lib.opened {
            let text = self.name(key).replace(['\n', '\r'], " ");
            if let Some(grid) = under {
                parts.push((24, TOP, grid));
            }
            // Dim and panel fade in (and out on close) instead of popping.
            let dim = rect(w, h, 0x87000000, 32.)?.keyed(DIM).entering(Appear {
                scale: 1.,
                ..Appear::ENTER
            });
            parts.push((0, 0, dim));
            let [x, y, c, r] = self.folder_bounds();
            let editing = self.lib.rename.is_some();
            let title = self
                .lib
                .rename
                .as_ref()
                .map_or(text, |v| format!("{}│", String::from_utf16_lossy(v)));
            let label = ui.label(&title, 21., 600, c - 52, false, t.ink)?;
            let field = rect(c - 32, 46, if editing { t.field } else { 0 }, 16.)?
                .keyed(TITLE)
                .accessible("Rename folder", Role::Button)
                .with_children(vec![center(c - 32, 46, label)])?;
            parts.push((
                x,
                y,
                // Icons lie right under it, in this same window: solid enough to hide them.
                rect(c, r, t.sheet | 0xf8000000, 30.)?
                    .keyed(FOLDER_PLATE)
                    .with_children(vec![(16, 12, field)])?,
            ));
        }
        parts.push((24, if opened { 0 } else { TOP }, strip));
        for (n, i) in self.dots().enumerate() {
            if self.lib.opened.is_some() && self.count() == 1 {
                break;
            }
            let dot = rect(8, 8, t.control, 4.)?
                .keyed(DOT + i)
                .accessible(&format!("Page {}", i + 1), Role::Button);
            parts.push((
                (w - self.dots().len() as u32 * 22) / 2 + 7 + n as u32 * 22,
                h - 30,
                dot,
            ));
        }
        if let Some([x, y]) = self.dot_at(self.page) {
            parts.push((x, y, rect(8, 8, t.ink, 4.)?.keyed(DOT_ON)));
        }
        Ok(rect(w, h, t.tint(), 32.)?
            .keyed(PLATE)
            .material(Material {
                wash: t.wash,
                frosted: t.frosted,
                squircle: true,
                active: true,
            })
            .with_children(parts)?)
    }
    /// The menu or the picker that is up.
    fn sheet(&self, ui: &Ui) -> Result<Option<Sheet>> {
        let Some(menu) = &self.lib.menu else {
            return Ok(None);
        };
        Ok(Some(match &self.dress {
            Some(d) => d.sheet(ui, self.theme, self.look(d.folder))?,
            None => menu.sheet(ui, self.theme)?,
        }))
    }
    /// A folder's look. A folder here is its apps: an automatic one is found again at every
    /// start, renamed or given another number, so each app keeps the look of its folder and the
    /// folder wears the one most of its coloured apps have (apps Glass sorted in later have none).
    fn look(&self, folder: usize) -> Look {
        let apps = self.lib.members(folder);
        let all: Vec<_> = (apps.iter())
            .map(|&i| self.looks.of(&self.token(i)))
            .collect();
        shared_look(&all)
    }
    fn token(&self, app: usize) -> String {
        format!("apps:{}", id(&self.index.apps()[app]))
    }
    /// Every app in `folder` has this look now.
    fn paint(&mut self, folder: usize, look: Look) {
        let apps = self.lib.members(folder);
        let ids: Vec<_> = apps.iter().map(|&i| self.token(i)).collect();
        self.looks.set(&ids, look);
        self.tiles.remove(&folder);
    }
    /// `merge`; the folder's look goes to its new app too, not the other way round.
    fn join(&mut self, app: usize, target: usize, profile: &mut Profile) -> Result<bool> {
        let look = self.look(target);
        let joined = self.merge(app, target, profile)?;
        if joined && let Some(&folder) = self.lib.member.get(&app) {
            self.paint(folder, look);
        }
        Ok(joined)
    }
    /// The keys of a look's layers on tile `i`, in the set the tile wears.
    fn worn(&self, i: usize) -> impl Fn(usize) -> usize + use<> {
        let set = self.sets.get(&i).copied().unwrap_or_default();
        move |n| LOOK + (set * looks::LAYERS + n) * TILE + i
    }
    /// Folder `i`'s plate and small icons (`icon`) in its look: a symbol takes the place of the
    /// small icons, a colour that of the plate's grey.
    fn wear(&self, ui: &Ui, i: usize, d: u32, icon: Node) -> Result<Node> {
        let look = self.look(i);
        let tint = looks::colour(look);
        let mut parts = vec![];
        if look.symbol().is_none() {
            parts.extend(icon.children().iter().map(|c| {
                let (x, y) = c.origin();
                (x, y, c.clone())
            }));
        }
        let ink = tint.map_or(self.theme.ink, |_| 0xffffffff);
        let radius = d as f32 * 0.235;
        parts.extend(looks::worn(
            ui,
            look,
            (d, radius),
            (d as f32 * 0.5, ink),
            self.melt.filter(|m| m.folder == i).map_or(0, |m| m.turn),
            self.worn(i),
        )?);
        Ok(rect(d, d, tint.unwrap_or(self.theme.field), radius)?
            .tint_duration(looks::MELT)
            .with_children(parts)?)
    }
    /// After `context`: a folder's menu has a row more, and is drawn here.
    fn offer(&mut self, k: usize, [x, y]: [f32; 2]) {
        self.dress = k
            .checked_sub(TILE)
            .filter(|&i| i >= FOLDER && self.lib.menu.is_some())
            .map(|folder| Dress {
                folder,
                xy: self.inside([x as u32, y as u32], menu_size(FOLDER_MENU.len())),
                picking: false,
                hot: None,
            });
    }
    /// The nearest place to `[x, y]` where something this big lies whole on the plate.
    fn inside(&self, [x, y]: [u32; 2], [w, h]: [u32; 2]) -> [u32; 2] {
        let far = |all: u32, own: u32| all.saturating_sub(own + 10).max(10);
        [
            x.clamp(10, far(self.geo.width(), w)),
            y.clamp(10, far(self.geo.height(), h)),
        ]
    }
    /// What a key does in the open menu or picker: the same events the mouse makes. None: nothing,
    /// and the menu stays.
    fn menu_key(&self, key: u16, shift: bool) -> Option<Event> {
        let menu = self.lib.menu.as_ref()?;
        let (first, count, lit) = match &self.dress {
            Some(d) => (d.keys().0, d.keys().1, d.hot),
            None => menu.walk(),
        };
        let row = match (key, shift) {
            (27, _) => return Some(Event::Close),
            (13 | 32, _) => return lit.map(|n| Event::Activate(first + n)),
            (39 | 40, _) | (9, false) => lit.map_or(0, |n| (n + 1) % count),
            (37 | 38, _) | (9, true) => lit.map_or(count - 1, |n| (n + count - 1) % count),
            _ => return None,
        };
        Some(Event::Hover(Some(first + row)))
    }
    /// What a folder's own menu does with `e`; None: nothing, the grid's menu code takes it.
    /// Some(true): a new look was picked, and the picker stays for the next one.
    fn dressing(&mut self, e: Option<Event>, motion: Motion) -> Option<bool> {
        self.lib.menu.as_ref()?;
        let d = self.dress.as_mut()?;
        match e? {
            Event::Hover(hit) => {
                let hot = hit.and_then(|k| d.spot(k));
                if d.hot == hot {
                    return None;
                }
                d.hot = hot;
                Some(false)
            }
            Event::Activate(k) if d.picking => {
                let (cell, folder) = (d.spot(k)?, d.folder);
                let was = self.look(folder);
                let look = looks::choose(was, cell);
                if look == was {
                    return Some(false);
                }
                self.paint(folder, look);
                if looks::sweeps(motion) {
                    self.turn += 1;
                    self.melt = Some(Melt {
                        folder,
                        turn: self.turn,
                        // (twice as long at the slowest speed)
                        until: Instant::now() + Duration::from_millis(1300),
                    });
                }
                Some(true)
            }
            Event::Activate(k) if d.spot(k) == Some(FOLDER_MENU.len() - 1) => {
                let folder = d.folder;
                let size = picker_size();
                // Beside the folder, which shows each pick at once.
                let at = self.page_at(self.page).iter().position(|&i| i == folder);
                let [x, y, w, _] = self.slot(at.unwrap_or_default());
                let (left, right) = (24 + x, 24 + x + w);
                let x = if right + size[0] + 10 <= self.geo.width() {
                    right
                } else {
                    left.saturating_sub(size[0])
                };
                self.dress = Some(Dress {
                    folder,
                    xy: self.inside([x, TOP + y], size),
                    picking: true,
                    hot: None,
                });
                Some(false)
            }
            _ => None,
        }
    }
    fn stagger(&self, host: &Host, m: Motion) -> Result<()> {
        for (n, &i) in self.page_at(self.page).iter().enumerate() {
            host.transition(self.on(TILE + i), tile_in(n), false, m)?
        }
        Ok(())
    }
}

impl Dress {
    /// The first row's or cell's key, and how many there are.
    fn keys(&self) -> (usize, usize) {
        if self.picking {
            (PICK, looks::CELLS)
        } else {
            (MENU_ROW, FOLDER_MENU.len())
        }
    }
    /// The row or cell that key `k` is.
    fn spot(&self, k: usize) -> Option<usize> {
        let (first, count) = self.keys();
        k.checked_sub(first).filter(|&n| n < count)
    }
    fn sheet(&self, ui: &Ui, t: Theme, look: Look) -> Result<Sheet> {
        if !self.picking {
            return menu_sheet(ui, t, self.xy, &FOLDER_MENU, MENU_ROW, self.hot);
        }
        let [dx, dy] = PICK_PAD;
        let cells = looks::picker(ui, look, '\u{e80a}', t.ink, self.hot, PICK)?;
        let cells = cells.into_iter().map(|(x, y, n)| (x + dx, y + dy, n));
        let at = |i| {
            let [x, y, w, h] = looks::cell(i);
            (PICK + i, [x + dx, y + dy, w, h])
        };
        Ok(Sheet {
            at: self.xy,
            node: card(t, picker_size(), cells.collect())?,
            areas: (0..looks::CELLS).map(at).collect(),
        })
    }
}

/// A menu over the grid: where it stands on the plate, its glass and its targets.
struct Sheet {
    at: [u32; 2],
    node: Node,
    areas: Areas,
}
fn picker_size() -> [u32; 2] {
    [0, 1].map(|i| looks::PICKER[i] + 2 * PICK_PAD[i])
}
fn menu_size(rows: usize) -> [u32; 2] {
    [202, rows as u32 * 36 + 8].map(|v| v + 2 * MENU_PAD)
}
/// `parts` on the glass of the Dock's menu (`dock::popups::plate`), which is alone in its window.
fn card(t: Theme, [w, h]: [u32; 2], parts: Vec<(u32, u32, Node)>) -> Result<Node> {
    let pick = |dark, light| if t.light { light } else { dark };
    let paint = Paint::Rect {
        argb: pick(0xda25282c, 0xdaf4f5f8),
        radius: 19.,
        border: Some(pick(0x46ffffff, 0x8cffffff)),
    };
    let glass = Node::leaf(w, h, paint)?
        .keyed(PICK_PLATE)
        .material(Material {
            wash: pick(0xa4222328, 0xa4f4f5f8),
            squircle: true,
            active: true,
            frosted: true,
        })
        .colour_fill()
        .with_children(parts)?;
    Ok(Node::leaf(w, h, Paint::Empty)?
        .transparent()
        .keyed(CARD)
        .with_children(vec![(0, 0, glass)])?)
}
/// The rows of `search::sheet` on that glass, clear of its bent rim.
fn menu_sheet(
    ui: &Ui,
    t: Theme,
    at: [u32; 2],
    labels: &[&str],
    key: usize,
    hot: Option<usize>,
) -> Result<Sheet> {
    let rows = crate::search::sheet(ui, t, labels, key, hot, |_| false)?;
    let parts = rows.children().iter().map(|n| {
        let (x, y) = n.origin();
        (x + MENU_PAD, y + MENU_PAD, n.clone())
    });
    let row = |n| {
        (
            key + n,
            [MENU_PAD + 4, MENU_PAD + 4 + n as u32 * 36, 194, 36],
        )
    };
    Ok(Sheet {
        at,
        node: card(t, menu_size(labels.len()), parts.collect())?,
        areas: (0..labels.len()).map(row).collect(),
    })
}
/// The menu or the picker over the grid. Its window is its own: glass blurs what lies behind its
/// window, and in the grid's own the icons and names showed through it sharp.
#[derive(Default)]
struct Cards<'a> {
    up: Option<Card<'a>>,
    /// On their way out.
    going: Vec<(Host<'a>, glass_ui::Done)>,
}
struct Card<'a> {
    host: Host<'a>,
    input: Input,
    keys: Vec<usize>,
    at: [u32; 2],
}
impl<'a> Cards<'a> {
    /// The window of `sheet` over the plate at `origin` (physical). It takes no focus: the keys
    /// stay with the grid. `percent` 0: a real one, not shown yet.
    fn window(ui: &'a Ui, sheet: &Sheet, origin: [i32; 2], percent: u32) -> Result<Host<'a>> {
        let was = glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
        let host = ui
            .host(Kind::Bar, &sheet.node, percent, false)
            .and_then(|mut host| {
                let px = |i: usize| (sheet.at[i] as f32 * host.scale()).round() as i32;
                host.place([origin[0] + px(0), origin[1] + px(1)], 0., 0)?;
                host.regions(&sheet.areas)?;
                Ok(host)
            });
        glass_sys::tint::draw_as(was);
        Ok(host?)
    }
    /// Shows what the grid says is up now. Another menu comes in while the old one leaves.
    fn follow(&mut self, ui: &'a Ui, grid: &Grid, origin: [i32; 2], m: Motion) -> Result<()> {
        let sheet = grid.sheet(ui)?;
        if let (Some(s), Some(c)) = (&sheet, &mut self.up)
            && s.at == c.at
            && s.areas.iter().map(|a| &a.0).eq(&c.keys)
        {
            return Ok(c.host.animate_tree(s.node.clone(), m)?);
        }
        self.leave(m)?;
        if let Some(s) = sheet {
            let host = Self::window(ui, &s, origin, 0)?;
            host.transition(CARD, CARD_IN, false, m)?;
            // A click on it would take the front from the grid, which then closes.
            host.keep_front();
            host.show_inactive()?;
            self.up = Some(Card {
                host,
                input: Input::default(),
                keys: s.areas.iter().map(|a| a.0).collect(),
                at: s.at,
            });
        }
        Ok(())
    }
    fn leave(&mut self, m: Motion) -> Result<()> {
        if let Some(mut c) = self.up.take() {
            // (clicks go to the grid at once)
            c.host.regions(&[])?;
            let done = c.host.batched(|h| h.transition(CARD, CARD_OUT, true, m))?;
            self.going.push((c.host, done));
        }
        Ok(())
    }
}

// Retained Image nodes share native-resolution pixels with the catalog worker.
type Slice = catalog::IconSlice;
/// The first page for the next opening: the app list (a newer one replaces it once it is read)
/// and one page of icons, about 3 MB at 200 %. It stays while a window uses it. No layout or
/// GPU object crosses STAs.
#[derive(Clone)]
struct Front {
    index: Arc<Index>,
    images: Vec<Slice>,
}
static FRONT: std::sync::Mutex<Option<Front>> = std::sync::Mutex::new(None);
impl Front {
    fn capture(grid: &Grid) -> Self {
        let front = grid.page_icons(1);
        let images = front
            .into_iter()
            .filter_map(|i| match grid.icons.get(&i)? {
                Paint::Image { width, bgra, .. } => Some((i, *width, bgra.clone())),
                _ => None,
            })
            .collect();
        Self {
            index: grid.index.clone(),
            images,
        }
    }
    fn restore(self, grid: &mut Grid, px: u32, prefs: &Options) {
        grid.set_index(self.index, prefs);
        grid.apply(
            Delivery::Icons(
                self.images
                    .into_iter()
                    .filter(|(_, d, _)| *d == px)
                    .collect(),
            ),
            prefs,
        );
    }
    /// Keep it for the next opening. A page that left before its icons came does not replace a
    /// full one of the same list.
    fn keep(self) {
        if let Ok(mut slot) = FRONT.lock()
            && !slot.as_ref().is_some_and(|old| {
                let same = |f: &Self| f.images.first().map(|image| image.1);
                Arc::ptr_eq(&old.index, &self.index)
                    && old.images.len() > self.images.len()
                    && (self.images.is_empty() || same(old) == same(&self))
            })
        {
            *slot = Some(self);
        }
    }
}
/// Read the app list and the first page's icons once, soon after the shell started: no window,
/// no graphics device. False: a game holds the screen (or Windows gave nothing), try later.
pub fn prepare() -> Result<bool> {
    if FRONT.lock().is_ok_and(|slot| slot.is_some()) {
        return Ok(true);
    }
    if desktop::Fullscreen::default().active(&[])? {
        return Ok(false);
    }
    let prefs = Profile::live()?.values;
    let first = screen()?;
    let geo = layout(first)?;
    let px = (geo.icon() as f32 * first.1 as f32 / 100.).round() as u32;
    let mut grid = Grid::new(geo, false, theme(0, &prefs));
    let mut feed = workers(px, &prefs, None)?;
    grid.fill_front(&mut feed, &prefs);
    if !grid.loaded || grid.index.apps().is_empty() {
        return Ok(false);
    }
    // An opening that came first has saved its own.
    if FRONT.lock().is_ok_and(|slot| slot.is_none()) {
        Front::capture(&grid).keep();
    }
    Ok(true)
}
/// Read every app's icon once, a few at a time, in the quiet after the shell started, so a
/// letter typed in Apps finds them ready (`store`). `rest` waits before each few and says when
/// to stop. The reading is done by `exe --read-icons`: what Windows keeps of every icon drawn
/// stays in the process that asked until it ends (measured: about 30 MB for 170 apps).
/// False: stopped early, by `rest` or a full screen; to be called again.
pub fn read_ahead(exe: &std::path::Path, mut rest: impl FnMut() -> bool) -> Result<bool> {
    use std::process::{Command, Stdio};
    let Some(index) = FRONT
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|front| front.index.clone()))
    else {
        return Ok(true);
    };
    let first = screen()?;
    let px = (layout(first)?.icon() as f32 * first.1 as f32 / 100.).round() as u32;
    let px = px.clamp(16, 256);
    let Some(skip) = index.apps().iter().position(|app| !store::has(app, px)) else {
        return Ok(true);
    };
    let ids: HashMap<_, _> = (index.apps().iter().enumerate())
        .map(|(i, app)| (id(app), i))
        .collect();
    let mut child = Command::new(exe)
        .args(["--read-icons", &px.to_string(), &skip.to_string()])
        // (the helper ends when this closes, however the shell ends)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    if let Some(mut pipe) = child.stdout.take() {
        let mut got = 0;
        while let Some((id, side, bytes)) = store::receive(&mut pipe) {
            if let Some(&i) = ids.get(id.as_str()) {
                store::put(&index, &[(i, side, bytes)], px);
            }
            got += 1;
            // (the helper waits on the full pipe meanwhile)
            if got % 4 == 0 && !rest() {
                // killed while the pipe is still open
                let _ = child.kill();
                child.wait()?;
                return Ok(false);
            }
        }
    }
    Ok(child.wait()?.code() != Some(HELD))
}
/// The helper's exit code when a full screen held it back.
pub const HELD: i32 = 2;
/// The other end of [`read_ahead`], a short-lived process: every app's icon from the `skip`th
/// into `out`. False: a full screen is up, so it ends rather than wait with its memory.
pub fn read_icons(px: u32, skip: usize, out: &mut impl std::io::Write) -> Result<bool> {
    let (pages, demand) = mpsc::channel();
    let feed = catalog::selected_icons(None, px, demand)?;
    let Update::Indexed(index) = feed.recv()? else {
        return Ok(false);
    };
    // From a multiple of four: a few that crossed one of the catalog's pages of 16 would come
    // back as two atlases, and the second would be lost.
    let ids: Vec<_> = (skip - skip % 4..index.apps().len()).collect();
    for few in ids.chunks(4) {
        pages.send(few.to_vec())?;
        let Update::Icons(atlas) = feed.recv()? else {
            return Ok(false);
        };
        for (i, side, bytes) in atlas.icons {
            // (a closed pipe: the shell has gone, a normal end)
            if store::send(out, id(&index.apps()[i]), side, &bytes).is_err() {
                return Ok(true);
            }
        }
    }
    Ok(true)
}
enum Delivery {
    Paused,
    Index(Arc<Index>),
    Icons(Vec<Slice>),
    /// The asked icons of the 16 apps from this one are in (a bit each): one of those still
    /// missing has none.
    Read(usize, u16),
    Games(HashSet<usize>),
    Done,
}

type ScanGames = Box<dyn FnOnce(Arc<Index>) -> std::io::Result<()> + Send>;
struct Feed {
    games: Option<ScanGames>,
    recv: mpsc::Receiver<Delivery>,
    pages: mpsc::Sender<Vec<usize>>,
    wanted: HashSet<usize>,
    px: u32,
}
impl Grid {
    fn band(&self) -> HashSet<usize> {
        let mut ids = self.page_icons(3);
        if self.lib.opened.is_some() {
            let cap = self.geo.capacity();
            let under = self.lib.background.iter();
            self.add_icons(
                under.skip(self.lib.parent_base * cap).take(3 * cap),
                &mut ids,
            );
        }
        ids
    }
    fn page_icons(&self, count: usize) -> HashSet<usize> {
        self.icons_for_pages(self.base..(self.base + count).min(self.count()))
    }
    fn icons_for_pages(&self, pages: std::ops::Range<usize>) -> HashSet<usize> {
        let mut ids = HashSet::new();
        for page in pages {
            self.add_icons(self.page_at(page).iter(), &mut ids);
        }
        ids
    }
    fn add_icons<'a>(&self, items: impl Iterator<Item = &'a usize>, ids: &mut HashSet<usize>) {
        for &i in items {
            if i < self.index.apps().len() {
                ids.insert(i);
            } else {
                ids.extend(self.lib.members(i).iter().take(4).copied())
            }
        }
    }
    fn request(&mut self, feed: &mut Feed) {
        // Game discovery walks installed libraries. Only this filter needs it.
        if self.loaded
            && self.chip == 2
            && self.query.is_empty()
            && let Some(scan) = feed.games.take()
        {
            let _ = scan(self.index.clone());
        }
        self.request_icons(feed, self.band());
    }
    // The parked window has no visible neighbours. Consume the catalog and its
    // bounded icon queue now, keeping only page one and no additional GPU tree.
    fn warm_front(&mut self, feed: &mut Feed, prefs: &Options, indexed: &mut bool) -> bool {
        let mut changed = false;
        while let Ok(mut msg) = feed.recv.try_recv() {
            if let Delivery::Icons(batch) = &mut msg {
                batch.retain(|(i, _, _)| feed.wanted.contains(i));
            }
            if matches!(msg, Delivery::Index(_)) {
                *indexed = true;
                feed.wanted.clear();
            }
            changed |= self.apply(msg, prefs);
        }
        if self.loaded && feed.wanted.is_empty() {
            self.request_icons(feed, self.page_icons(1));
        }
        changed
    }
    /// Wait for the app list and the first page's icons; ends when the worker is done, when a
    /// game takes the screen or when nothing came for 20 s.
    fn fill_front(&mut self, feed: &mut Feed, prefs: &Options) {
        while let Ok(msg) = feed.recv.recv_timeout(Duration::from_secs(20)) {
            let indexed = matches!(msg, Delivery::Index(_));
            if matches!(msg, Delivery::Paused | Delivery::Done) {
                return;
            }
            self.apply(msg, prefs);
            if indexed {
                self.request_icons(feed, self.page_icons(1));
                // Nothing more will be asked: the worker ends after this page.
                feed.pages = mpsc::channel().0;
            }
        }
    }
    fn request_icons(&mut self, feed: &mut Feed, wanted: HashSet<usize>) {
        if feed.wanted == wanted {
            return;
        }
        if self.base == 0
            && self.chip == 0
            && self.query.is_empty()
            && self.lib.opened.is_none()
            && !self.lib.revealing
        {
            self.front = self.page_icons(1);
        }
        // What was read stays while Apps is open (closing trims to page one), so a letter taken
        // back shows its icons at once.
        // Ask only for missing slots. A spread of folder thumbnails may
        // span many atlas pages, most of whose other apps aren't visible.
        let visible = self.icons_for_pages(self.page..self.page + 1);
        let mut pages: Vec<_> = wanted
            .iter()
            .copied()
            .filter(|i| !self.icons.contains_key(i))
            .collect();
        // Read ahead: here before this page is drawn.
        let ready = store::take(&self.index, &pages, feed.px);
        self.take_icons(ready);
        pages.retain(|i| !self.icons.contains_key(i));
        pages.sort_unstable_by_key(|i| (!visible.contains(i), *i));
        feed.wanted = wanted;
        let _ = feed.pages.send(pages);
    }
}
fn workers(px: u32, prefs: &Options, existing: Option<Arc<Index>>) -> Result<Feed> {
    let (pages, demand) = mpsc::channel();
    let px = px.clamp(16, 256);
    let feed = catalog::selected_icons(existing, px, demand)?;
    let (send, recv) = mpsc::sync_channel(2);
    let folders: Vec<_> = value(prefs, "games_folders")
        .split('|')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    let wake = preview::wake();
    let game_wake = preview::wake();
    let games = send.clone();
    let scan = move |index: Arc<Index>| {
        std::thread::Builder::new()
            .name("apps-games".into())
            .spawn(move || {
                if desktop::Fullscreen::default().active(&[]).unwrap_or(true) {
                    return;
                }
                let titles = games_window::scan::all(&folders);
                let names: HashSet<_> = titles.iter().map(|t| t.name.to_lowercase()).collect();
                let folders: Vec<_> = titles
                    .iter()
                    .filter_map(|t| t.folder.as_ref())
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("{}\\", s.trim_end_matches('\\').to_lowercase()))
                    .collect();
                let ids = index
                    .apps()
                    .iter()
                    .enumerate()
                    .filter_map(|(i, a)| {
                        (names.contains(&a.name.to_lowercase())
                            || folders.iter().any(|f| a.identity().0.starts_with(f)))
                        .then_some(i)
                    })
                    .collect();
                if games.send(Delivery::Games(ids)).is_ok() {
                    game_wake()
                }
            })
            .map(|_| ())
    };
    std::thread::Builder::new()
        .name("apps-slice".into())
        .spawn(move || {
            let index = loop {
                match feed.recv() {
                    Ok(Update::Paused) => {
                        if send.send(Delivery::Paused).is_err() {
                            return;
                        }
                        wake();
                    }
                    Ok(Update::Indexed(i)) => break Some(i),
                    Ok(Update::Icons(_)) => continue,
                    Err(_) => break None,
                }
            };
            if let Some(index) = index {
                if send.send(Delivery::Index(index.clone())).is_err() {
                    return;
                }
                wake();
                for msg in feed {
                    let Update::Icons(atlas) = msg else {
                        continue;
                    };
                    store::put(&index, &atlas.icons, px);
                    if send.send(Delivery::Icons(atlas.icons)).is_err()
                        || send.send(Delivery::Read(atlas.first, atlas.asked)).is_err()
                    {
                        return;
                    }
                    wake()
                }
            }
            if send.send(Delivery::Done).is_ok() {
                wake()
            }
        })?;
    Ok(Feed {
        games: Some(Box::new(scan)),
        recv,
        pages,
        wanted: HashSet::new(),
        px,
    })
}
impl Grid {
    /// Build this app's tile again, and its folder's; false if neither was drawn yet.
    fn redraw(&mut self, i: usize) -> bool {
        let folder = self.lib.member.get(&i).copied();
        let folder = folder.is_some_and(|f| self.tiles.remove(&f).is_some());
        self.tiles.remove(&i).is_some() || folder
    }
    fn take_icons(&mut self, batch: Vec<Slice>) -> bool {
        let mut update = false;
        for (i, d, bgra) in batch {
            self.icons.insert(
                i,
                Paint::Image {
                    width: d,
                    height: d,
                    bgra,
                },
            );
            update |= self.redraw(i);
        }
        update
    }
    fn apply(&mut self, msg: Delivery, prefs: &Options) -> bool {
        match msg {
            Delivery::Paused => {
                self.paused = true;
                true
            }
            Delivery::Index(index) => {
                self.paused = false;
                self.set_index(index, prefs);
                true
            }
            Delivery::Icons(batch) => self.take_icons(batch),
            Delivery::Read(first, asked) => {
                let band = self.band();
                let mut update = false;
                for i in (first..first + 16)
                    .filter(|i| asked & (1 << (i - first)) != 0 && band.contains(i))
                {
                    if !self.icons.contains_key(&i) && self.bare.insert(i) {
                        update |= self.redraw(i);
                    }
                }
                update
            }
            Delivery::Games(ids) => {
                self.games = ids;
                if self.chip == 2 && self.query.is_empty() {
                    self.filter();
                    true
                } else {
                    false
                }
            }
            Delivery::Done => {
                let change = !self.loaded || self.paused;
                self.paused = false;
                self.loaded = true;
                change
            }
        }
    }
}
fn instant(m: Motion) -> Motion {
    Motion { instant: true, ..m }
}
fn clip(host: &Host, g: &Grid) -> Result<()> {
    for id in [Some(VIEW), g.lib.opened.map(|_| FOLDER_VIEW)]
        .into_iter()
        .flatten()
    {
        let view = host.layer(id)?;
        view.SetClip(&view.Compositor()?.CreateInsetClip()?)?;
    }
    Ok(())
}
fn keys(host: &Host, g: &Grid) -> Result<Vec<usize>> {
    let mut regions = g.regions();
    for (id, _) in &mut regions {
        *id = g.on(*id);
    }
    host.regions(&regions)?;
    Ok(regions.into_iter().map(|(k, _)| k).collect())
}

/// A tile's event under its app's own number, whichever key set the tile wears.
fn plain(e: Event) -> Event {
    let k = |k: usize| k % SET;
    match e {
        Event::Hover(hit) => Event::Hover(hit.map(k)),
        Event::Move(id) => Event::Move(k(id)),
        Event::Focus(id) => Event::Focus(k(id)),
        Event::Press(id) => Event::Press(k(id)),
        Event::Activate(id) => Event::Activate(k(id)),
        Event::Context(id) => Event::Context(k(id)),
        Event::Middle(id) => Event::Middle(k(id)),
        Event::Wheel(id, d) => Event::Wheel(k(id), d),
        Event::HorizontalWheel(id, d) => Event::HorizontalWheel(k(id), d),
        Event::Drag(id, x, y) => Event::Drag(k(id), x, y),
        Event::Release(id) => Event::Release(k(id)),
        other => other,
    }
}

#[derive(Default)]
struct Swipe {
    offset: f32,
    /// The finger's own offset before edge resistance (the wheel adds to it).
    raw: f32,
    due: Option<Instant>,
    origin: Option<f32>,
    /// Last offset sample and the smoothed finger speed (px/s), for a flick.
    sample: Option<(f32, Instant)>,
    speed: f32,
    /// Pulled past the first or last page: a release only springs back.
    edge: bool,
}
impl Swipe {
    fn drag(&mut self, v: f32, page: usize, count: usize, w: f32, now: Instant) -> f32 {
        let blocked = (page == 0 && v > 0.) || (page + 1 == count && v < 0.);
        self.edge = blocked;
        self.raw = v.clamp(-w, w);
        // Past the first or last page: Apple's rubber band, (1 - 1/(x*0.55/d + 1)) * d.
        self.offset = if blocked {
            (1. - 1. / (self.raw.abs() * 0.55 / w + 1.)) * w * self.raw.signum()
        } else {
            self.raw
        };
        if let Some((x, t)) = self.sample {
            let dt = now.saturating_duration_since(t).as_secs_f32();
            if dt > 0. {
                self.speed = 0.6 * self.speed + 0.4 * (self.offset - x) / dt;
            }
        }
        self.sample = Some((self.offset, now));
        self.offset
    }
    /// Where the finger left the strip (offset from the page) and its speed (px/s; 0
    /// after a pause), for the release spring.
    fn release(&self, now: Instant) -> (f32, f32) {
        let moving = self
            .sample
            .is_some_and(|(_, t)| now.saturating_duration_since(t) < Duration::from_millis(100));
        (self.offset, if moving { self.speed } else { 0. })
    }
    /// Pages on a drag past 17 % of the width, or on a quick flick the same way.
    fn finish(&mut self, w: f32, now: Instant) -> isize {
        let dx = self.offset;
        // A pause before release is not a flick.
        let moving = self
            .sample
            .is_some_and(|(_, t)| now.saturating_duration_since(t) < Duration::from_millis(100));
        let flick = moving && self.speed.abs() > w * 0.5 && self.speed.signum() == dx.signum();
        let edge = self.edge;
        *self = Self::default();
        if edge {
            0
        } else if dx.abs() > w * 0.17 || (flick && dx.abs() > w * 0.02) {
            -dx.signum() as isize
        } else {
            0
        }
    }
}
#[derive(Default)]
struct Wheel {
    remainder: i32,
    last: Option<Instant>,
}
impl Wheel {
    fn page(&mut self, delta: i16, now: Instant) -> Option<isize> {
        if self
            .last
            .replace(now)
            .is_some_and(|t| now.saturating_duration_since(t) >= Duration::from_millis(400))
        {
            self.remainder = 0;
        }
        let wheel = &mut self.remainder;
        *wheel += i32::from(delta);
        if wheel.abs() < 120 {
            return None;
        }
        let step = -wheel.signum() as isize;
        *wheel %= 120;
        Some(step)
    }
}
fn paste_units(out: &mut Vec<u16>, text: &str, limit: usize) {
    for c in text.chars() {
        if out.len() + c.len_utf16() > limit {
            break;
        }
        out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
}
#[test]
fn paste_whole_characters() {
    for limit in [48, 128] {
        let mut text = vec![65; limit - 1];
        paste_units(&mut text, "😀Z", limit);
        assert_eq!(text.len(), limit - 1);
        text.pop();
        paste_units(&mut text, "😀Z", limit);
        assert_eq!(text.len(), limit);
        assert!(String::from_utf16(&text).is_ok());
    }
}
fn page_key(vk: u16) -> Option<isize> {
    match vk {
        33 | 37 | 38 => Some(-1),
        34 | 39 | 40 => Some(1),
        _ => None,
    }
}
fn event(key: u16, grid: &Grid) -> Option<Event> {
    if let Some(d) = page_key(key) {
        return Some(Event::Activate(DOT + grid.next(d)));
    }
    match key {
        13 => grid
            .page_at(grid.page)
            .first()
            .map(|i| Event::Activate(TILE + i)),
        27 => Some(Event::Close),
        32 => Some(Event::Character(32)),
        _ => None,
    }
}
fn motions(opts: &Options) -> Result<[Motion; 3]> {
    let windows = glass_ui::windows_motion()?;
    let battery = glass_sys::status::power().is_ok_and(|p| p.ac == Some(false));
    Ok([
        (Preset::Default, "apps_open"),
        (Preset::Snappy, "apps_open"),
        (Preset::Bouncy, "apps_launch"),
    ]
    .map(|(preset, id)| {
        Motion::resolve(
            preset,
            id,
            |k| opts.get(k).map(String::as_str),
            windows,
            battery,
            false,
        )
    }))
}

/// The room (the work area above the Dock) and display scale Apps is laid out for.
type Screen = ([i32; 4], u32);
fn screen() -> Result<Screen> {
    let a = desktop::work_area()?;
    let percent = preview::display().percent.max(50);
    let floor = preview::screen_height() as i32 - (dock_height() * percent / 100) as i32;
    let bottom = if preview::in_shell() {
        a.bottom.min(floor)
    } else {
        a.bottom
    };
    Ok(([a.left, a.top, a.right, bottom], percent))
}
/// How high the Dock stands from the bottom of the screen (DIP); 0 for one at the side. Apps
/// keeps clear of it: clear glass over the Dock showed it twice, straight and bent.
fn dock_height() -> u32 {
    let shared = glass_core::settings_dir().map(|d| d.join("glass-v2-settings.txt"));
    std::env::var_os("LOCALAPPDATA")
        .map(|d| std::path::PathBuf::from(d).join(r"GlassV2\Dock"))
        .and_then(|d| glass_core::Settings::open(&d, None).ok())
        .and_then(|s| {
            let shared = shared.as_deref().filter(|p| p.is_file());
            glass_core::dock::Model::load(&s, shared).ok()
        })
        .map_or_else(
            || dock_stands(Edge::Bottom, 48),
            |m| dock_stands(m.edge, m.size),
        )
}
/// shortcut: the plate (icon + 18) and its gap (8) as the Dock crate draws them, export them
/// there if they ever change.
fn dock_stands(edge: Edge, size: u32) -> u32 {
    if edge == Edge::Bottom { size + 26 } else { 0 }
}
/// How far below the top of its room the plate stands. Over a bottom Dock the spare space lies
/// on the Dock's side, where a magnified Dock reaches up into it.
fn drop_in(spare: f32, dip: f32, dock: bool) -> f32 {
    if dock {
        (spare / 2.).min(8. * dip)
    } else {
        spare / 2.
    }
}
fn layout(([left, top, right, bottom], percent): Screen) -> Result<Geometry> {
    Geometry::fit(
        (right - left) as u32 * 100 / percent,
        (bottom - top) as u32 * 100 / percent,
    )
}
fn theme(tone: u32, prefs: &Options) -> Theme {
    let settings = bar::config::settings(prefs.clone());
    Theme::new(tone, settings.wash, settings.frosted)
}
/// What lies behind the plate about to open at `at` (physical), as the picker's colour.
fn ground(fixture: bool, at: [i32; 4], scale: f32) -> u32 {
    if fixture {
        0x182233
    } else {
        glass_ui::tone_at(at, scale).ground()
    }
}

/// Seed the plate and tiles before the first frame, then show and take focus.
fn show(host: &Host, grid: &Grid, m: Motion) -> Result<Option<glass_ui::MenuFocus>> {
    host.transition(PLATE, OPEN, false, m)?;
    grid.stagger(host, m)?;
    crate::mark(1, 1);
    let focus = host.show_menu()?;
    crate::shown(1);
    Ok(Some(focus))
}
pub fn run(watch: Option<std::sync::Arc<preview::Surface>>) -> Result<()> {
    let fixture = watch.is_none();
    let mut fullscreen = desktop::Fullscreen::default();
    if fullscreen.active(&[])? {
        return Ok(());
    }
    let watch = match watch {
        Some(w) => w,
        None => {
            let Some(w) = preview::Surface::open("apps", true)? else {
                return Ok(());
            };
            std::sync::Arc::new(w)
        }
    };
    let ui = Ui::new()?;
    // The Apps plate follows the owner's Apps glass level (liquid by default).
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Apps));
    if !fixture && glass_sys::tint::generation() == 0 {
        glass_sys::tint::load();
    }
    let mut tint_generation = glass_sys::tint::generation();
    let mut profile = if fixture {
        Profile::default()
    } else {
        Profile::live()?
    };
    let (mut open, mut page, mut launch);
    let first = screen()?;
    let geo = layout(first)?;
    let mut grid = Grid::new(
        geo,
        fixture,
        theme(glass_ui::Tone::windows().ground(), &profile.values),
    );
    let start = |geo: Geometry, s: f32, prefs: &Options, index| {
        if fixture {
            Ok(None)
        } else {
            workers((geo.icon() as f32 * s).round() as u32, prefs, index).map(Some)
        }
    };
    let mut scale = first.1 as f32 / 100.;
    if !fixture && let Some(front) = FRONT.lock().ok().and_then(|slot| slot.clone()) {
        front.restore(
            &mut grid,
            (geo.icon() as f32 * scale).round().clamp(16., 256.) as u32,
            &profile.values,
        );
    }
    let mut feed = start(geo, scale, &profile.values, None)?;
    let mut retried = false;
    let mut changes = (!fixture)
        .then(|| catalog::Changes::new(preview::wake()).ok())
        .flatten();
    let mut indexed_while_parked = false;
    let mut away = crate::Away::new();
    'mount: loop {
        // Kept ready for days: each mount takes the screen and settings as they are now.
        if !fixture {
            profile.reload();
        }
        [open, page, launch] = motions(&profile.values)?;
        let mounted = screen()?;
        let geo = layout(mounted)?;
        let [left, top, right, bottom] = mounted.0;
        let (width, height) = ((right - left) as u32, (bottom - top) as u32);
        // Where the plate goes, in pixels.
        let at = {
            let s = mounted.1 as f32 / 100.;
            let [w, h] = [geo.width(), geo.height()].map(|v| v as f32 * s);
            [
                left + ((width as f32 - w) / 2.).round() as i32,
                top + drop_in(
                    height as f32 - h,
                    s,
                    preview::in_shell() && dock_height() > 0,
                )
                .round() as i32,
                w.round() as i32,
                h.round() as i32,
            ]
        };
        // A pre-warm only mounts (never shown) and waits parked for the first real open.
        let warm = watch.take_warm();
        // Dark or light from what is behind, before the first frame.
        let tone = if warm {
            glass_ui::Tone::windows().ground()
        } else {
            ground(fixture, at, mounted.1 as f32 / 100.)
        };
        grid.retheme(theme(tone, &profile.values));
        if grid.fit(geo) {
            feed = start(
                geo,
                scale,
                &profile.values,
                grid.loaded.then(|| grid.index.clone()),
            )?;
            retried = false;
        }
        if indexed_while_parked {
            grid.mark_seen(&mut profile)?;
            indexed_while_parked = false;
        }
        let mut late = (!grid.ready()).then(|| Instant::now() + HOLD);
        grid.held = late.is_some();
        let tree = grid.tree(&ui, true)?;
        let mut host = ui.host(Kind::Popup, &tree, 0, false)?;
        drop(tree);
        host.place([at[0], at[1]], 32., 12)?;
        let alternate = if fixture {
            apps::Alternate::preview(host.hwnd())
        } else {
            None
        };
        let mut targets = keys(&host, &grid)?;
        clip(&host, &grid)?;
        let mut cards = Cards::default();
        let mut strip = Transform::new(host.layer(STRIP)?)?;
        // The grid's strip while an open folder's pages instead.
        let mut under: Option<Transform> = None;
        let mut input = Input::default();
        input.separate_space();
        let mut swipe = Swipe::default();
        // The app to launch once its swell has played (the compositor says when).
        let mut pending: Option<(usize, glass_ui::Done)> = None;
        let mut tab: Option<usize> = None;
        let mut hot: Option<usize> = None;
        // Submit the visible page before mounting neighbours. A reopen used to
        // rebuild up to three pages immediately, on top of the first animation.
        if let Some(rx) = &mut feed {
            grid.request(rx);
        }
        let mut populate = Some(Instant::now() + Duration::from_millis(48));
        let mut check = Instant::now() + Duration::from_millis(500);
        let mut wheel = Wheel::default();
        let mut pressed = None;
        // The tile held down: it presses to 0.94 and springs back on release.
        let mut down: Option<usize> = None;
        // The folder picker's cell under the finger.
        let mut cell: Option<usize> = None;
        let mut hold: Option<(usize, Instant)> = None;
        let mut paging = false;
        // The page spring's end: the retained band is rebased once it lands.
        let mut settle: Option<glass_ui::Done> = None;
        // An edge nudge's lean; the strip springs back once it lands.
        let mut nudge: Option<glass_ui::Done> = None;
        let mut caught = false;
        if fullscreen.active(&[])? {
            return Ok(());
        }
        let mut drag: Option<(usize, Transform, [f32; 2])> = None;
        let mut focus = if warm {
            None
        } else {
            show(&host, &grid, open)?
        };
        if !fixture && focus.is_some() {
            away.open(Some(host.hwnd().0 as isize));
        }
        let mut dismiss = warm;
        loop {
            if watch.stopped() {
                break;
            }
            if watch.requested()
                || focus.as_ref().is_some_and(|f| f.lost())
                || alternate.as_ref().is_some_and(apps::Alternate::pressed)
                || away.pressed()
            {
                dismiss = true
            }
            if dismiss {
                away.open(None);
                cards.leave(open)?;
                if focus.take().is_some() {
                    // On its way out: what opens over it reads what lies behind both.
                    host.out_of_reads(true);
                    let done = host.batched(|h| h.transition(PLATE, CLOSE, true, open))?;
                    crate::settle(&mut host, &mut input, done)?;
                }
                cards = Cards::default();
                host.park();
                host.out_of_reads(false);
                dismiss = false;
                settle = None;
                nudge = None;
                pressed = None;
                down = None;
                hold = None;
                if let Some(i) = grid.lifted.take() {
                    grid.tiles.remove(&i);
                    host.tint_to(grid.on(SHADOW + i), 0, 0., Curve::Out, instant(page))?;
                }
                paging = false;
                caught = false;
                wheel = Wheel::default();
                if let Some(i) = tab.take().or(hot.take()) {
                    host.icon_depth(grid.on(2 * TILE + i), false, instant(page))?;
                }
                if let Some((_, mut tile, origin)) = drag.take() {
                    tile.target(origin, [1.; 2], instant(page))?
                }
                grid.lib.menu = None;
                grid.lib.revealing = false;
                grid.lib.rename = None;
                grid.lib.opened = None;
                grid.chip = 0;
                grid.query.clear();
                grid.filter();
                let front = grid.page_icons(1);
                grid.icons.retain(|id, _| front.contains(id));
                if let Some(rx) = &mut feed {
                    rx.wanted.clear();
                }
                host.set_tree(grid.tree(&ui, true)?)?;
                clip(&host, &grid)?;
                strip = Transform::new(host.layer(STRIP)?)?;
                under = None;
                targets = keys(&host, &grid)?;
                ui.trim_idle();
                strip.target([0.; 2], [1.; 2], instant(page))?;
                pending = None;
                input = Input::default();
                input.separate_space();
                swipe = Swipe::default();
                let mut updated = false;
                let parked = crate::Parked::now(1);
                loop {
                    if watch.stopped() {
                        return Ok(());
                    }
                    if (watch.requested() && !away.swallows())
                        || alternate.as_ref().is_some_and(apps::Alternate::pressed)
                    {
                        crate::mark(1, 0);
                        if !fullscreen.active(&[])? && !glass_sys::notifications::sharing() {
                            break;
                        }
                    } else {
                        Input::pump(&mut [])?;
                    }
                    if let Some(rx) = &mut feed {
                        updated |= grid.warm_front(rx, &profile.values, &mut indexed_while_parked);
                    }
                    let remaining = parked.remaining(fixture);
                    if remaining.is_zero() {
                        drop(alternate);
                        drop(strip);
                        drop(host);
                        grid.tiles.clear();
                        // Save the first page before waiting, so a failed wake keeps its icons.
                        if grid.loaded {
                            Front::capture(&grid).keep();
                        }
                        if !parked.wait(&ui, &watch)? {
                            return Ok(());
                        }
                        continue 'mount;
                    }
                    host.sync_dpi()?;
                    Input::wait_events(Some(&host), &watch.signals(), remaining)?;
                }
                host.sync_dpi()?;
                if indexed_while_parked {
                    grid.mark_seen(&mut profile)?;
                    indexed_while_parked = false;
                }
                if !fixture {
                    profile.reload();
                }
                if screen()? != mounted {
                    continue 'mount;
                }
                let tone = ground(fixture, at, scale);
                let restyled = grid.retheme(theme(tone, &profile.values));
                let generation = glass_sys::tint::generation();
                late = (!grid.ready()).then(|| Instant::now() + HOLD);
                let held = std::mem::replace(&mut grid.held, late.is_some()) != grid.held;
                if updated || restyled || held || generation != tint_generation {
                    tint_generation = generation;
                    host.set_tree(grid.tree(&ui, true)?)?;
                    clip(&host, &grid)?;
                    strip = Transform::new(host.layer(STRIP)?)?;
                    targets = keys(&host, &grid)?;
                }
                // Re-read reduce motion, power and game state on every open.
                [open, page, launch] = motions(&profile.values)?;
                check = Instant::now() + Duration::from_millis(500);
                focus = show(&host, &grid, open)?;
                if !fixture {
                    away.open(Some(host.hwnd().0 as isize));
                }
                if let Some(rx) = &mut feed {
                    grid.request(rx);
                }
                populate = Some(Instant::now() + Duration::from_millis(48));
                continue;
            }
            cards.going.retain(|(_, done)| !done.finished());
            let now = Instant::now();
            if now >= check {
                if fullscreen.active(&[])? {
                    dismiss = true;
                    continue;
                }
                check = now + Duration::from_millis(500)
            }
            let generation = glass_sys::tint::generation();
            let mut rebuild = generation != tint_generation
                || (populate.is_some_and(|due| now >= due) && grid.count() > 1);
            tint_generation = generation;
            if rebuild {
                grid.retheme(theme(grid.theme.tone, &profile.values));
            }
            if populate.is_some_and(|due| now >= due) {
                populate = None;
            }
            if settle.as_ref().is_some_and(glass_ui::Done::finished)
                && pressed.is_none()
                && swipe.due.is_none()
            {
                settle = None;
                grid.base = grid
                    .page
                    .saturating_sub(1)
                    .min(grid.count().saturating_sub(3));
                rebuild = true;
            }
            let was_loaded = grid.loaded;
            let mut filter = false;
            // Rebuild with enter/exit motion (menus, rename) without a filter's resets.
            let mut animate = false;
            let mut to = None;
            // A drag release: where the finger left the strip and its speed (px/s).
            let mut fling: Option<(f32, f32)> = None;
            // A wheel notch or arrow key past the first or last page (its direction).
            let mut edge = None;
            let mut e = if let Some((key, ctrl, shift)) = apps::key(host.hwnd()) {
                if key == 27 && shift {
                    break;
                }
                if ctrl && key == 86 {
                    if let Some(text) = glass_sys::lyrics_paste::read() {
                        let pasted = text.split_whitespace().collect::<Vec<_>>().join(" ");
                        if let Some(name) = &mut grid.lib.rename {
                            paste_units(name, &pasted.replace('|', ""), 48);
                        } else if !grid.lib.revealing {
                            grid.lib.opened = None;
                            paste_units(&mut grid.query, &pasted, 128);
                            grid.filter();
                        }
                        filter = true;
                    }
                    None
                } else if grid.lib.rename.is_some() && matches!(key, 13 | 27) {
                    if key == 13 {
                        grid.finish_name(&mut profile)?;
                    } else {
                        grid.lib.rename = None;
                    }
                    filter = true;
                    None
                } else if grid.lib.menu.is_some() {
                    grid.menu_key(key, shift)
                } else if key == 9 {
                    let active = grid.page_at(grid.page);
                    if !active.is_empty() {
                        let prev = tab.and_then(|id| active.iter().position(|&i| i == id));
                        let next = match (prev, shift) {
                            (Some(p), true) => (p + active.len() - 1) % active.len(),
                            (Some(p), false) => (p + 1) % active.len(),
                            (None, true) => active.len() - 1,
                            _ => 0,
                        };
                        if let Some(old) = tab.or(hot.take()) {
                            host.icon_depth(grid.on(2 * TILE + old), false, page)?;
                        }
                        tab = Some(active[next]);
                        host.icon_depth(grid.on(2 * TILE + active[next]), true, page)?;
                    }
                    continue;
                } else if key == 13 && tab.is_some() {
                    tab.map(|i| Event::Activate(TILE + i))
                } else {
                    edge = page_key(key).filter(|&d| grid.next(d) == grid.page);
                    event(key, &grid)
                }
            } else if let Some(c) = &mut cards.up {
                Input::pump(&mut [
                    (&mut input, &mut host, &targets),
                    (&mut c.input, &mut c.host, &c.keys),
                ])?
                // Off the plate and onto the menu: that says nothing about the menu's rows.
                .filter(|(i, e)| *i == 1 || !matches!(e, Event::Hover(_)))
                .map(|(_, e)| e)
            } else {
                input.poll(&mut host, &targets)?.map(plain)
            };
            let Some(focus) = &focus else {
                dismiss = true;
                continue;
            };
            if focus.lost() {
                dismiss = true;
                continue;
            }
            if let Some((i, swell)) = &pending {
                let (i, left) = (*i, swell.left());
                if matches!(e, Some(Event::Close)) {
                    dismiss = true;
                    continue;
                }
                if left.is_zero() {
                    if !fixture
                        && focus.active()
                        && !fullscreen.active(&[])?
                        && glass_sys::search::launch(&grid.index.apps()[i], 0)
                    {
                        crate::search::record(&grid.index.apps()[i]);
                        grid.clear_dot(i, &mut profile)?;
                        grid.recent.retain(|v| *v != i);
                        grid.recent.insert(0, i);
                        if let Some(count) = grid.usage.get_mut(i) {
                            *count += 1;
                        }
                        dismiss = true;
                        continue;
                    }
                    if fixture {
                        grid.clear_dot(i, &mut profile)?;
                        rebuild = true;
                    }
                    pending = None;
                } else {
                    if e.is_none() {
                        Input::wait(&host, left)?
                    }
                    continue;
                }
            }
            if host.scale() != scale {
                scale = host.scale();
                feed = start(
                    geo,
                    scale,
                    &profile.values,
                    grid.loaded.then(|| grid.index.clone()),
                )?;
                retried = false;
                grid.tiles.clear();
                grid.icons.clear();
                rebuild = true;
            }
            if pressed.is_none()
                && settle.is_none()
                && swipe.due.is_none()
                && pending.is_none()
                && grid.lib.menu.is_none()
                && grid.lib.rename.is_none()
                && changes.as_mut().is_some_and(catalog::Changes::changed)
            {
                feed = start(geo, scale, &profile.values, None)?;
                retried = false;
            }
            let mut disconnected = false;
            // (not on a pass that rebuilds anyway: icons that came by then come in on the next one)
            if let Some(rx) = &mut feed
                && !rebuild
                && settle.is_none()
                && pressed.is_none()
                && swipe.due.is_none()
                && grid.lib.menu.is_none()
                && grid.lib.rename.is_none()
                && matches!(e, None | Some(Event::Hover(_)))
            {
                // Keep the current page progressing even under continuous hover.
                let budget = if e.is_some() { 1 } else { 6 };
                for _ in 0..budget {
                    let msg = match rx.recv.try_recv() {
                        Ok(Delivery::Done) | Err(mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Ok(msg) => msg,
                    };
                    if let Delivery::Index(i) = &msg
                        && Arc::ptr_eq(i, &grid.index)
                    {
                        // Refresh replaces the channel even when the catalog
                        // reuses the same Arc. The new proxy has no pending work.
                        grid.request(rx);
                        rebuild |= grid.paused;
                        grid.paused = false;
                        continue;
                    }
                    let index = matches!(msg, Delivery::Index(_));
                    let late_icons =
                        was_loaded && matches!(msg, Delivery::Icons(_) | Delivery::Read(..));
                    let changed = grid.apply(msg, &profile.values);
                    rebuild |= changed;
                    // Icons that load behind the open grid fade in at their place.
                    animate |= changed && late_icons;
                    if index {
                        // A request made during refresh used the previous index's slots.
                        rx.wanted.clear();
                        grid.mark_seen(&mut profile)?
                    }
                }
            }
            // The app list is here: the page comes in on the plate that opened a moment ago.
            let landed = late.is_some_and(|at| now >= at || grid.ready());
            if landed {
                late = None;
                grid.held = false;
                rebuild = true;
            }
            if disconnected {
                if retried {
                    feed = None;
                    rebuild |= grid.apply(Delivery::Done, &profile.values);
                } else {
                    retried = true;
                    feed = start(geo, scale, &profile.values, None)?;
                }
            }
            if swipe.due.is_some_and(|at| now >= at) && e.is_none() {
                e = Some(Event::Release(BACK))
            }
            let width = (geo.width() - 48) as f32 * scale;
            // The stable inner icon survives late artwork. Its label and hit region stay flat.
            if let Some(Event::Hover(hit)) = e
                && pressed.is_none()
                && grid.lib.menu.is_none()
                && settle.is_none()
            {
                let next = hit.and_then(|id| id.checked_sub(TILE));
                if hot != next {
                    if let Some(old) = hot.take().or(tab.take()) {
                        host.icon_depth(grid.on(2 * TILE + old), false, page)?;
                    }
                    if let Some(i) = next {
                        host.icon_depth(grid.on(2 * TILE + i), true, page)?;
                    }
                    hot = next;
                }
            }
            let mut pivot = None;
            if let Some(Event::Press(k)) = e
                && (k >= TILE || k == BACK)
                && grid.lib.menu.is_none()
            {
                pressed = Some(now);
                let origin = strip.moving_origin().map(|[x, _]| x - grid.shift(scale));
                caught = settle.is_some() && origin.is_some_and(|x| x.abs() > 1.);
                swipe.origin = origin;
                if !caught
                    && (TILE..TILE + FOLDER).contains(&k)
                    && grid.chip == 0
                    && grid.lib.opened.is_none()
                    && !grid.lib.revealing
                    && grid.query.is_empty()
                {
                    hold = Some((k, now + Duration::from_millis(300)));
                }
                if !caught && k >= TILE {
                    if let Some(old) = hot.take().or(tab.take()) {
                        host.icon_depth(grid.on(2 * TILE + old), false, page)?;
                    }
                    host.press(grid.on(TILE + k), true, 0.94, page)?;
                    down = Some(k);
                }
                if caught {
                    swipe.offset = origin.unwrap_or_default();
                    strip.target(
                        [grid.shift(scale) + swipe.offset, 0.],
                        [1.; 2],
                        instant(page),
                    )?;
                }
            }
            if let Some(Event::Drag(k, dx, dy)) = e
                && k >= TILE
                && drag.is_none()
            {
                paging |= caught
                    || k >= TILE + FOLDER
                    || grid.lib.opened.is_some()
                    || grid.lib.revealing
                    || grid.chip != 0
                    || !grid.query.is_empty()
                    || pressed.is_none_or(|t| now.duration_since(t) < Duration::from_millis(300));
                if paging {
                    hold = None;
                    e = Some(Event::Drag(BACK, dx, dy));
                    if let Some(k) = down.take() {
                        host.press(grid.on(TILE + k), false, 1., page)?;
                    }
                }
            }
            if matches!(
                e,
                Some(Event::Release(_) | Event::Activate(_) | Event::Cancel | Event::Context(_))
            ) {
                if paging || caught {
                    e = Some(Event::Release(BACK));
                }
                paging = false;
                pressed = None;
                hold = None;
                if let Some(k) = down.take() {
                    host.press(grid.on(TILE + k), false, 1., page)?;
                }
                if let Some(i) = grid.lifted.take() {
                    grid.tiles.remove(&i);
                    host.tint_to(grid.on(SHADOW + i), 0, 200., Curve::Out, page)?;
                }
                caught = false;
            }
            if grid.lib.rename.is_some() && matches!(e, Some(Event::Close)) {
                grid.lib.rename = None;
                rebuild = true;
                e = None;
            }
            let mut melted = false;
            // A colour or symbol of a folder gives in under the finger, as in the Dock's picker.
            match e {
                Some(Event::Press(k))
                    if grid.dress.is_some_and(|d| d.picking && d.spot(k).is_some()) =>
                {
                    // (in the picker's own window: the grid's has no such layer)
                    if let Some(c) = &mut cards.up
                        && c.host.layer(k).is_ok()
                    {
                        cell = Some(k);
                        c.host.press(k, true, 0.85, page)?;
                    }
                }
                Some(Event::Release(_) | Event::Activate(_) | Event::Cancel | Event::Drag(..)) => {
                    if let Some(k) = cell.take()
                        && let Some(c) = &mut cards.up
                        && c.host.layer(k).is_ok()
                    {
                        c.host.press(k, false, 1., page)?;
                    }
                }
                _ => {}
            }
            if let Some(picked) = grid.dressing(e, page) {
                melted = picked && looks::sweeps(page);
                rebuild = true;
                animate = true;
                e = None;
            }
            if grid.lib.menu.is_some() {
                match e {
                    Some(Event::Activate(k)) => {
                        if !fixture && (!focus.active() || fullscreen.active(&[])?) {
                            dismiss = true;
                            continue;
                        }
                        e = grid.choose(k, &mut profile)?;
                        filter = true
                    }
                    Some(Event::Close | Event::Cancel | Event::Context(_)) => {
                        grid.lib.menu = None;
                        e = None;
                        rebuild = true;
                        animate = true
                    }
                    Some(Event::Hover(h)) => {
                        if grid.lib.menu.as_mut().is_some_and(|m| m.light(h)) {
                            rebuild = true;
                            animate = true
                        }
                        e = None
                    }
                    _ => e = None,
                }
            }
            if let Some((k, t)) = hold
                && now >= t
                && pressed.is_some()
            {
                hold = None;
                let p = host.layer(grid.on(k))?.Offset()?;
                grid.lifted = Some(k - TILE);
                host.tint_to(grid.on(SHADOW + k - TILE), LIFT, 100., Curve::Out, page)?;
                let mut layer = host.anchored(grid.on(k), [0.5; 2])?;
                if !page.fade && !page.instant {
                    layer.target([p.X, p.Y - 4. * scale], [1.06; 2], page)?;
                }
                drag = Some((k, layer, [p.X, p.Y]));
            }
            if let Some(Event::Drag(k, dx, dy)) = e
                && (TILE..TILE + FOLDER).contains(&k)
                && grid.chip == 0
                && grid.query.is_empty()
                && grid.lib.opened.is_none()
            {
                if drag.is_none() {
                    let layer = host.layer(grid.on(k))?;
                    let p = layer.Offset()?;
                    drag = Some((k, host.anchored(grid.on(k), [0.5; 2])?, [p.X, p.Y]));
                }
                if let Some((_, m, [x, y])) = &mut drag {
                    let zoom = if page.instant || page.fade { 1. } else { 1.06 };
                    m.target([*x + dx as f32, *y + dy as f32], [zoom; 2], instant(page))?
                }
            }
            if matches!(
                e,
                Some(Event::Release(_) | Event::Activate(_) | Event::Cancel | Event::Context(_))
            ) && let Some((from, mut tile, origin)) = drag.take()
            {
                tile.target(origin, [1.; 2], page)?;
                rebuild = true;
                animate = true;
                let [px, py] = input.position();
                if matches!(e, Some(Event::Release(_)))
                    && let Some((target, _)) =
                        grid.regions().into_iter().find(|(key, [x, y, w, h])| {
                            *key >= TILE
                                && px >= *x as f32
                                && px < (*x + *w) as f32
                                && py >= *y as f32
                                && py < (*y + *h) as f32
                        })
                {
                    filter = grid.join(from - TILE, target - TILE, &mut profile)?
                }
            }
            match e {
                Some(Event::Context(_)) if grid.lib.revealing => {}
                Some(Event::Context(k)) => {
                    grid.context(k, input.position());
                    grid.offer(k, input.position());
                    rebuild = true;
                    animate = true
                }
                Some(Event::Activate(TITLE)) if grid.lib.opened.is_some() => {
                    let key = grid.lib.opened.unwrap_or(FOLDER);
                    grid.lib.rename = Some(grid.name(key).encode_utf16().collect());
                    rebuild = true;
                    animate = true
                }
                Some(Event::Close | Event::Activate(BACK))
                    if grid.lib.opened.is_some() || grid.lib.revealing =>
                {
                    grid.leave();
                    filter = true
                }
                Some(Event::Close) if !grid.query.is_empty() => {
                    grid.query.clear();
                    grid.filter();
                    filter = true
                }
                Some(Event::Close | Event::Activate(BACK)) => {
                    dismiss = true;
                    continue;
                }
                Some(Event::Character(c)) if grid.lib.rename.is_some() => {
                    if let Some(text) = grid.lib.rename.as_mut() {
                        if c == 8 {
                            if text.pop().is_some_and(|u| (0xdc00..=0xdfff).contains(&u)) {
                                text.pop();
                            }
                        } else if c >= 32
                            && c != 124
                            && text.len() < 48
                            && !(text.len() == 47 && (0xd800..=0xdbff).contains(&c))
                            && (!(0xdc00..=0xdfff).contains(&c)
                                || text.last().is_some_and(|n| (0xd800..=0xdbff).contains(n)))
                        {
                            text.push(c)
                        }
                    }
                    rebuild = true;
                }
                Some(Event::Character(c)) => {
                    grid.lib.opened = None;
                    filter = grid.edit(c)
                }
                Some(Event::Activate(k)) if (CHIP..CHIP + 5).contains(&k) => {
                    grid.query.clear();
                    grid.lib.opened = None;
                    grid.chip = k - CHIP;
                    grid.filter();
                    filter = true;
                }
                Some(Event::Activate(k)) if (DOT..TILE).contains(&k) => {
                    to = Some((k - DOT).min(grid.count() - 1))
                }
                Some(Event::Activate(k))
                    if k >= TILE && grid.page_at(grid.page).contains(&(k - TILE)) =>
                {
                    if grid.lib.revealing {
                        grid.restore(k - TILE, &mut profile)?;
                        filter = true;
                    } else if k >= TILE + FOLDER {
                        pivot = grid.enter(k - TILE);
                        filter = true
                    } else {
                        let swell =
                            host.batched(|h| h.swell(grid.on(TILE + k), [1.18; 2], launch))?;
                        pending = Some((k - TILE, swell));
                    }
                }
                Some(Event::Wheel(_, delta)) => {
                    if let Some(d) = wheel.page(delta, now) {
                        if grid.next(d) == grid.page {
                            edge = Some(d)
                        } else {
                            to = Some(grid.next(d))
                        }
                    }
                }
                Some(Event::HorizontalWheel(_, delta)) => {
                    let dx = swipe.drag(
                        swipe.raw - f32::from(delta) * width / 600.,
                        grid.page,
                        grid.count(),
                        width,
                        now,
                    );
                    swipe.due = Some(now + Duration::from_millis(110));
                    strip.target([grid.shift(scale) + dx, 0.], [1.; 2], instant(page))?;
                }
                Some(Event::Press(BACK)) => {
                    swipe.origin = strip.moving_origin().map(|[x, _]| x - grid.shift(scale))
                }
                Some(Event::Drag(BACK, dx, _)) => {
                    let offset = swipe.drag(
                        dx as f32 + swipe.origin.unwrap_or_default(),
                        grid.page,
                        grid.count(),
                        width,
                        now,
                    );
                    strip.target([grid.shift(scale) + offset, 0.], [1.; 2], instant(page))?;
                }
                Some(Event::Release(BACK)) => {
                    let (offset, speed) = swipe.release(now);
                    fling = Some((grid.shift(scale) + offset, speed));
                    to = Some(grid.next(swipe.finish(width, now)))
                }
                Some(Event::Cancel) => to = Some(grid.page),
                _ => {}
            }
            if filter || to.is_some() {
                if let Some(old) = tab.take().or(hot.take()) {
                    host.icon_depth(grid.on(2 * TILE + old), false, page)?;
                }
                swipe = Swipe::default();
            }
            if let Some(d) = edge
                && to.is_none_or(|t| t == grid.page)
                && !page.instant
                && !page.fade
                && pressed.is_none()
            {
                // Past the last page the strip leans 24 DIP that way, then springs back.
                to = None;
                let shift = grid.shift(scale);
                let lean = [shift - d as f32 * 24. * scale, 0.];
                nudge = Some(host.batched(|_| strip.hop(&[(lean, 110.)], page))?);
            }
            if nudge.as_ref().is_some_and(glass_ui::Done::finished) {
                nudge = None;
                if pressed.is_none() && swipe.due.is_none() {
                    strip.target([grid.shift(scale), 0.], [1.; 2], page)?;
                }
            }
            if let Some(target) = to {
                let lit = grid.dot_at(grid.page);
                if !(grid.base..grid.base + 3).contains(&target) {
                    // Shift the retained band at a page boundary. Rebase the old
                    // position in this same commit, before starting the next flight.
                    let left = target < grid.page;
                    grid.base = if left {
                        target.saturating_sub(1)
                    } else {
                        target.saturating_sub(2)
                    };
                    rebuild = true;
                    grid.page = grid.page.clamp(grid.base, grid.base + 2);
                    strip.target([grid.shift(scale), 0.], [1.; 2], instant(page))?;
                }
                grid.page = target;
                if !rebuild && let Some(rx) = &mut feed {
                    // A page may change inside the same three-page band.
                    // Prioritise the new front before waiting for the slide.
                    rx.wanted.clear();
                    grid.request(rx);
                }
                if let (Some(a), Some(b)) = (lit, grid.dot_at(target))
                    && a != b
                {
                    let s = host.scale();
                    let at = |[x, y]: [u32; 2]| glass_ui::Bounds {
                        origin: [x as f32 * s, y as f32 * s],
                        size: [8. * s; 2],
                    };
                    host.flip(DOT_ON, (at(a), at(b)), page)?;
                }
                if !rebuild {
                    let shift = grid.shift(scale);
                    settle = Some(host.batched(|_| match fling.take() {
                        Some((at, speed)) => strip.fling([at, 0.], [shift, 0.], [speed, 0.], page),
                        None => strip.target([shift, 0.], [1.; 2], page),
                    })?);
                    targets = keys(&host, &grid)?;
                    continue;
                }
            }
            if filter || rebuild {
                populate = None;
                if let Some(rx) = &mut feed {
                    grid.request(rx)
                }
                if filter && under.is_none() && grid.lib.opened.is_none() {
                    // Another page was up: its tiles stand still at the strip's start first, so
                    // they too leave where they are.
                    if let Some((items, was, _)) =
                        grid.before.as_mut().filter(|(_, page, base)| page != base)
                    {
                        let (items, was) = (std::mem::take(items), *was);
                        let now = std::mem::replace(&mut grid.items, items);
                        let at = std::mem::replace(&mut grid.page, was);
                        let base = std::mem::replace(&mut grid.base, was);
                        host.set_tree(grid.tree(&ui, true)?)?;
                        strip.target([0.; 2], [1.; 2], instant(page))?;
                        grid.before = Some((std::mem::replace(&mut grid.items, now), was, was));
                        (grid.page, grid.base) = (at, base);
                    }
                    grid.part_ways();
                }
                let next = grid.tree(&ui, false)?;
                if filter || animate {
                    host.animate_tree(next, page)?
                } else {
                    host.set_tree(next)?;
                }
                cards.follow(&ui, &grid, [at[0], at[1]], page)?;
                if melted && let Some(m) = grid.melt {
                    let keys = grid.worn(m.folder);
                    looks::sweep(&host, grid.geo.icon(), m.turn, keys, page)?;
                }
                clip(&host, &grid)?;
                if grid.lib.opened.is_some() != under.is_some() {
                    strip = match under.take() {
                        Some(grid) => grid,
                        None => {
                            let own = Transform::new(host.layer(grid.strip())?)?;
                            under = Some(std::mem::replace(&mut strip, own));
                            strip
                        }
                    };
                }
                targets = keys(&host, &grid)?;
                if let Some(at) = pivot {
                    // The panel and its icons grow out of the tapped folder icon.
                    for id in [FOLDER_PLATE, FOLDER_VIEW] {
                        let l = host.layer(id)?;
                        let (o, z, s) = (l.Offset()?, l.Size()?, host.scale());
                        let pivot = [
                            (at[0] * s - o.X) / z.X.max(1.),
                            (at[1] * s - o.Y) / z.Y.max(1.),
                        ];
                        let mut layer = host.anchored(id, pivot)?;
                        if !page.instant && !page.fade {
                            host.seed(id, 0.18, if id == FOLDER_VIEW { 1. } else { 0. })?
                        }
                        layer.press(1., page)?;
                    }
                    host.ease(FOLDER_PLATE, "Opacity", 1., 150., Curve::Out, page)?;
                    grid.stagger(&host, page)?
                }
                if landed || !was_loaded && grid.loaded && !grid.held {
                    grid.stagger(&host, open)?
                }
                if filter
                    || to.is_some()
                    || settle.is_none() && pressed.is_none() && swipe.due.is_none()
                {
                    let shift = grid.shift(scale);
                    let m = if to.is_some() && !filter {
                        page
                    } else {
                        instant(page)
                    };
                    let done = host.batched(|_| strip.target([shift, 0.], [1.; 2], m))?;
                    if to.is_some() {
                        settle = Some(done);
                    }
                }
                if tab.is_some_and(|i| !grid.page_at(grid.page).contains(&i)) {
                    tab = None
                }
            } else if e.is_none() {
                let due = swipe
                    .due
                    .unwrap_or(check)
                    .min(check)
                    .min(hold.map_or(check, |(_, at)| at));
                let mut wait = due
                    .min(populate.unwrap_or(due))
                    .min(late.unwrap_or(due))
                    .saturating_duration_since(Instant::now());
                if let Some(d) = settle.as_ref().filter(|_| pressed.is_none()) {
                    wait = wait.min(d.left())
                }
                if let Some(d) = &nudge {
                    wait = wait.min(d.left())
                }
                for (_, d) in &cards.going {
                    wait = wait.min(d.left())
                }
                Input::wait_events(Some(&host), &watch.signals(), wait)?
            }
        }
        return Ok(());
    }
}

/// `--motion-frames`: full-screen Apps (synthetic grid, not focused) opens with the
/// tile stagger, is swiped across pages with a finger-like drag, nudges at the edge
/// and closes; WGC of its own window only.
pub fn frames(dir: &std::path::Path) -> Result<Vec<String>> {
    let ui = Ui::new()?;
    let full = |p, id| Motion::resolve(p, id, |_| None, true, false, false);
    let (open, page) = (
        full(Preset::Default, "apps_open"),
        full(Preset::Snappy, "apps_open"),
    );
    let area = desktop::work_area()?;
    let percent = preview::display().percent.max(50);
    let (width, height) = (
        (area.right - area.left) as u32,
        (area.bottom - area.top) as u32,
    );
    let geo = Geometry::fit(width * 100 / percent, height * 100 / percent)?;
    let mut grid = Grid::new(geo, true, Theme::new(0x142034, 0, false));
    let tree = grid.tree(&ui, false)?;
    // A preview host: never takes focus, clicks pass through to the desktop.
    let mut host = ui.host(Kind::Popup, &tree, percent, true)?;
    let center = |available: u32, size: u32| {
        ((available as f32 - size as f32 * host.scale()) / 2.).round() as i32
    };
    let origin = [
        area.left + center(width, geo.width()),
        area.top + center(height, geo.height()),
    ];
    host.place(origin, 32., 12)?;
    clip(&host, &grid)?;
    let scale = host.scale();
    let mut strip = Transform::new(host.layer(STRIP)?)?;
    // WGC needs a shown window: show it clear, then start capturing.
    host.seed(PLATE, 1., 0.)?;
    host.show_inactive()?;
    let mut rec = crate::frames::Rec::new(&host)?;
    rec.run(100)?;
    // Picture pass: the stagger 120 ms in, then cleared again (not measured).
    host.transition(PLATE, OPEN, false, open)?;
    grid.stagger(&host, open)?;
    rec.run(120)?;
    rec.shot(&host, PLATE, &dir.join("apps-mid-stagger.png"))?;
    host.seed(PLATE, 1., 0.)?;
    rec.run(300)?;
    rec.report("")?;
    let mut out = vec![];
    let t = Instant::now();
    host.transition(PLATE, OPEN, false, open)?;
    grid.stagger(&host, open)?;
    rec.handled(t);
    rec.run(600)?;
    out.push(rec.report("apps open (plate + tile stagger)")?);
    let lane = (geo.width() - 48) as f32 * scale;
    let last = grid.count().min(3) - 1;
    for target in [1, 2, 1, 0].into_iter().filter(|t| *t <= last) {
        let d = if target > grid.page { 1. } else { -1. };
        // A finger drags 35 % of a page over 14 frames, then lets go.
        for k in 1..=14 {
            let x = grid.shift(scale) - d * lane * 0.35 * k as f32 / 14.;
            strip.target([x, 0.], [1.; 2], instant(page))?;
            rec.frame()?;
        }
        // Released where the drag left it, at the drag's speed (one step per 120 Hz frame).
        let (at, speed) = (
            grid.shift(scale) - d * lane * 0.35,
            -d * lane * 0.35 / 14. * 120.,
        );
        let t = Instant::now();
        grid.page = target;
        let shift = grid.shift(scale);
        let done = host.batched(|_| strip.fling([at, 0.], [shift, 0.], [speed, 0.], page))?;
        rec.handled(t);
        rec.until(&done)?;
    }
    // Wheel past the first page: lean 24 DIP, spring back.
    let shift = grid.shift(scale);
    let done = host.batched(|_| strip.hop(&[([shift + 24. * scale, 0.], 110.)], page))?;
    rec.until(&done)?;
    let done = host.batched(|_| strip.target([shift, 0.], [1.; 2], page))?;
    rec.until(&done)?;
    out.push(rec.report(&format!(
        "apps page swipes ({} pages, drag + release) + edge nudge",
        last + 1
    ))?);
    let done = host.batched(|h| h.transition(PLATE, CLOSE, true, open))?;
    rec.until(&done)?;
    out.push(rec.report("apps close")?);
    host.park();
    Ok(out)
}
#[test]
fn a_white_app_icon_is_lifted_off_a_light_plate() -> Result<()> {
    let ui = Ui::new_proof()?;
    let white: std::sync::Arc<[u8]> = (0..48 * 48usize)
        .flat_map(|i| {
            let inside = (12..36).contains(&(i % 48)) && (12..36).contains(&(i / 48));
            [if inside { 255 } else { 0 }; 4]
        })
        .collect::<Vec<u8>>()
        .into();
    for (tone, lifted) in [(glass_ui::Tone::Light, true), (glass_ui::Tone::Dark, false)] {
        let mut g = fixture(tone.ground())?;
        g.icons.insert(
            0,
            Paint::Image {
                width: 48,
                height: 48,
                bgra: white.clone(),
            },
        );
        let node = g.icon(&ui, 0, 48, GLYPH)?;
        let Paint::Image { bgra, .. } = node.paint() else {
            panic!("a picture")
        };
        assert_eq!(bgra[..] != white[..], lifted, "{tone:?}");
    }
    Ok(())
}
// Proof contains only this process's synthetic labels, glyphs and background.
fn fixture(tone: u32) -> Result<Grid> {
    Ok(Grid::new(
        Geometry::fit(1040, 760)?,
        true,
        Theme::new(tone, 0, false),
    ))
}
pub fn proof() -> Result<()> {
    let ui = Ui::new_proof()?;
    for (name, tone) in [
        ("bright", 0xd6e5fd),
        ("dark", 0x142034),
        ("striped", 0x475775),
        ("hold", 0x142034),
        ("folder", 0x142034),
    ] {
        let mut g = fixture(tone)?;
        if name == "hold" {
            g.lifted = g.items.first().copied();
        }
        if name == "folder" {
            g.enter(FOLDER).ok_or("synthetic folder")?;
        }
        let content = g.tree(&ui, true)?;
        let (w, h) = (g.geo.width() + 80, g.geo.height() + 80);
        let mut parts = vec![];
        if name == "striped" {
            for x in (0..w).step_by(96) {
                parts.push((x, 0, rect(48.min(w - x), h, 0xff92a7c8, 0.)?));
            }
        }
        parts.push((40, 40, content));
        let bg = rect(w, h, 0xff000000 | tone, 0.)?.with_children(parts)?;
        glass_ui::diagnostics::png(
            std::path::Path::new(&format!("apps-{name}.png")),
            w * 2,
            h * 2,
            ui.offscreen(&bg, 200)?,
        )?;
    }
    Ok(())
}
/// Hidden Apps reopen the way the shell parks it: host dropped, tiles
/// cleared, Ui and device kept warm, 64 s idle, then remount to the first
/// composed frame (Review 22 #3). Also a cold start on a fresh Ui. Numeric only.
pub fn reopen() -> Result<()> {
    use glass_ui::diagnostics as diag;
    use std::io::Write;
    let mut fs = desktop::Fullscreen::default();
    let mut file = std::fs::File::create("apps-reopen.txt")?;
    let [open, _, _] = motions(&Options::new())?;
    let percent = preview::display().percent;
    // Trigger to first frame: tree, host, stagger, then the first DWM frame.
    fn mount<'a>(ui: &'a Ui, g: &mut Grid, open: Motion, percent: u32) -> Result<(Host<'a>, u128)> {
        let start = Instant::now();
        let clock = diag::clock()?;
        let root = Node::leaf(g.geo.width(), g.geo.height(), Paint::Empty)?
            .transparent()
            .with_children(vec![(0, 0, g.tree(ui, true)?)])?;
        let host = ui.host(Kind::Popup, &root, percent, false)?;
        clip(&host, g)?;
        if host.visible() {
            return Err("fixture visibility".into());
        }
        let mut observer = diag::Observer::proof(&host)?;
        g.stagger(&host, open)?;
        host.panel_visible(true, 0.)?;
        for _ in 0..250 {
            crate::wait_fixture(2)?;
            if let Some((t, w)) = observer.coverage(host.scale())?
                && t >= clock
                && w > 1
            {
                // QPC ticks are 100 ns.
                let ready = start.elapsed().as_micros() - ((diag::clock()? - t) / 10) as u128;
                drop(observer);
                return Ok((host, ready));
            }
        }
        Err("missing hidden opening frame".into())
    }
    fn check(fs: &mut desktop::Fullscreen) -> Result<()> {
        if fs.active(&[])? {
            return Err("fullscreen".into());
        }
        Ok(())
    }
    check(&mut fs)?;
    // Cold stages: Ui (dispatcher, compositor, device), grid, first frame.
    let cold = Instant::now();
    let ui = Ui::new_proof()?;
    let ui_us = cold.elapsed().as_micros();
    let mut g = fixture(0x142034)?;
    let grid_us = cold.elapsed().as_micros() - ui_us;
    let (host, first) = mount(&ui, &mut g, open, percent)?;
    writeln!(
        file,
        "cold_us={} ui_us={ui_us} grid_us={grid_us} first_mount_us={first}",
        cold.elapsed().as_micros()
    )?;
    // In the shell the bar already holds the device: a cold Apps thread
    // only adds its own dispatcher and compositor.
    let shell = std::thread::spawn(move || -> std::result::Result<String, String> {
        let run = || -> Result<String> {
            let cold = Instant::now();
            let ui = Ui::new_proof()?;
            let ui_us = cold.elapsed().as_micros();
            let mut g = fixture(0x142034)?;
            let (_host, first) = mount(&ui, &mut g, open, percent)?;
            Ok(format!(
                "shell_cold_us={} ui_us={ui_us} first_mount_us={first}",
                cold.elapsed().as_micros()
            ))
        };
        run().map_err(|e| e.to_string())
    })
    .join()
    .map_err(|_| "shell cold thread")??;
    writeln!(file, "{shell}")?;
    populate_sample(&mut g, host.scale(), 3)?;
    drop(host);
    let mut warm = vec![];
    for _ in 0..5 {
        check(&mut fs)?;
        let (host, us) = mount(&ui, &mut g, open, percent)?;
        warm.push(us);
        crate::wait_fixture(310)?;
        drop(host);
    }
    warm.sort_unstable();
    writeln!(file, "warm_us={warm:?}")?;
    // Park like Parked::wait: no host, tiles cleared, device trimmed and kept.
    g.tiles.clear();
    ui.trim_idle();
    let ws = glass_sys::sample()?.private_working_set;
    for _ in 0..64 {
        check(&mut fs)?;
        crate::wait_fixture(1000)?;
    }
    check(&mut fs)?;
    let (host, after) = mount(&ui, &mut g, open, percent)?;
    writeln!(
        file,
        "parked_ws={ws} after_64s_us={after} target_us=40000 pass={}",
        after <= 40_000
    )?;
    // Apps on AC keeps its window: hidden for 64 s, then only shown again.
    crate::wait_fixture(310)?;
    host.panel_visible(false, 0.)?;
    ui.trim_idle();
    let kept_ws = glass_sys::sample()?.private_working_set;
    for _ in 0..64 {
        check(&mut fs)?;
        crate::wait_fixture(1000)?;
    }
    let mut observer = diag::Observer::proof(&host)?;
    let start = Instant::now();
    let clock = diag::clock()?;
    g.stagger(&host, open)?;
    host.panel_visible(true, 0.)?;
    let mut shown = None;
    for _ in 0..250 {
        crate::wait_fixture(2)?;
        if let Some((t, w)) = observer.coverage(host.scale())?
            && t >= clock
            && w > 1
        {
            shown = Some(start.elapsed().as_micros() - ((diag::clock()? - t) / 10) as u128);
            break;
        }
    }
    let shown = shown.ok_or("missing hidden opening frame")?;
    writeln!(
        file,
        "kept_ws={kept_ws} kept_after_64s_us={shown} pass={}",
        shown <= 40_000
    )?;
    Ok(())
}
fn populate_sample(g: &mut Grid, scale: f32, pages: usize) -> Result<()> {
    let d = (g.geo.icon() as f32 * scale).round() as u32;
    let ids = g.page_icons(pages);
    let icons = std::thread::spawn(move || {
        ids.into_iter()
            .map(|i| {
                let data = [
                    (73 + i * 7 % 169) as u8,
                    (54 + i * 19 % 176) as u8,
                    (43 + i * 31 % 191) as u8,
                    255,
                ]
                .repeat((d * d) as usize);
                (i, d, Arc::from(data))
            })
            .collect()
    })
    .join()
    .map_err(|_| "sample worker")?;
    g.apply(Delivery::Icons(icons), &Options::new());
    Ok(())
}
pub fn memory_tree(ui: &Ui) -> Result<Node> {
    let mut g = fixture(0x142034)?;
    populate_sample(&mut g, preview::display().percent as f32 / 100., 1)?;
    g.tree(ui, true)
}
// The Shell probe runs only after the synthetic observer has been destroyed.
// It creates no observer, never receives foreground focus, and logs counts only.
fn page_during_load(ui: &Ui, file: &mut std::fs::File, page: Motion) -> Result<()> {
    use std::io::Write;
    let mut guard = desktop::Fullscreen::default();
    if guard.active(&[])? {
        return Err("fullscreen".into());
    }
    let mut g = fixture(0x142034)?;
    let mut host = ui.host(
        Kind::Popup,
        &g.tree(ui, false)?,
        preview::display().percent,
        false,
    )?;
    clip(&host, &g)?;
    if host.visible() {
        return Err("fixture visibility".into());
    }
    let px = (g.geo.icon() as f32 * host.scale()).round() as u32;
    let (send, demand) = mpsc::channel();
    let feed = catalog::paged(px, demand)?;
    let count = match feed.recv_timeout(Duration::from_secs(20))? {
        Update::Indexed(index) => index.apps().len(),
        _ => return Err("app indexing paused".into()),
    };
    let pages = count.div_ceil(16).min(6);
    if pages == 0 {
        return Err("empty app index".into());
    }
    let mut strip = Transform::new(host.layer(STRIP)?)?;
    let start = Instant::now();
    let before = glass_ui::diagnostics::timing()?.1;
    send.send((0..pages).collect())?;
    let mut batches = vec![];
    let mut flights = 0;
    while batches.len() < pages {
        if host.visible() || guard.active(&[])? || start.elapsed() > Duration::from_secs(30) {
            return Err("paged load interrupted".into());
        }
        g.page = 1 - g.page;
        strip.target([g.shift(host.scale()), 0.], [1.; 2], page)?;
        flights += 1;
        crate::wait_fixture(300)?;
        for msg in feed.try_iter() {
            if let Update::Icons(atlas) = msg {
                batches.push(atlas)
            } else {
                return Err("app indexing paused".into());
            }
        }
    }
    let drops = glass_ui::diagnostics::timing()?.1.saturating_sub(before);
    let wanted = g.band();
    for batch in batches {
        let mut icons = batch.icons;
        icons.retain(|(i, _, _)| wanted.contains(i));
        g.apply(Delivery::Icons(icons), &Options::new());
    }
    if g.icons.is_empty() {
        return Err("no decoded icons".into());
    }
    host.set_tree(g.tree(ui, false)?)?;
    clip(&host, &g)?;
    glass_ui::flush_frame()?;
    writeln!(
        file,
        "shell_icons={} px={px} flights={flights} flight_global_drops={drops}",
        g.icons.len()
    )?;
    Ok(())
}
pub fn budget() -> Result<()> {
    use glass_ui::diagnostics as diag;
    use std::io::Write;
    let mut fs = desktop::Fullscreen::default();
    if fs.active(&[])? {
        return Err("fullscreen".into());
    }
    let mut file = std::fs::File::create("apps-budget.txt")?;
    let cold = Instant::now();
    let ui = Ui::new_proof()?;
    let ui_us = cold.elapsed().as_micros();
    let base_ws = glass_sys::sample()?.private_working_set;
    let mut g = fixture(0x142034)?;
    let [open, page, _] = motions(&Options::new())?;
    // Capture the parent: Composition ignores opacity on the capture root itself.
    let root = Node::leaf(g.geo.width(), g.geo.height(), Paint::Empty)?
        .transparent()
        .with_children(vec![(0, 0, g.tree(&ui, true)?)])?;
    let mut host = ui.host(Kind::Popup, &root, preview::display().percent, false)?;
    clip(&host, &g)?;
    if host.visible() {
        return Err("fixture visibility".into());
    }
    g.stagger(&host, open)?;
    host.panel_visible(true, 0.)?;
    writeln!(
        file,
        "hidden=true base_ws={base_ws} apps={} ui_us={ui_us} cold_handler_us={} scale={} hz={} dwm_hz={}",
        g.index.apps().len(),
        cold.elapsed().as_micros(),
        host.scale(),
        diag::display_mode(&host)?.hz,
        diag::timing()?.0
    )?;
    // Have the neighbouring page mounted before starting the flight.
    let band = Node::leaf(g.geo.width(), g.geo.height(), Paint::Empty)?
        .transparent()
        .with_children(vec![(0, 0, g.tree(&ui, false)?)])?;
    host.set_tree(band)?;
    clip(&host, &g)?;
    let mut strip = Transform::new(host.layer(STRIP)?)?;
    let dropped = diag::timing()?.1;
    g.page = 1;
    strip.target([g.shift(host.scale()), 0.], [1.; 2], page)?;
    let load = Instant::now();
    populate_sample(&mut g, host.scale(), 3)?;
    writeln!(file, "resident_icons={}", g.icons.len())?;
    let loaded = load.elapsed().as_micros();
    crate::wait_fixture(310)?;
    let warm = Node::leaf(g.geo.width(), g.geo.height(), Paint::Empty)?
        .transparent()
        .with_children(vec![(0, 0, g.tree(&ui, false)?)])?;
    host.set_tree(warm)?;
    clip(&host, &g)?;
    strip = Transform::new(host.layer(STRIP)?)?;

    writeln!(
        file,
        "page_icons_us={loaded} global_drops={}",
        diag::timing()?.1.saturating_sub(dropped)
    )?;
    let mut observer = diag::Observer::proof(&host)?;
    let scale = host.scale();
    let adapter = host.adapter()?;
    let mut peak = 0;
    let mut max_gpu = 0;
    let pause = crate::wait_fixture;
    pause(400)?;
    for n in 0..50 {
        if fs.active(&[])? || host.visible() {
            return Err("budget interrupted".into());
        }
        for _ in 0..8 {
            if observer.coverage(scale)?.is_none() {
                break;
            }
        }
        host.panel_visible(false, 0.)?;
        pause(80)?;
        let mut clear = false;
        for _ in 0..64 {
            if let Some((_, 0)) = observer.coverage(scale)? {
                clear = true;
                break;
            }
            pause(2)?
        }
        if !clear {
            writeln!(file, "failed=clear")?;
            return Err("missing transparent frame".into());
        }
        g.page = 0;
        strip.target([0.; 2], [1.; 2], instant(page))?;
        let (vblank, period, _) = diag::refresh_grid()?;
        let start = diag::clock()?;
        g.stagger(&host, open)?;
        host.panel_visible(true, 0.)?;
        let end = diag::clock()?;
        let next = period - (end - vblank).rem_euclid(period);
        let mut first = None;
        for _ in 0..100 {
            pause(2)?;
            if let Some((t, w)) = observer.coverage(scale)?
                && t >= start
                && w > 1
            {
                first = Some(t);
                break;
            }
        }
        if first.is_none() {
            writeln!(file, "failed=first")?;
        }
        let t = first.ok_or("missing hidden opening frame")?;
        let refresh = 1 + ((t - end - next + period / 2).div_euclid(period)).max(0);
        g.page = 1;
        let move_start = Instant::now();
        strip.target([g.shift(scale), 0.], [1.; 2], page)?;
        let move_us = move_start.elapsed().as_micros();
        pause(310)?;
        let mem = glass_sys::sample()?;
        let (local, shared) = glass_sys::gpu_bytes(&adapter)?;
        peak = peak.max(mem.private_working_set);
        max_gpu = max_gpu.max(local + shared);
        writeln!(
            file,
            "cycle={n} handler_us={} opacity_proxy_us={} refresh={refresh} period_us={} page_handler_us={move_us} private={} peak_private={peak} commit={} peak_commit={} local={local} shared={shared} peak_gpu={max_gpu}",
            (end - start) / 10,
            (t - start) / 10,
            period / 10,
            mem.private_working_set,
            mem.private_commit,
            mem.peak_commit
        )?;
    }
    drop(observer);
    drop(strip);
    drop(host);
    drop(g);
    page_during_load(&ui, &mut file, page)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utility_launchers_stay_searchable() {
        let index = Index::named_fixture(&[
            "Apply Patch",
            "apply_patch.exe",
            "Windows App Cert Kit",
            "Windows App Certification Kit",
            "Patch Work",
        ]);
        for (i, a) in index.apps().iter().enumerate() {
            assert_eq!(tool(a, ""), i < 4);
            assert!(index.ranked(&a.name, &[]).contains(&i));
        }
    }

    #[test]
    #[ignore = "Real local launcher catalog, reports counts only"]
    fn local_launcher_cleanup() -> Result<()> {
        let (tx, req) = mpsc::channel();
        let rx = catalog::selected_icons(None, 128, req)?;
        let Update::Indexed(index) = rx.recv_timeout(Duration::from_secs(30))? else {
            return Err("waiting for fullscreen exit".into());
        };
        let mut ids = vec![];
        let mut helpers = 0;
        for (i, a) in index.apps().iter().enumerate() {
            let name = a.name.to_ascii_lowercase().replace([' ', '_', '-'], "");
            match name.trim_end_matches(".exe") {
                "ollama" | "ollamaapp" => ids.push(i),
                "applypatch" | "windowsappcertkit" | "windowsappcertificationkit" => {
                    helpers += 1;
                    assert!(tool(a, "") && index.ranked(&a.name, &[]).contains(&i));
                }
                _ => {}
            }
        }
        eprintln!("launcher_count={} helper_count={helpers}", ids.len());
        assert_eq!(ids.len(), 1);
        tx.send(ids.clone())?;
        let Update::Icons(atlas) = rx.recv_timeout(Duration::from_secs(20))? else {
            return Err("waiting for fullscreen exit".into());
        };
        let images = atlas.icons;
        let visible = images
            .iter()
            .filter(|(i, _, bytes)| {
                *i == ids[0] && bytes.as_chunks::<4>().0.iter().any(|p| p[3] != 0)
            })
            .count();
        eprintln!("visible_icon_count={visible}");
        assert_eq!(visible, 1);
        Ok(())
    }
    /// Opening a folder leaves every grid tile where it is (it used to throw them into the
    /// corner and fade them back), and the folder's plate hides the icons under it.
    #[test]
    fn a_folder_opens_over_a_grid_that_stays_still() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut g = fixture(0)?;
        (g.page, g.base) = (g.count() - 1, g.count() - 2);
        g.page = g.items.iter().position(|&i| i == FOLDER).expect("a folder") / g.geo.capacity();
        g.base = g.page.saturating_sub(1);
        let shown = g.page_at(g.page).to_vec();
        let at =
            |tree: &Node| -> Vec<_> { shown.iter().map(|&i| tree.rect_of(TILE + i)).collect() };
        let before = at(&g.tree(&ui, false)?);
        assert!(before.iter().all(Option::is_some));
        let icons = g.band();
        g.enter(FOLDER).ok_or("folder")?;
        for value in [0, 100] {
            glass_sys::tint::force_liquid(Some(value));
            g.theme = Theme::new(g.theme.tone, 0, false);
            g.tiles.clear();
            let tree = g.tree(&ui, false)?;
            glass_sys::tint::force_liquid(None);
            assert_eq!(at(&tree), before, "the grid moved");
            fn plate(n: &Node) -> Option<u32> {
                if n.key() == Some(FOLDER_PLATE)
                    && let Paint::Rect { argb, .. } = n.paint()
                {
                    return Some(*argb);
                }
                n.children().iter().find_map(plate)
            }
            assert!(plate(&tree).is_some_and(|c| c >> 24 >= 0xf0), "see-through");
        }
        assert!(g.band().is_superset(&icons), "the grid keeps its icons");
        g.leave();
        assert_eq!(at(&g.tree(&ui, false)?), before, "closing keeps it too");
        Ok(())
    }
    /// The first page comes in as soon as the apps are known: no icon holds it back.
    #[test]
    fn the_first_page_never_waits_for_its_icons() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut g = fixture(0)?;
        assert!(g.ready(), "synthetic apps bring theirs");
        (g.fixture, g.loaded) = (false, false);
        assert!(!g.ready(), "the list is still read");
        g.loaded = true;
        assert!(g.ready(), "no icon is here yet");
        let page = g.page_at(0).to_vec();
        let tree = g.tree(&ui, true)?;
        assert!(page.iter().all(|&i| tree.rect_of(TILE + i).is_some()));
        // An icon that comes later replaces its placeholder under the same group: a crossfade.
        let i = *page.iter().find(|i| **i < FOLDER).ok_or("an app")?;
        assert!(tree.rect_of(4 * TILE + i).is_some() && tree.rect_of(3 * TILE + i).is_none());
        g.icons.insert(i, Paint::Empty);
        g.tiles.clear();
        let tree = g.tree(&ui, true)?;
        assert!(tree.rect_of(4 * TILE + i).is_none() && tree.rect_of(3 * TILE + i).is_some());
        Ok(())
    }
    /// A letter brings apps of every page: with their icons read ahead, its first tree has them.
    #[test]
    fn a_letter_finds_the_icons_read_ahead() -> Result<()> {
        let _one = crate::apps::ONE_STORE.lock();
        // (a density no other test asks for)
        let px = 17;
        let ui = Ui::new_proof()?;
        let mut g = fixture(0)?;
        g.fixture = false;
        let all: Vec<Slice> = (0..g.index.apps().len())
            .map(|i| (i, px, vec![i as u8; (px * px * 4) as usize].into()))
            .collect();
        store::put(&g.index, &all, px);
        let (_keep, recv) = mpsc::channel();
        let (pages, demand) = mpsc::channel();
        let mut feed = Feed {
            games: None,
            recv,
            pages,
            wanted: HashSet::new(),
            px,
        };
        assert!(g.edit(u16::from(b's')));
        g.filter();
        g.request(&mut feed);
        let shown: Vec<_> = g
            .page_at(0)
            .iter()
            .copied()
            .filter(|i| *i < FOLDER)
            .collect();
        let tree = g.tree(&ui, false)?;
        assert!(shown.len() > 9);
        assert!(shown.iter().all(|i| tree.rect_of(3 * TILE + i).is_some()));
        assert!(demand.try_recv()?.is_empty(), "nothing is left to read");
        let i = shown[3];
        assert!(matches!(&g.icons[&i], Paint::Image { bgra, .. } if bgra[..] == all[i].2[..]));
        // Another density is read from Windows.
        assert!(store::take(&g.index, &shown, px + 1).is_empty());
        Ok(())
    }
    /// A tile still waiting is clear, never a grey block; the sign is for an app without a picture.
    #[test]
    fn a_waiting_icon_is_no_grey_block() -> Result<()> {
        fn inked(n: &Node, key: usize) -> Option<bool> {
            if n.key() == Some(key) {
                return Some(!matches!(n.paint(), Paint::Empty) || !n.children().is_empty());
            }
            n.children().iter().find_map(|c| inked(c, key))
        }
        let ui = Ui::new_proof()?;
        let mut g = fixture(0)?;
        g.fixture = false;
        let i = *g.page_at(0).iter().find(|i| **i < FOLDER).ok_or("an app")?;
        assert_eq!(inked(&g.tree(&ui, true)?, 4 * TILE + i), Some(false));
        let (first, bit) = (i / 16 * 16, 1 << (i % 16));
        // An answer that never asked for this app says nothing about it.
        assert!(!g.apply(Delivery::Read(first, 0), &Options::new()));
        assert!(g.apply(Delivery::Read(first, bit), &Options::new()));
        assert_eq!(inked(&g.tree(&ui, true)?, 4 * TILE + i), Some(true));
        assert!(!g.apply(Delivery::Read(first, bit), &Options::new()));
        Ok(())
    }
    /// What the store costs and gives on this PC: counts and times only.
    #[test]
    #[ignore = "Real local app icons, reports counts and times only"]
    fn local_read_ahead() -> Result<()> {
        assert!(prepare()?, "a game or a full screen is up");
        let start = Instant::now();
        // A built GlassV2.exe does the reading.
        let exe = std::env::var_os("GLASS_EXE").ok_or("GLASS_EXE")?;
        read_ahead(exe.as_ref(), || true)?;
        let read = start.elapsed();
        let index = (FRONT
            .lock()
            .ok()
            .and_then(|f| f.as_ref().map(|f| f.index.clone())))
        .ok_or("front")?;
        let first = screen()?;
        let px = (layout(first)?.icon() as f32 * first.1 as f32 / 100.).round() as u32;
        let ids: Vec<_> = (0..index.apps().len()).step_by(4).take(54).collect();
        let start = Instant::now();
        let got = store::take(&index, &ids, px);
        eprintln!(
            "apps={} px={px} read_ahead_ms={} asked={} ready={} take_us={}",
            index.apps().len(),
            read.as_millis(),
            ids.len(),
            got.len(),
            start.elapsed().as_micros()
        );
        assert_eq!(got.len(), ids.len(), "an icon was lost on the way");
        Ok(())
    }
    /// Everything on a tile belongs to its app: a part without a key goes to another tile when
    /// the list changes (names stood under other icons for a frame, then flew over them).
    #[test]
    fn every_part_of_a_tile_is_keyed_by_its_app() -> Result<()> {
        fn loose(n: &Node) -> usize {
            usize::from(n.key().is_none()) + n.children().iter().map(loose).sum::<usize>()
        }
        fn strip(n: &Node) -> Option<&Node> {
            if n.key() == Some(STRIP) {
                return Some(n);
            }
            n.children().iter().find_map(strip)
        }
        let ui = Ui::new_proof()?;
        let mut g = fixture(0)?;
        g.lib.dots = g.items.iter().copied().filter(|&i| i < FOLDER).collect();
        for fixture in [true, false] {
            (g.fixture, g.loaded) = (fixture, true);
            g.tiles.clear();
            let tree = g.tree(&ui, false)?;
            assert_eq!(strip(&tree).map(loose), Some(0));
        }
        g.query = "no such app".encode_utf16().collect();
        g.filter();
        let tree = g.tree(&ui, false)?;
        assert_eq!(strip(&tree).map(loose), Some(0));
        Ok(())
    }
    /// The plate ends above a bottom Dock, with the rows it has without one.
    #[test]
    fn the_plate_keeps_clear_of_the_dock() -> Result<()> {
        assert_eq!(dock_stands(Edge::Left, 48), 0);
        assert_eq!(drop_in(80., 2., true), 16.);
        assert_eq!(drop_in(12., 2., true), 6.);
        assert_eq!(drop_in(80., 2., false), 40.);
        let (bar, screen) = (32, 900);
        for size in [36, 48, 72] {
            let floor = screen - dock_stands(Edge::Bottom, size);
            let geo = Geometry::fit(1440, floor - bar)?;
            assert!(bar + (floor - bar - geo.height()) / 2 + geo.height() <= floor - 8);
            assert_eq!(geo.rows, if size == 72 { 4 } else { 5 });
        }
        Ok(())
    }
    #[test]
    fn band_is_bounded_and_changes_on_paging() -> Result<()> {
        let mut g = fixture(0)?;
        let initial = g.band();
        assert!(!initial.is_empty() && initial.len() <= g.geo.capacity() * 3 + 12);
        g.base = 5;
        assert!(initial.is_disjoint(&g.band()));
        Ok(())
    }
    /// Every Apps target presses: tiles on Apps' own press, the search field, chips and
    /// page dots on the engine's default. Only the page backdrop (BACK) is a region.
    #[test]
    fn every_button_presses() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut g = fixture(0)?;
        let tree = g.tree(&ui, false)?;
        let targets: Vec<_> = g.regions().into_iter().map(|(k, _)| k).collect();
        let tiles: Vec<_> = targets.iter().copied().filter(|&k| k >= TILE).collect();
        let gaps = glass_ui::diagnostics::press_gaps(&ui, &tree, &targets, &tiles)?;
        assert_eq!(gaps, [BACK], "targets with no press");
        Ok(())
    }
    #[test]
    fn pages_and_dots() -> Result<()> {
        let mut g = fixture(0)?;
        assert_eq!(g.geo.capacity(), 24);
        assert_eq!(g.count(), 9);
        assert_eq!(g.next(-1), 0);
        g.page = 8;
        g.base = 6;
        assert_eq!(g.next(1), 8);
        assert_eq!(g.shift(1.25), -2100.);
        assert_eq!(g.page_at(8).len(), 19);
        assert_eq!(page_key(34), Some(1));
        assert_eq!(page_key(37), Some(-1));
        assert_eq!(g.regions().last().map(|r| r.0), Some(BACK));
        Ok(())
    }
    #[test]
    fn chips_and_search() -> Result<()> {
        let mut g = fixture(0)?;
        for (chip, count) in [(0, 211), (1, 3), (2, 1), (3, 3), (4, 1)] {
            g.chip = chip;
            g.filter();
            assert_eq!(g.items.len(), count)
        }
        for c in "Browser W".encode_utf16() {
            assert!(g.edit(c))
        }
        assert_eq!(g.items.first(), Some(&2));
        assert_eq!(event(13, &g), Some(Event::Activate(TILE + 2)));
        g.edit(8);
        assert!(g.items.contains(&1));
        assert!(office("Microsoft Outlook (new)"));
        assert!(!office("WordPad"));
        assert!(office("LibreOffice Writer"));
        assert!(!office("WPScript"));
        assert_eq!(
            recent(
                "Fixture002!App*1|Fixture000!App*3|missing*4",
                g.index.apps()
            ),
            [2, 0]
        );
        Ok(())
    }
    #[test]
    fn refresh_preserves_icons_even_if_order_changes() -> Result<()> {
        let mut g = fixture(0)?;
        g.set_index(
            Arc::new(Index::named_fixture(&["Alpha", "Beta"])),
            &Options::new(),
        );
        let old = g.index.clone();
        g.icons.insert(0, Paint::Empty);
        g.set_index(
            Arc::new(Index::named_fixture(&["Alpha", "Beta"])),
            &Options::new(),
        );
        assert!(Arc::ptr_eq(&old, &g.index));
        // The larger catalog introduces new apps before fixture slot zero.
        g.set_index(Arc::new(Index::fixture()), &Options::new());
        let moved = g
            .index
            .apps()
            .iter()
            .position(|a| id(a) == id(&old.apps()[0]))
            .expect("fixture");
        assert_ne!(moved, 0);
        assert!(g.icons.contains_key(&moved));
        Ok(())
    }
    #[test]
    fn parked_grid_requests_only_the_front_and_keeps_its_icons() -> Result<()> {
        let mut grid = fixture(0)?;
        let front = grid.page_icons(1);
        let i = *front.iter().next().expect("front");
        let other = *grid
            .band()
            .difference(&front)
            .next()
            .expect("adjacent page");
        let (tx, recv) = mpsc::channel();
        let (pages, demand) = mpsc::channel();
        let (started, scans) = mpsc::channel();
        let mut feed = Feed {
            games: Some(Box::new(move |_| {
                let _ = started.send(());
                Ok(())
            })),
            recv,
            pages,
            wanted: HashSet::new(),
            px: 0,
        };
        let mut indexed = false;
        grid.warm_front(&mut feed, &Options::new(), &mut indexed);
        let requested = demand.try_recv()?;
        assert_eq!(feed.wanted, front);
        assert!(front.iter().all(|id| requested.contains(id)));
        tx.send(Delivery::Icons(vec![
            (i, 2, vec![0; 16].into()),
            (other, 2, vec![0; 16].into()),
        ]))
        .expect("delivery");
        grid.warm_front(&mut feed, &Options::new(), &mut indexed);
        assert!(grid.icons.contains_key(&i) && !grid.icons.contains_key(&other));
        assert!(demand.try_recv().is_err());
        grid.request(&mut feed);
        assert_eq!(feed.wanted, grid.band());
        assert!(scans.try_recv().is_err());
        grid.chip = 2;
        grid.request(&mut feed);
        grid.request(&mut feed);
        assert_eq!(scans.try_iter().count(), 1);
        Ok(())
    }
    #[test]
    fn retired_front_reuses_only_matching_density() -> Result<()> {
        let mut g = fixture(0)?;
        let i = *g.page_icons(1).iter().next().expect("front");
        g.apply(
            Delivery::Icons(vec![(i, 2, vec![0; 16].into())]),
            &Options::new(),
        );
        let mut next = Grid::new(g.geo, false, Theme::new(0, 0, false));
        Front::capture(&g).restore(&mut next, 2, &Options::new());
        assert!(Arc::ptr_eq(&g.index, &next.index));
        assert!(next.icons.contains_key(&i));
        let mut changed = fixture(0)?;
        Front::capture(&g).restore(&mut changed, 3, &Options::new());
        assert!(!changed.icons.contains_key(&i));
        Ok(())
    }
    /// The page of another opening is kept whole: also when the catalog let its list go, when a
    /// window that left early has fewer icons, and after it was used once.
    #[test]
    fn the_first_page_is_ready_from_the_start() -> Result<()> {
        let prefs = Options::new();
        let source = fixture(0)?;
        let icon = |i| (i, 2, Arc::from(vec![9; 16]));
        let (tx, recv) = mpsc::channel();
        let (pages, demand) = mpsc::channel();
        let mut feed = Feed {
            games: None,
            recv,
            pages,
            wanted: HashSet::new(),
            px: 0,
        };
        let index = source.index.clone();
        let worker = std::thread::spawn(move || {
            let _ = tx.send(Delivery::Index(index));
            // One icon a time, and an end only once nothing more can be asked.
            for page in demand {
                for i in page {
                    let _ = tx.send(Delivery::Icons(vec![icon(i)]));
                }
            }
            let _ = tx.send(Delivery::Done);
        });
        let mut grid = Grid::new(source.geo, false, Theme::new(0, 0, false));
        grid.fill_front(&mut feed, &prefs);
        worker.join().map_err(|_| "worker")?;
        let front = grid.page_icons(1);
        assert!(!front.is_empty() && front.iter().all(|i| grid.icons.contains_key(i)));
        let old = FRONT.lock().ok().and_then(|mut slot| slot.take());
        Front::capture(&grid).keep();
        grid.icons.clear();
        Front::capture(&grid).keep();
        drop((grid, source));
        for _ in 0..2 {
            let kept = FRONT.lock().ok().and_then(|slot| slot.clone());
            let mut next = Grid::new(Geometry::fit(1280, 744)?, false, Theme::new(0, 0, false));
            assert!(!next.ready());
            kept.ok_or("nothing kept")?.restore(&mut next, 2, &prefs);
            assert!(next.ready() && front.iter().all(|i| next.icons.contains_key(i)));
        }
        if let Ok(mut slot) = FRONT.lock() {
            *slot = old;
        }
        Ok(())
    }
    /// A filter: nobody's way crosses another tile, and one that may not glide is another tile
    /// for the window (it fades out here and in there).
    #[test]
    fn tiles_never_cross_while_searching() -> Result<()> {
        let geo = Geometry::fit(1280, 744)?;
        let on = |old: &[usize], new: &[usize]| {
            let mut v: Vec<_> = glides(geo, old, new).into_iter().collect();
            v.sort_unstable();
            v
        };
        assert_eq!(on(&[0, 1, 2, 3], &[0, 1, 2, 3]), [0, 1, 2, 3]);
        // One leaves: the rest closes up side by side, the one that wraps does not fly across.
        let row: Vec<_> = (0..12).collect();
        let left: Vec<_> = (1..12).collect();
        assert_eq!(on(&row, &left), [1, 2, 3, 4, 5, 7, 8, 9, 10, 11]);
        // Two that change places would meet.
        assert!(on(&[0, 1], &[1, 0]).len() <= 1);
        // Over one that stands still, or one that arrives there: no.
        assert_eq!(on(&[0, 1, 2], &[2, 1]), [1]);
        assert_eq!(on(&[0, 1, 2], &[2, 9]), [] as [usize; 0]);
        assert_eq!(on(&[0, 1, 2], &[2]), [2]);

        let ui = Ui::new_proof()?;
        let mut g = fixture(0)?;
        let was = g.tree(&ui, false)?;
        let old = g.page_at(0).to_vec();
        for c in "studio".encode_utf16() {
            assert!(g.edit(c));
        }
        g.part_ways();
        let new = g.page_at(0).to_vec();
        let glide = glides(g.geo, &old, &new);
        let tree = g.tree(&ui, false)?;
        assert!(new.iter().any(|i| !old.contains(i)));
        for &i in &new {
            assert!(tree.rect_of(g.on(TILE + i)).is_some());
            assert_eq!(
                was.rect_of(g.on(TILE + i)).is_some(),
                glide.contains(&i),
                "kept in the window: {i}"
            );
        }
        // Its events still name the app.
        let i = *new.iter().find(|i| !glide.contains(i)).ok_or("one")?;
        assert_ne!(g.on(TILE + i), TILE + i);
        assert_eq!(plain(Event::Press(g.on(TILE + i))), Event::Press(TILE + i));
        assert_eq!(plain(Event::Hover(Some(BACK))), Event::Hover(Some(BACK)));
        Ok(())
    }
    #[test]
    fn precision_wheel_respects_threshold_and_reversal() {
        let mut wheel = Wheel::default();
        let now = Instant::now();
        assert_eq!(wheel.page(90, now), None);
        assert_eq!(wheel.page(-90, now), None);
        assert_eq!(wheel.page(-110, now), None);
        assert_eq!(wheel.page(-15, now), Some(1));
        assert_eq!(wheel.remainder, -5);
        assert_eq!(wheel.page(125, now), Some(-1));
        assert_eq!(wheel.page(90, now), None);
        assert_eq!(wheel.page(30, now + Duration::from_millis(401)), None);
    }
    #[test]
    fn interrupted_swipe_and_edges() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut s = Swipe::default();
        // Rubber band at the first page: half a width in moves ~172 px, never past d.
        let edge = s.drag(400., 0, 5, 800., t);
        assert!((170. ..175.).contains(&edge) && s.drag(5000., 0, 5, 800., t) < 800. * 0.36);
        assert_eq!(s.finish(800., t), 0);
        s.drag(-660., 2, 5, 800., t);
        s.drag(300., 2, 5, 800., ms(200));
        assert_eq!(s.finish(800., ms(400)), -1);
        assert_eq!(s.finish(800., t), 0);
        // A short quick flick pages; the same distance slowly, or after a pause, does not.
        s.drag(0., 2, 5, 800., t);
        s.drag(-60., 2, 5, 800., ms(40));
        assert_eq!(s.finish(800., ms(50)), 1);
        s.drag(0., 2, 5, 800., t);
        s.drag(-60., 2, 5, 800., ms(40));
        assert_eq!(s.finish(800., ms(300)), 0);
        s.drag(0., 2, 5, 800., t);
        s.drag(-60., 2, 5, 800., ms(600));
        assert_eq!(s.finish(800., ms(610)), 0)
    }
    #[test]
    fn sparse_icon_slots_keep_absolute_indices() -> Result<()> {
        let icons: Vec<Slice> = vec![(22, 2, vec![255; 16].into())];
        let mut g = fixture(0)?;
        g.apply(Delivery::Icons(icons), &Options::new());
        assert!(g.icons.contains_key(&22));
        Ok(())
    }
}

#[test]
#[ignore = "hidden renders: GLASS_LENS_PICTURES=<folder>"]
fn lens_pictures() -> Result<()> {
    use glass_sys::tint;
    let ui = Ui::new_proof()?;
    let saved = glass_ui::diagnostics::lens_pictures(&ui, "apps", |bright| {
        tint::draw_as(Some(tint::Surface::Apps));
        let mut g = fixture(if bright { 0xd6e5fd } else { 0x142034 })?;
        populate_sample(&mut g, 2., 1)?;
        g.tree(&ui, true)
    })?;
    tint::draw_as(None);
    saved.iter().for_each(|name| println!("{name}"));
    Ok(())
}

#[test]
fn a_kept_apps_grid_follows_the_screen_and_the_glass_colour() -> Result<()> {
    let theme = |wash| Theme::new(0x182233, wash, false);
    let geo = Geometry::fit(1280, 720)?;
    let mut grid = Grid::new(geo, true, theme(0));
    let cached = Node::leaf(1, 1, Paint::Empty)?;
    grid.tiles.insert(0, cached.clone());
    assert!(!grid.fit(geo) && !grid.retheme(theme(0)));
    assert_eq!(grid.tiles.len(), 1, "nothing changed, nothing dropped");
    assert!(grid.retheme(theme(0xdc1e3c)));
    assert!(grid.tiles.is_empty() && grid.theme.wash == 0xdc1e3c);
    grid.tiles.insert(0, cached);
    let small = Geometry::fit(800, 600)?;
    assert!(grid.fit(small));
    assert!(grid.tiles.is_empty() && grid.geo.width() == small.width());
    Ok(())
}

/// "Colour and symbol" on a folder: its menu's last row, the picker, a pick, and what stays.
/// Most of the coloured members agree, and they are two at least or most of the folder.
fn shared_look(all: &[Look]) -> Look {
    let coloured = all.iter().filter(|l| **l != Look::default()).count();
    (all.iter().copied())
        .find(|l| {
            let same = all.iter().filter(|x| *x == l).count();
            *l != Look::default() && same * 2 > coloured && (same > 1 || same * 2 > all.len())
        })
        .unwrap_or_default()
}
#[test]
fn a_folder_that_grows_keeps_its_colour() {
    let none = Look::default();
    let ruby = Look { tint: 8, ..none };
    assert_eq!(shared_look(&[ruby, ruby, ruby, none, none, none]), ruby);
    assert_eq!(shared_look(&[ruby, ruby, none, none]), ruby);
    assert_eq!(shared_look(&[ruby, none, none]), none, "one stray app");
    let other = Look { tint: 2, ..none };
    assert_eq!(shared_look(&[ruby, ruby, other, other]), none);
}
/// The text of `run` in this file.
#[cfg(test)]
fn run_source() -> &'static str {
    let source = include_str!("apps.rs");
    let from = source.find("\npub fn run(").expect("run");
    let body = &source[from..];
    &body[..body.find("\n}\n").expect("its end")]
}
#[test]
fn a_click_in_a_menu_of_apps_stays_in_its_own_window() {
    let source = include_str!("apps.rs");
    let follow = source.find("    fn follow(").expect("follow");
    let front = source[follow..].find("host.keep_front();").expect("front");
    let show = source[follow..]
        .find("host.show_inactive()?")
        .expect("show");
    assert!(front < show, "it keeps the front before it can be clicked");
    let run = run_source();
    assert!(run.contains(" c.host.press(k, true, 0.85, page)?"));
    assert!(!run.contains(" host.press(k, true, 0.85, page)?"));
}
#[test]
fn a_cell_of_the_picker_gives_in_on_its_window_only() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let mut g = fixture(0)?;
    g.context(TILE + FOLDER, [90., 90.]);
    g.offer(TILE + FOLDER, [90., 90.]);
    g.dressing(Some(Event::Activate(MENU_ROW + 3)), motion);
    let tree = g.tree(&ui, true)?;
    let grid = ui.host(Kind::Popup, &tree, 100, false)?;
    let mut picker = Cards::window(&ui, &g.sheet(&ui)?.ok_or("picker")?, [0; 2], 100)?;
    assert!(picker.press(PICK, true, 0.85, motion).is_ok());
    assert!(grid.layer(PICK).is_err(), "a press there ended Apps");
    Ok(())
}
#[test]
fn the_arrows_walk_a_menu_in_apps() -> Result<()> {
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let mut g = fixture(0)?;
    assert_eq!(g.menu_key(40, false), None, "no menu");
    let hover = |n| Some(Event::Hover(Some(n)));
    // A folder's own menu.
    g.context(TILE + FOLDER, [90., 90.]);
    g.offer(TILE + FOLDER, [90., 90.]);
    assert_eq!(g.menu_key(13, false), None, "no row is lit");
    assert_eq!(g.menu_key(9, true), hover(MENU_ROW + 3), "the last row");
    let step = |g: &mut Grid, key, shift, to| {
        let e = g.menu_key(key, shift);
        assert_eq!(e, hover(to));
        assert_eq!(g.dressing(e, motion), Some(false));
        assert!(g.lib.menu.is_some(), "the menu stays");
    };
    step(&mut g, 40, false, MENU_ROW);
    assert_eq!(g.dress.and_then(|d| d.hot), Some(0));
    step(&mut g, 39, false, MENU_ROW + 1);
    step(&mut g, 37, false, MENU_ROW);
    step(&mut g, 38, false, MENU_ROW + 3);
    assert_eq!(g.menu_key(34, false), None, "a page key does nothing");
    assert_eq!(g.menu_key(27, false), Some(Event::Close));
    // Enter on the last row opens the picker, which the keys walk too.
    let enter = g.menu_key(13, false);
    assert_eq!(enter, Some(Event::Activate(MENU_ROW + 3)));
    assert_eq!(g.dressing(enter, motion), Some(false));
    assert!(g.dress.is_some_and(|d| d.picking));
    step(&mut g, 38, false, PICK + looks::CELLS - 1);
    step(&mut g, 9, false, PICK);
    assert_eq!(g.menu_key(32, false), Some(Event::Activate(PICK)));
    // An ordinary app's menu.
    g.context(TILE, [90., 90.]);
    g.offer(TILE, [90., 90.]);
    let (first, count, lit) = g.lib.menu.as_ref().ok_or("menu")?.walk();
    assert_eq!(lit, None);
    for (key, row) in [(40, 0), (38, count - 1), (40, 0), (40, 1)] {
        assert_eq!(g.menu_key(key, false), hover(first + row));
        let menu = g.lib.menu.as_mut().ok_or("menu")?;
        assert!(menu.light(Some(first + row)));
    }
    assert_eq!(g.menu_key(13, false), Some(Event::Activate(first + 1)));
    // Before the grid's own keys.
    let run = run_source();
    let at = |s| run.find(s).expect("a branch");
    assert!(at("grid.menu_key(key, shift)") < at("else if key == 9 {"));
    Ok(())
}
#[test]
fn a_folder_takes_a_colour_and_a_symbol_and_keeps_them() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let mut g = fixture(0)?;
    let mut profile = Profile::default();
    let ruby = Look { tint: 8, symbol: 6 };
    assert_eq!(g.look(FOLDER), Look::default());
    // An app's menu is the old one; a folder's has the row more.
    g.context(TILE, [90., 90.]);
    g.offer(TILE, [90., 90.]);
    assert!(g.dress.is_none() && g.lib.menu.is_some());
    let open = |g: &mut Grid| {
        g.context(TILE + FOLDER, [90., 90.]);
        g.offer(TILE + FOLDER, [90., 90.]);
    };
    open(&mut g);
    let sheet = |g: &Grid| -> Result<Sheet> { Ok(g.sheet(&ui)?.ok_or("no menu")?) };
    assert_eq!(sheet(&g)?.areas.len(), FOLDER_MENU.len());
    // Its first rows are those of `folders.rs`, which runs them.
    let rename = Some(Event::Activate(MENU_ROW + 2));
    assert!(g.dressing(rename, motion).is_none());
    g.choose(MENU_ROW + 2, &mut profile)?;
    assert!(g.lib.rename.is_some() && g.lib.opened == Some(FOLDER));
    g.leave();
    open(&mut g);
    let last = Some(Event::Activate(MENU_ROW + 3));
    assert_eq!(g.dressing(last, motion), Some(false));
    let picker = sheet(&g)?;
    assert_eq!(picker.areas.len(), looks::CELLS);
    let targets: Vec<_> = picker.areas.iter().map(|a| a.0).collect();
    let gaps = glass_ui::diagnostics::press_gaps(&ui, &picker.node, &targets, &[])?;
    assert!(gaps.is_empty(), "every cell is there and presses");
    // Picks, one after the other, with the picker still up; the same one again melts nothing.
    let (colour, symbol) = (ruby.tint, 9 + ruby.symbol);
    assert_eq!(
        g.dressing(Some(Event::Activate(PICK + colour)), motion),
        Some(true)
    );
    assert_eq!(
        g.dressing(Some(Event::Activate(PICK + symbol)), motion),
        Some(true)
    );
    assert_eq!(
        g.dressing(Some(Event::Activate(PICK + symbol)), motion),
        Some(false)
    );
    assert_eq!(
        (g.look(FOLDER), g.look(FOLDER + 1)),
        (ruby, Look::default())
    );
    assert!(g.lib.menu.is_some(), "the picker stays");
    // A click beside it closes it.
    let aside = Some(Event::Activate(BACK));
    assert!(g.dressing(aside, motion).is_none());
    g.choose(BACK, &mut profile)?;
    assert!(g.lib.menu.is_none() && g.regions().iter().any(|a| a.0 == SEARCH));
    // Renamed (another number and a slot of its own), and with one app more: the same look.
    g.enter(FOLDER).ok_or("folder")?;
    g.lib.rename = Some("Work".encode_utf16().collect());
    g.finish_name(&mut profile)?;
    g.leave();
    let named = |g: &Grid| (FOLDER..FOLDER + 9).find(|&k| g.lib.name(k) == Some("Work"));
    let at = named(&g).ok_or("renamed")?;
    assert_eq!(g.look(at), ruby);
    assert!(g.join(2, at, &mut profile)?);
    let at = named(&g).ok_or("joined")?;
    assert!(g.lib.members(at).contains(&2));
    assert_eq!(g.looks.of(&g.token(2)), ruby, "the new app has it too");
    // An app that brings an old look into a plain folder takes that folder's.
    assert!(g.join(3, 0, &mut profile)?);
    let pair = g.lib.member[&3];
    assert_eq!(g.look(pair), Look::default());
    g.looks.set(&[g.token(5)], ruby);
    assert!(g.join(5, pair, &mut profile)?);
    assert_eq!(g.looks.of(&g.token(5)), Look::default());
    Ok(())
}
/// The tile and the picker, dark and light, at three glass levels (`FOLDER_SHOTS`: pictures).
#[test]
fn a_coloured_apps_folder_in_every_glass() -> Result<()> {
    fn find(n: &Node, key: usize) -> Option<&Node> {
        (n.key() == Some(key))
            .then_some(n)
            .or_else(|| n.children().iter().find_map(|c| find(c, key)))
    }
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    for tone in [glass_ui::Tone::Dark, glass_ui::Tone::Light] {
        for level in [0, 50, 100] {
            glass_sys::tint::force_liquid(Some(level));
            let mut g = fixture(tone.ground())?;
            let plain = g.tile(&ui, FOLDER)?;
            g.paint(FOLDER, Look { tint: 8, symbol: 0 });
            let tinted = g.tile(&ui, FOLDER)?;
            g.paint(FOLDER, Look { tint: 8, symbol: 2 });
            let signed = g.tile(&ui, FOLDER)?;
            g.context(TILE + FOLDER, [90., 90.]);
            g.offer(TILE + FOLDER, [90., 90.]);
            g.dressing(Some(Event::Activate(MENU_ROW + 3)), motion);
            let page = g.tree(&ui, true)?;
            // The plate's own colour, between the small icons and beside the symbol.
            let red = |n: &Node| -> Result<i32> {
                let [x, y, d, _] = n.rect_of(4 * TILE + FOLDER).ok_or("plate")?;
                let px = ui.offscreen(n, 200)?;
                let at = ((y + d / 2) * 2 * n.size().0 * 2 + (x + 4) * 2) as usize * 4;
                Ok(i32::from(px[at + 2]) - i32::from(px[at]))
            };
            let shown = [red(&plain)?, red(&tinted)?, red(&signed)?];
            if let Some(dir) = std::env::var_os("FOLDER_SHOTS") {
                let (w, h) = page.size();
                let path = std::path::Path::new(&dir).join(format!("apps-{tone:?}-{level}.png"));
                glass_ui::diagnostics::png(&path, w * 2, h * 2, ui.offscreen(&page, 200)?)?;
            }
            glass_sys::tint::force_liquid(None);
            assert!(shown[0] < 40, "{shown:?}");
            assert!(
                shown[1] > 70 && shown[2] > 70,
                "{tone:?} {level}: {shown:?}"
            );
            let small = |n: &Node| find(n, 4 * TILE + FOLDER).map(|n| n.children().len());
            // Four small icons; with a colour its light; then the light and the symbol alone.
            let four = g.lib.members(FOLDER).len().min(4);
            assert_eq!(small(&plain), Some(four));
            assert_eq!(small(&tinted), Some(four + 1));
            assert_eq!(small(&signed), Some(2));
        }
    }
    Ok(())
}
/// Names and icons behind the folder menu and the picker are blurred: of black and white bars
/// where they stand, no edge is left (`FOLDER_SHOTS`: both over the real grid, as pictures).
#[test]
fn what_lies_behind_a_folder_menu_is_blurred() -> Result<()> {
    use glass_sys::tint;
    use glass_ui::diagnostics::Observer;
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    tint::force_liquid(Some(75));
    tint::force_lens(Some((75, true)));
    for tone in [glass_ui::Tone::Dark, glass_ui::Tone::Light] {
        let mut g = fixture(tone.ground())?;
        populate_sample(&mut g, 2., 1)?;
        let page = ui.offscreen(&g.tree(&ui, true)?, 200)?;
        g.context(TILE + FOLDER, [90., 190.]);
        g.offer(TILE + FOLDER, [90., 190.]);
        // Glass with nothing drawn on it (DIP): right of the rows, right of the heading.
        for (name, [from, to, y]) in [("menu", [164, 196, 90]), ("picker", [90, 290, 30])] {
            if name == "picker" {
                g.dressing(Some(Event::Activate(MENU_ROW + 3)), motion);
            }
            let sheet = g.sheet(&ui)?.ok_or("no menu")?;
            let (w, h) = sheet.node.size();
            let (w, h) = (w as usize * 2, h as usize * 2);
            let ground = tone.ground().to_le_bytes();
            let grid: Vec<u8> = (0..w * h)
                .flat_map(|i| {
                    let [x, y] = sheet.at.map(|v| v as usize * 2);
                    let at = ((y + i / w) * g.geo.width() as usize * 2 + x + i % w) * 4;
                    let clear = 255 - u32::from(page[at + 3]);
                    [0, 1, 2, 3].map(|c| {
                        let under = if c == 3 { 255 } else { u32::from(ground[c]) };
                        (u32::from(page[at + c]) + under * clear / 255).min(255) as u8
                    })
                })
                .collect();
            let bars: Vec<u8> = (0..w * h)
                .flat_map(|i| {
                    let v = if i % w % 16 < 8 { 0 } else { 255 };
                    [v, v, v, 255]
                })
                .collect();
            let shot = |wall: &[u8]| -> Result<Vec<u8>> {
                let host = Cards::window(&ui, &sheet, [0, 0], 200)?;
                host.proof_lens(wall, [w as u32, h as u32])?;
                let (mut seen, mut last) = (Observer::proof(&host)?, vec![]);
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(400) {
                    Input::pump(&mut [])?;
                    glass_ui::flush_frame()?;
                    seen.inspect_fixture(None, |_, _, px| last = px.to_vec())?;
                }
                Ok(last)
            };
            if let Some(dir) = std::env::var_os("FOLDER_SHOTS") {
                let path = std::path::Path::new(&dir).join(format!("apps-{name}-{tone:?}.png"));
                glass_ui::diagnostics::png(&path, w as u32, h as u32, shot(&grid)?)?;
            }
            let px = shot(&bars)?;
            let line = (from * 2..to * 2).map(|x| px[(y * 2 * w + x) * 4 + 1]);
            let (low, high) = (line.clone().min(), line.max());
            let left = high.zip(low).map(|(a, b)| a - b).ok_or("a frame")?;
            assert!(left < 8, "{name} {tone:?}: {left}");
        }
    }
    tint::force_lens(None);
    tint::force_liquid(None);
    Ok(())
}
/// The folder in the grid melts frame by frame and rests; its light is gone from the next tree.
#[test]
fn an_apps_folder_melts_and_rests() -> Result<()> {
    // (a busy PC shows this hidden window too few frames: it may try again)
    for _ in 0..5 {
        if melt_once()? >= 3 {
            return Ok(());
        }
    }
    Err("no steps between the colours".into())
}
/// The frames seen between the two colours.
#[cfg(test)]
fn melt_once() -> Result<usize> {
    use glass_ui::diagnostics::Observer;
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let mut g = fixture(0)?;
    let first = g.tile(&ui, FOLDER)?;
    let mut host = ui.host(Kind::Bar, &first, 100, false)?;
    let [x, y, d, _] = first.rect_of(4 * TILE + FOLDER).ok_or("plate")?;
    let mut shot = Observer::proof(&host)?;
    let mut watch = |host: &Host, ms: u64| -> Result<Vec<i32>> {
        let (start, mut out) = (Instant::now(), vec![]);
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(4))?;
            shot.inspect_fixture(None, |w, _, px| {
                let at = (((y + d / 2) * w + x + 4) * 4) as usize;
                out.push(i32::from(px[at + 2]) - i32::from(px[at]));
            })?;
        }
        Ok(out)
    };
    let before = *watch(&host, 400)?.last().ok_or("a frame")?;
    g.context(TILE + FOLDER, [90., 90.]);
    g.offer(TILE + FOLDER, [90., 90.]);
    g.dressing(Some(Event::Activate(MENU_ROW + 3)), motion);
    assert_eq!(
        g.dressing(Some(Event::Activate(PICK + 8)), motion),
        Some(true)
    );
    let m = g.melt.ok_or("melt")?;
    let next = g.tile(&ui, FOLDER)?;
    host.animate_tree(next, motion)?;
    looks::sweep(&host, d, m.turn, g.worn(FOLDER), motion)?;
    let seen = watch(&host, 1000)?;
    let after = *seen.last().ok_or("a frame")?;
    assert!(after > before + 80, "{before} {after}");
    let between = |v: &&i32| **v > before + 10 && **v < after - 10;
    let steps = seen.iter().filter(between).count();
    assert!(watch(&host, 200)?.iter().all(|v| *v == after), "still");
    g.melt = Some(Melt {
        until: Instant::now(),
        ..m
    });
    g.tree(&ui, true)?;
    assert!(g.melt.is_none());
    Ok(steps)
}
