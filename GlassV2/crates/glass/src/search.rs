//! Spotlight. Only synthetic rows enter the capture path.
use crate::Result;
use games_window::ui::Theme;
use glass_sys::{
    catalog::{Index, Launch},
    preview, search as shell,
};
use glass_ui::{
    Appear, Curve, Event, Input, Kind, Material, Motion, Node, Paint, Preset, Ui,
    diagnostics::Observer,
};
use std::{
    sync::{Arc, mpsc},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
const W: u32 = 824;
const H: u32 = 532;
const CHIPS: [&str; 6] = ["All", "Apps", "Files", "Folders", "Settings", "Web"];
const HEAD: usize = 1;
const ESC: usize = 9;
const TOP: usize = 100;
// Keys for parts that appear with the grown glass, so the engine fades them in and out.
const LINE: usize = 2;
const SPLIT: usize = 5;
const EMPTY: usize = 7;
const HOVER: usize = 8;
const TITLE: usize = 600;
const NOTE: usize = 700;
const GROUP: usize = 800;
const FACE: usize = 900;
const ICON: usize = 1 << 40;
const PANE: usize = 1 << 41;
const PICTURE: usize = 1 << 42;
const CARET: usize = 1 << 43;
/// The favourite action's key hint (V1 Ctrl+Shift+P).
const PIN: &str = "Ctrl + Shift + P";
const AT_FOLDER: &str = "Ctrl + Enter";
const AS_ADMIN: &str = "Ctrl + Shift + Enter";
const REVEAL_FILE: &str = "Show in folder";
const REVEAL_APP: &str = "Open file location";
const NO_ADMIN: &str = "Admin unavailable";
const ADMIN: &str = "Run as administrator";
const COPY: &str = "Copy path";
const LOOK: &str = "Quick Look";
/// The right-click menu's rows (keys MENU + row; its sheet MENU - 1, hover fill MENU - 2).
const MENU: usize = 50;
/// What the right-click menu offers, in this order, where the row has it (V1 right-click).
const MENU_ROWS: [&str; 6] = ["Open", ADMIN, NO_ADMIN, REVEAL_APP, REVEAL_FILE, COPY];
/// A result's right-click menu: the row it was opened on, where, and its actions' names.
struct Menu {
    target: Target,
    xy: [u32; 2],
    names: Vec<&'static str>,
    hover: Option<usize>,
}
/// A key that changes with `what`, so new content crossfades over the old.
/// `slot` (< 1024) keeps two equal contents in one frame apart.
fn content_key(base: usize, slot: usize, what: &str) -> usize {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    let h = BuildHasherDefault::<DefaultHasher>::default().hash_one(what) as usize;
    base | (h & 0x3f_ffff) << 10 | slot.min(1023)
}
/// The context menu's look (Apps, Spotlight): 36-DIP rows keyed `key + row` on a sheet keyed
/// `key - 1`; `hover` lights one row with a fill keyed `key - 2`.
pub(crate) fn sheet(
    ui: &Ui,
    t: Theme,
    labels: &[&str],
    key: usize,
    hover: Option<usize>,
) -> Result<Node> {
    let mut parts = vec![];
    if let Some(i) = hover.filter(|i| *i < labels.len()) {
        let fill = rect(194, 36, 10., t.control)?.keyed(key - 2);
        parts.push((4, 4 + i as u32 * 36, hover_fill(fill)))
    }
    for (i, text) in labels.iter().enumerate() {
        let label = ui.label(text, 14., 500, 171, false, t.ink)?;
        let row = Node::leaf(194, 36, Paint::Empty)?
            .keyed(key + i)
            .accessible(text, glass_ui::Role::Button)
            .with_children(vec![(12, (36 - label.size().1) / 2, label)])?;
        parts.push((4, 4 + i as u32 * 36, row))
    }
    // Menu: in from 0.92 with a 150 ms fade, out 120 ms to 0.96 (spec).
    Ok(rect(202, labels.len() as u32 * 36 + 8, 16., t.sheet)?
        .keyed(key - 1)
        .entering(Appear {
            scale: 0.92,
            ..Appear::ENTER
        })
        .leaving(Appear {
            scale: 0.96,
            ..Appear::EXIT
        })
        .with_children(parts)?)
}
/// Hover fill: in 100 ms, out 200 ms (spec "Hover highlight").
fn hover_fill(n: Node) -> Node {
    n.entering(Appear {
        ms: 100.,
        scale: 1.,
        ..Appear::ENTER
    })
    .leaving(Appear {
        ms: 200.,
        curve: Curve::Out,
        ..Appear::EXIT
    })
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
#[derive(Clone, PartialEq, Eq)]
enum Target {
    Local(shell::Hit),
    App(usize),
    Answer,
    /// A dictionary meaning of this word.
    Define(String),
    /// Open this web address.
    Url(String),
    Web,
    /// Hand the query to FRIDAY.
    Friday,
    /// Start a countdown of this many seconds in the menu bar (V1 Actions).
    Timer(u32),
    /// Start a stopwatch in the menu bar.
    Stopwatch,
}
impl Target {
    /// Rows kept at the end of the list, below late file hits.
    fn tail(&self) -> bool {
        matches!(self, Target::Web | Target::Friday)
    }
}
struct Row {
    target: Target,
    title: String,
    note: String,
    stale: bool,
}
impl Row {
    fn group(&self) -> &'static str {
        match self.target {
            Target::Local(shell::Hit::Page(..)) => "Settings",
            Target::Local(_) => "Files",
            Target::App(_) => "Apps",
            Target::Answer | Target::Define(_) | Target::Timer(_) | Target::Stopwatch => "Answer",
            Target::Url(_) | Target::Web | Target::Friday => "More",
        }
    }
    fn icon(&self) -> char {
        match self.target {
            Target::Local(shell::Hit::Page(_, "devmgmt.msc")) => '\u{e772}',
            Target::Local(shell::Hit::Page(_, "diskmgmt.msc")) => '\u{eda2}',
            Target::Local(shell::Hit::Page(..)) => '\u{e713}',
            Target::Local(shell::Hit::Item { folder: true, .. }) => '\u{e8b7}',
            Target::Local(_) => '\u{e8a5}',
            Target::App(_) => '\u{e71d}',
            Target::Answer => '\u{e8ef}',
            Target::Define(_) => '\u{e82d}',
            Target::Url(_) => '\u{e71b}',
            Target::Web => '\u{e774}',
            Target::Friday => '\u{e99a}',
            Target::Timer(_) => '\u{e823}',
            Target::Stopwatch => '\u{e916}',
        }
    }
}
/// Text, size bits, weight, max width, colour.
type LabelKey = (String, u32, i32, u32, u32);
#[derive(Default)]
struct State {
    index: Arc<Index>,
    rates: spotlight::Rates,
    usage: Vec<u32>,
    query: String,
    caret: usize,
    marked: String,
    selected: bool,
    chip: usize,
    pick: usize,
    /// Chip under the pointer (hover fill).
    hover: Option<usize>,
    rows: Vec<Row>,
    web: bool,
    /// The "Ask FRIDAY" row (setting `spotlight_friday`, FRIDAY installed).
    friday: bool,
    /// Pinned apps by `token`, newest first, at most 3 (V1 `spotlight_favorites`).
    favorites: Vec<u64>,
    /// Looked-up meanings by word; None: the dictionary had none (or was offline).
    defined: std::collections::HashMap<String, Option<(String, String)>>,
    look: bool,
    picture: Option<glass_sys::pilot_data::Image>,
    navigated: bool,
    bytes: Option<u64>,
    indexing: bool,
    paused: bool,
    currency: String,
    hour24: bool,
    revision: u64,
    /// The revision whose file search came back; Enter on the web row waits for it (V1 L122).
    settled: u64,
    /// App logos by `token`, kept across openings; None = asked for, or the app has none.
    icons: std::collections::HashMap<u64, Option<glass_sys::pilot_data::Image>>,
    /// Row texts already laid out: a keystroke re-lays out only the field and new rows,
    /// even after the Ui's shared label cache was cleared.
    labels: std::cell::RefCell<std::collections::HashMap<LabelKey, Node>>,
    menu: Option<Menu>,
}
impl State {
    fn label(
        &self,
        ui: &Ui,
        text: &str,
        size: f32,
        weight: i32,
        max: u32,
        argb: u32,
    ) -> Result<Node> {
        let key = (text.to_owned(), size.to_bits(), weight, max, argb);
        if let Some(node) = self.labels.borrow().get(&key) {
            return Ok(node.clone());
        }
        let node = ui.label(text, size, weight, max, false, argb)?;
        let mut labels = self.labels.borrow_mut();
        if labels.len() >= 512 {
            labels.clear()
        }
        labels.insert(key, node.clone());
        Ok(node)
    }
    fn app_icon(&self, row: &Row) -> Option<&glass_sys::pilot_data::Image> {
        let Target::App(i) = row.target else {
            return None;
        };
        self.icons.get(&token(self.index.apps().get(i)?))?.as_ref()
    }
    /// The visible app rows whose logo was never asked for; marks them asked.
    fn wanted_icons(&mut self) -> Vec<(u64, Launch)> {
        if self.icons.len() > 256 {
            self.icons.clear()
        }
        let mut wanted = vec![];
        for row in &self.rows {
            if let Target::App(i) = row.target
                && let Some(app) = self.index.apps().get(i)
                && let std::collections::hash_map::Entry::Vacant(slot) =
                    self.icons.entry(token(app))
            {
                slot.insert(None);
                wanted.push((token(app), app.launch.clone()))
            }
        }
        wanted
    }
    fn answer_row(&self) -> Option<Row> {
        if self.chip != 0 || self.query.trim().is_empty() {
            return None;
        }
        let a = spotlight::regional_answer(
            self.query.trim(),
            now(),
            &self.rates,
            glass_sys::agenda::city_offset,
            self.hour24,
            &self.currency,
        )?;
        Some(Row {
            target: Target::Answer,
            title: a.value,
            note: a.note,
            stale: a.stale,
        })
    }
    fn refresh_rates(&mut self, rates: spotlight::Rates) -> bool {
        self.rates = rates;
        let Some(answer) = self.answer_row() else {
            return false;
        };
        if let Some(old) = self.rows.iter_mut().find(|r| r.target == Target::Answer) {
            if old.title == answer.title && old.note == answer.note && old.stale == answer.stale {
                return false;
            }
            *old = answer;
        } else if !self.look && !self.navigated && self.menu.is_none() {
            // A newly supported currency, before any user navigation.
            self.update();
        } else {
            return false;
        }
        true
    }
    // A warm Spotlight can outlive both a preference change and an
    // installation. Recheck before any new query, including after prewarm.
    fn refresh_providers(&mut self, prefs: &str, installed: bool) {
        let enabled = |name| !matches!(get(prefs, name), Some("0" | "false" | "off"));
        self.web = enabled("spotlight_web");
        self.friday = installed && enabled("spotlight_friday");
        // Do not cache a failed dictionary connection for the shell lifetime.
        self.defined.retain(|_, meaning| meaning.is_some());
    }
    fn reset_query(&mut self) {
        self.chip = 0;
        self.selected = true;
        self.edit("");
    }
    fn update(&mut self) {
        self.navigated = false;
        self.look = false;
        self.picture = None;
        self.revision = self.revision.wrapping_add(1);
        self.pick = 0;
        let old = std::mem::take(&mut self.rows);
        let q = self.query.trim();
        if q.is_empty() {
            // An empty field lists the favourites (V1).
            for (i, app) in self.index.apps().iter().enumerate() {
                if self.chip == 0 && self.favorites.contains(&token(app)) {
                    self.rows.push(Row {
                        target: Target::App(i),
                        title: app.name.clone(),
                        note: "Application".into(),
                        stale: false,
                    })
                }
            }
            let rank = |r: &Row| match r.target {
                Target::App(i) => {
                    let t = token(&self.index.apps()[i]);
                    self.favorites.iter().position(|f| *f == t)
                }
                _ => None,
            };
            self.rows.sort_by_key(rank);
            return;
        }
        if let Some(answer) = self.answer_row() {
            self.rows.push(answer);
        }
        if self.chip == 0 && self.rows.is_empty() {
            let lower = q.trim().to_lowercase();
            if let Some(secs) = glass_sys::live::parse_timer(q) {
                self.rows.push(Row {
                    target: Target::Timer(secs),
                    title: format!("Start a {}:{:02} timer", secs / 60, secs % 60),
                    note: "Counts down in the menu bar".into(),
                    stale: false,
                })
            } else if lower == "stopwatch" || lower == "sw" {
                self.rows.push(Row {
                    target: Target::Stopwatch,
                    title: "Start a stopwatch".into(),
                    note: "Counts up in the menu bar".into(),
                    stale: false,
                })
            }
        }
        if self.chip == 0
            && self.rows.is_empty()
            && let Some(word) = self.define_word()
            && let Some(Some((meaning, kind))) = self.defined.get(&word)
        {
            self.rows.push(Row {
                title: meaning.clone(),
                note: kind.clone(),
                target: Target::Define(word),
                stale: false,
            })
        }
        if matches!(self.chip, 0 | 5)
            && self.rows.is_empty()
            && let Some(url) = spotlight::as_url(q)
        {
            self.rows.push(Row {
                target: Target::Url(url),
                title: format!("Open {q}"),
                note: "Website".into(),
                stale: false,
            })
        }
        if self.chip <= 1 {
            let room = 5 - usize::from(self.friday && self.chip == 0);
            let mut matches = self.index.ranked(q, &self.usage);
            // Profiles and launch arguments remain distinct. Group only matches
            // for the exact same executable, preserving rank inside each group.
            if let Some(&lead) = matches.first() {
                let apps = self.index.apps();
                let exe = apps[lead].identity().0;
                if !exe.is_empty() {
                    matches[1..].sort_by_key(|&id| apps[id].identity().0 != exe);
                }
            }
            for i in matches.into_iter().take(room) {
                self.rows.push(Row {
                    target: Target::App(i),
                    title: self.index.apps()[i].name.clone(),
                    note: "Application".into(),
                    stale: false,
                });
            }
        }
        if self.web && matches!(self.chip, 0 | 5) {
            self.rows.push(Row {
                target: Target::Web,
                title: format!("Search the web for “{q}”"),
                note: "Google".into(),
                stale: false,
            })
        }
        if self.friday && matches!(self.chip, 0 | 5) {
            let short: String = q.chars().take(40).collect();
            let more = if short.len() < q.len() { "…" } else { "" };
            self.rows.push(Row {
                target: Target::Friday,
                title: format!("Ask FRIDAY about “{short}{more}”"),
                note: "Ask her instead of searching".into(),
                stale: false,
            })
        }
        let mut local = shell::find(q, 4, true);
        if self.chip != 0 && self.chip != 4 {
            local.clear()
        }
        let term = q.to_lowercase();
        for row in old {
            if let Target::Local(hit @ shell::Hit::Item { folder, .. }) = row.target
                && (self.chip == 0 || self.chip == if folder { 3 } else { 2 })
                && row.title.to_lowercase().contains(&term)
            {
                local.push(hit)
            }
        }
        if !local.is_empty() {
            self.accept(Found::Hits(self.revision, local));
        }
    }
    /// The word to look up, when the query asks for a meaning and web results are on.
    fn define_word(&self) -> Option<String> {
        spotlight::define_word(&self.query).filter(|_| self.web && self.chip == 0)
    }
    /// The word still to look up for this query (not asked before).
    fn wanted_define(&self) -> Option<String> {
        self.define_word().filter(|w| !self.defined.contains_key(w))
    }
    /// Pins or unpins the selected app (Ctrl+Shift+P, V1); returns the setting to save.
    fn toggle_favorite(&mut self) -> Option<String> {
        let Target::App(i) = self.rows.get(self.pick)?.target else {
            return None;
        };
        let t = token(self.index.apps().get(i)?);
        if let Some(at) = self.favorites.iter().position(|f| *f == t) {
            self.favorites.remove(at);
        } else {
            self.favorites.insert(0, t);
            self.favorites.truncate(3);
        }
        if self.query.trim().is_empty() {
            self.update()
        }
        Some(
            self.favorites
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(";"),
        )
    }
    /// The glass is grown: something typed, or favourites to list.
    fn tall(&self) -> bool {
        !self.query.is_empty() || !self.rows.is_empty()
    }
    fn favorite(&self) -> bool {
        matches!(self.rows.get(self.pick).map(|r| &r.target), Some(Target::App(i))
            if self.index.apps().get(*i).is_some_and(|a| self.favorites.contains(&token(a))))
    }
    // Suggest only an actual adjacent transposition in the leading app.
    // Completing a partial query or a different shortcut should never rewrite it.
    fn correction(&self) -> Option<&str> {
        let first = self.rows.first()?;
        if !matches!(first.target, Target::App(_)) {
            return None;
        }
        let q = self.query.trim();
        if q.len() < 3 || !q.is_ascii() {
            return None;
        }
        first.title.split_whitespace().find(|word| {
            let a = q.as_bytes();
            let b = word.as_bytes();
            if a.len() != b.len() || !word.is_ascii() {
                return false;
            }
            let Some(i) = a
                .iter()
                .zip(b)
                .position(|(x, y)| !x.eq_ignore_ascii_case(y))
            else {
                return false;
            };
            i + 1 < a.len()
                && a[i].eq_ignore_ascii_case(&b[i + 1])
                && a[i + 1].eq_ignore_ascii_case(&b[i])
                && a[i + 2..].eq_ignore_ascii_case(&b[i + 2..])
        })
    }
    fn paste(&mut self, text: &str) {
        let mut remaining = 1024 - if self.selected { 0 } else { self.query.len() };
        let clean: String = text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take_while(|c| {
                if remaining < c.len_utf8() {
                    return false;
                }
                remaining -= c.len_utf8();
                true
            })
            .collect();
        self.edit(&clean);
    }
    fn edit(&mut self, s: &str) {
        if self.selected {
            self.query.clear();
            self.caret = 0;
            self.selected = false
        }
        if self.query.len() + s.len() > 1024 {
            return;
        }
        self.query.insert_str(self.caret, s);
        self.caret += s.len();
        self.update()
    }
    fn navigate(&mut self, key: u16, ctrl: bool, shift: bool) {
        let prev = self.query[..self.caret]
            .char_indices()
            .next_back()
            .map_or(0, |p| p.0);
        let next = self.caret
            + self.query[self.caret..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        let count = self.rows.len().max(1);
        if matches!(key, 38 | 40) {
            self.navigated = true
        }
        match key {
            9 => {
                let n = if self.web { 6 } else { 5 };
                self.chip = (self.chip + if shift { n - 1 } else { 1 }) % n;
                self.update()
            }
            38 => self.pick = (self.pick + count - 1) % count,
            40 => self.pick = (self.pick + 1) % count,
            65 if ctrl => self.selected = true,
            8 | 46 if self.selected => self.edit(""),
            8 => {
                self.query.replace_range(prev..self.caret, "");
                self.caret = prev;
                self.update()
            }
            46 => {
                self.query.replace_range(self.caret..next, "");
                self.update()
            }
            35 | 36 | 37 | 39 => {
                self.selected = false;
                self.caret = match key {
                    35 => self.query.len(),
                    36 => 0,
                    37 => prev,
                    _ => next,
                }
            }
            32 => self.edit(" "),
            _ => (),
        }
    }
    fn actions(&self) -> Vec<(&'static str, &'static str)> {
        let Some(row) = self.rows.get(self.pick) else {
            return vec![];
        };
        match row.target {
            Target::Local(shell::Hit::Page(..)) => vec![("Open settings", "Enter")],
            Target::Local(shell::Hit::Item { folder, .. }) => {
                let mut a = vec![("Open", "Enter"), (REVEAL_FILE, AT_FOLDER)];
                if !folder {
                    a.push((LOOK, "Space"))
                }
                a.push((COPY, ""));
                a
            }
            Target::Answer if row.note.starts_with("ExchangeRate-API") => vec![
                ("Use result", "Enter"),
                ("Rates by ExchangeRate-API", "Source ↗"),
            ],
            Target::Answer => vec![("Use result", "Enter")],
            Target::Define(_) => vec![("Open dictionary", "Enter")],
            Target::Url(_) => vec![("Open website", "Enter")],
            Target::Web => vec![("Search Google", "Enter")],
            Target::Friday => vec![("Ask FRIDAY", "Enter")],
            Target::Timer(_) | Target::Stopwatch => vec![("Start", "Enter")],
            Target::App(i) => {
                let a = &self.index.apps()[i];
                let mut v = vec![("Open", "Enter")];
                // V1: an app with a program file can be shown, copied and run as admin.
                if matches!(a.launch, Launch::Fixture) || app_file(a).is_some() {
                    v.push((REVEAL_APP, AT_FOLDER));
                }
                if matches!(a.launch, Launch::Fixture | Launch::AppId(_))
                    || admin_target(a).is_some()
                {
                    v.push((ADMIN, AS_ADMIN));
                } else {
                    v.push((NO_ADMIN, "No program file"));
                }
                if matches!(a.launch, Launch::Fixture) || app_file(a).is_some() {
                    v.push((COPY, ""));
                }
                v.push((
                    if self.favorite() {
                        "Remove favorite"
                    } else {
                        "Pin to favorites"
                    },
                    PIN,
                ));
                v
            }
        }
    }
    /// Right-click on row `i` at `[x, y]`: picks it and opens its menu (apps and files only).
    fn context(&mut self, i: usize, [x, y]: [f32; 2]) {
        self.menu = None;
        if i >= self.rows.len() {
            return;
        }
        self.pick = i;
        let have: Vec<_> = self.actions().into_iter().map(|a| a.0).collect();
        let names: Vec<_> = MENU_ROWS.into_iter().filter(|n| have.contains(n)).collect();
        if names.is_empty() {
            return;
        }
        let tall = names.len() as u32 * 36 + 8;
        self.menu = Some(Menu {
            target: self.rows[i].target.clone(),
            xy: [
                (x as u32).clamp(10, W - 212),
                (y as u32).clamp(10, H.saturating_sub(tall + 10)),
            ],
            names,
            hover: None,
        });
    }
    /// The action index a menu row runs, with its result row picked; None if that row is gone.
    fn choose(&mut self, k: usize) -> Option<usize> {
        let menu = self.menu.take()?;
        let name = *menu.names.get(k.checked_sub(MENU)?)?;
        self.pick = self.rows.iter().position(|r| r.target == menu.target)?;
        self.actions().iter().position(|a| a.0 == name)
    }
    /// The action a key chord runs (Enter, Ctrl+Enter, Ctrl+Shift+Enter), if this row has it.
    fn chord(&self, ctrl: bool, shift: bool) -> Option<usize> {
        let hint = match (ctrl, shift) {
            (false, _) => return Some(0),
            (true, false) => AT_FOLDER,
            (true, true) => AS_ADMIN,
        };
        self.actions().iter().position(|a| a.1 == hint)
    }
    fn activate(&mut self, which: usize, fixture: bool) -> bool {
        let Some(&(name, hint)) = self.actions().get(which) else {
            return false;
        };
        if name == NO_ADMIN {
            return false;
        }
        if hint == PIN {
            if let Some(value) = self.toggle_favorite()
                && !fixture
                && let Ok(mut settings) = glass_core::shared()
            {
                let _ = settings.set("spotlight_favorites", &value);
            }
            return false;
        }
        let row = &self.rows[self.pick];
        match row.target {
            Target::Local(_) if name == LOOK => {
                self.look = !self.look;
                false
            }
            Target::Local(ref hit) if name == COPY => {
                let path = match hit {
                    shell::Hit::Item { path, .. } => path.to_string_lossy(),
                    shell::Hit::Page(..) => return false,
                };
                if !fixture {
                    glass_sys::app_actions::copy_text(&path);
                }
                false
            }
            Target::Local(ref hit) => !fixture && hit.open(name == REVEAL_FILE),
            Target::Answer if which == 1 => !fixture && shell::rates_source(),
            Target::Answer => {
                let s = row.title.clone();
                self.selected = true;
                self.edit(&s);
                false
            }
            // A quick Enter before file hits arrive must not send a file name to the web.
            Target::Web if self.chip == 0 && self.settled != self.revision => false,
            Target::Web => {
                !fixture && self.web && shell::open_url(&spotlight::google(self.query.trim()))
            }
            Target::Define(ref word) => !fixture && shell::dictionary(word),
            Target::Url(ref url) => !fixture && shell::open_url(url),
            Target::Friday => !fixture && shell::ask_friday(&self.query),
            Target::Timer(secs) => !fixture && glass_sys::live::start_timer(secs),
            Target::Stopwatch => !fixture && glass_sys::live::start_stopwatch(),
            Target::App(i) => {
                let app = &self.index.apps()[i];
                if name == COPY {
                    if !fixture && let Some(f) = app_file(app) {
                        glass_sys::app_actions::copy_text(&f.to_string_lossy());
                    }
                    return false;
                }
                let action = match name {
                    REVEAL_APP => 1,
                    ADMIN => 2,
                    _ => 0,
                };
                let opened = !fixture && app_action(app, action).is_ok();
                if opened && action == 0 {
                    record(app);
                    self.usage.resize(self.index.apps().len(), 0);
                    self.usage[i] = self.usage[i].saturating_add(1);
                }
                opened
            }
        }
    }
}
/// An app's own logo, scaled into a `size` square.
fn logo(img: &glass_sys::pilot_data::Image, size: u32) -> Result<Node> {
    Ok(Node::leaf(
        size,
        size,
        Paint::Image {
            width: img.width,
            height: img.height,
            bgra: img.pixels.clone(),
        },
    )?)
}
fn rect(w: u32, h: u32, r: f32, c: u32) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: c,
            radius: r,
            border: None,
        },
    )?)
}
struct View {
    tree: Node,
    targets: Vec<usize>,
    /// Click areas: each target's own rectangle, then the glass (`HEAD`) last. A region's
    /// id is the hit, so a region over the whole glass alone would swallow every row's click.
    areas: Vec<(usize, [u32; 4])>,
    caret: u32,
    /// The caret's layer, if one is drawn (it blinks on the compositor).
    caret_key: Option<usize>,
}
impl View {
    /// Restart the caret's blink visible (after every key, like a text caret).
    fn blink(&self, host: &glass_ui::Host) -> Result<()> {
        if let Some(key) = self.caret_key {
            host.cycle(key, glass_ui::Loop::Blink, 0., 1., 30, true)?;
        }
        Ok(())
    }
}
fn draw(ui: &Ui, s: &State, t: &Theme) -> Result<View> {
    let expanded = s.tall();
    let h = if expanded { H } else { 68 };
    let label = |v: &str, z: f32, b: i32, w, c| ui.label(v, z, b, w, false, c);
    let mut targets = vec![HEAD, ESC];
    let mut areas = vec![(ESC, [750, 16, 58, 36])];
    let mut p = vec![(21, 21, ui.symbol('\u{e721}', 23., t.muted)?)];
    let mut caret = 61;
    let mut field = s.query.clone();
    field.insert_str(s.caret, &s.marked);
    let mut x = 0;
    if field.is_empty() {
        p.push((60, 17, label("Search", 24., 400, 630, t.muted)?))
    } else {
        let before = &field[..s.caret + s.marked.len()];
        let text = label(
            &field,
            23.,
            400,
            662,
            if s.selected { 0xffffffff } else { t.ink },
        )?;
        // The caret usually sits at the end: measure with the field's own layout.
        x = if before.is_empty() {
            0
        } else if before.len() == field.len() {
            text.size().0
        } else {
            label(before, 23., 400, 662, t.ink)?.size().0
        };
        caret += x;
        if s.selected {
            p.push((56, 14, rect(x + 8, 39, 6., t.accent)?))
        }
        p.push((60, 17, text));
    }
    let caret_key = (!s.selected).then_some(CARET | x as usize);
    if let Some(key) = caret_key {
        // The caret jumps like a text caret (a key per place, no glide) and blinks.
        p.push((
            61 + x,
            19,
            rect(2, 29, 1., t.accent)?
                .keyed(key)
                .entering(Appear::NONE)
                .leaving(Appear::NONE),
        ))
    }
    p.push((
        756,
        22,
        rect(46, 24, 7., t.control)?
            .keyed(ESC)
            .accessible(
                if s.look {
                    "Close preview"
                } else {
                    "Close Spotlight"
                },
                glass_ui::Role::Button,
            )
            .with_children(vec![(10, 3, label("Esc", 12., 500, 30, t.muted)?)])?,
    ));
    if expanded {
        p.push((17, 66, rect(W - 34, 1, 0., t.faint)?.keyed(LINE)));
        let n = if s.web { 6 } else { 5 };
        p.push((
            16 + s.chip as u32 * 86,
            77,
            rect(82, 32, 16., t.selected)?.keyed(3),
        ));
        if let Some(i) = s.hover.filter(|i| *i != s.chip && *i < n) {
            p.push((
                16 + i as u32 * 86,
                77,
                hover_fill(rect(82, 32, 16., t.control)?.keyed(HOVER)),
            ));
        }
        for (i, text) in CHIPS.iter().take(n).enumerate() {
            let node = label(
                text,
                13.,
                600,
                78,
                if i == s.chip { t.ink } else { t.muted },
            )?;
            let x = 41 - node.size().0.min(82) / 2;
            targets.push(10 + i);
            areas.push((10 + i, [16 + i as u32 * 86, 77, 82, 32]));
            p.push((
                16 + i as u32 * 86,
                77,
                Node::leaf(82, 32, Paint::Empty)?
                    .keyed(10 + i)
                    .accessible(text, glass_ui::Role::Button)
                    .with_children(vec![(x, 6, node)])?,
            ))
        }
        p.push((436, 121, rect(1, 387, 0., t.faint)?.keyed(SPLIT)));
        let paused = s.paused && s.chip <= 1 && s.rows.iter().all(|r| r.target == Target::Web);
        if s.rows.is_empty() || paused {
            p.push((
                27,
                149,
                label(
                    if paused {
                        "Paused while a game is running"
                    } else if s.indexing && s.chip <= 1 {
                        "Loading apps…"
                    } else {
                        "No results"
                    },
                    17.,
                    600,
                    375,
                    t.muted,
                )?
                .keyed(EMPTY),
            ))
        }
        let mut y = if paused { 190 } else { 120 };
        let mut last = "";
        for (i, row) in s.rows.iter().enumerate() {
            let related = match (&s.rows[0].target, &row.target) {
                (Target::App(first), Target::App(next)) if i > 0 && !s.query.is_empty() => {
                    let apps = s.index.apps();
                    apps.get(*first).zip(apps.get(*next)).is_some_and(|(a, b)| {
                        !a.identity().0.is_empty() && a.identity().0 == b.identity().0
                    })
                }
                _ => false,
            };
            let group = if s.query.is_empty() {
                "Favorites"
            } else if i == 0 {
                "Top hit"
            } else if related {
                "Related shortcuts"
            } else {
                row.group()
            };
            if i == 0
                && let Some(word) = s.correction()
            {
                let hint = format!("Use {word}");
                let node = s.label(ui, &hint, 12., 600, 224, t.accent)?;
                let width = node.size().0 + 16;
                let x = 417 - width;
                targets.push(17);
                areas.push((17, [x, y, width, 24]));
                p.push((
                    x,
                    y,
                    Node::leaf(width, 24, Paint::Empty)?
                        .keyed(17)
                        .accessible(&hint, glass_ui::Role::Button)
                        .with_children(vec![(8, 3, node)])?,
                ));
            }
            if group != last {
                p.push((
                    28,
                    y + 3,
                    s.label(ui, group, 12., 600, 380, t.muted)?.keyed(GROUP + i),
                ));
                y += 25;
                last = group;
            }
            if i == s.pick {
                p.push((14, y, rect(408, 40, 11., t.accent)?.keyed(4)))
            }
            let fg = if i == s.pick { 0xffffffff } else { t.ink };
            // A late logo or a new row's icon crossfades over the old one.
            let icon = |what: &str| content_key(ICON, i, &format!("{what}{}", row.title));
            let face = match s.app_icon(row) {
                Some(img) => (11, 8, logo(img, 24)?.keyed(icon("logo"))),
                None => (
                    14,
                    10,
                    ui.symbol(row.icon(), 18., fg)?
                        .keyed(icon(&row.icon().to_string())),
                ),
            };
            let mut body = vec![
                (
                    0,
                    0,
                    Node::leaf(46, 40, Paint::Empty)?
                        .keyed(FACE + i)
                        .with_children(vec![face])?,
                ),
                (
                    48,
                    8,
                    s.label(ui, &row.title, 15., 500, 261, fg)?.keyed(TITLE + i),
                ),
            ];
            if matches!(row.target, Target::Local(shell::Hit::Item { .. })) {
                let age = s.label(ui, &row.note, 11., 400, 72, fg)?.keyed(NOTE + i);
                body.push((393 - age.size().0, 12, age));
            }
            targets.push(TOP + i);
            areas.push((TOP + i, [14, y, 408, 40]));
            p.push((
                14,
                y,
                Node::leaf(408, 40, Paint::Empty)?
                    .keyed(TOP + i)
                    .accessible(&row.title, glass_ui::Role::Button)
                    .with_children(vec![(
                        0,
                        0,
                        Node::leaf(408, 40, Paint::Empty)?
                            .keyed(500 + i)
                            .with_children(body)?,
                    )])?,
            ));
            y += 42;
        }
        // The preview is one group keyed by what it shows: a new selection slides in
        // 8 px and crossfades over the old one (the old group fades out).
        let mut q = vec![];
        let mut pane = PANE;
        if s.look
            && let Some(path) = s.file()
        {
            if let Some(img) = &s.picture {
                let scale = (346. / img.width as f32).min(248. / img.height as f32);
                let w = (img.width as f32 * scale).round().max(1.) as u32;
                let h = (img.height as f32 * scale).round().max(1.) as u32;
                q.push((
                    622 - w / 2,
                    250 - h / 2,
                    Node::leaf(
                        w,
                        h,
                        Paint::Image {
                            width: img.width,
                            height: img.height,
                            bgra: img.pixels.clone(),
                        },
                    )?
                    .keyed(PICTURE)
                    .preview_sheet(PICTURE + 2)?,
                ));
            } else {
                q.push((
                    607,
                    231,
                    ui.symbol('\u{e8a5}', 42., t.muted)?.keyed(PICTURE + 1),
                ));
            }
            pane = content_key(PANE, 1, &path.to_string_lossy());
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let size = match s.bytes {
                Some(n) if n >= 1048576 => format!("{:.1} MB", n as f64 / 1048576.),
                Some(n) => format!("{} KB", n.div_ceil(1024)),
                None => "File".into(),
            };
            for (y, v, z, b, c) in [
                (401, name.as_ref(), 17., 600, t.ink),
                (428, size.as_str(), 13., 400, t.muted),
            ] {
                let n = label(v, z, b, 342, c)?;
                q.push((628 - n.size().0 / 2, y, n));
            }
            q.push((
                486,
                478,
                label("Space to dismiss    ↑ ↓ to browse", 13., 500, 300, t.muted)?,
            ));
        } else if let Some(row) = s.rows.get(s.pick) {
            pane = content_key(PANE, 0, &format!("{}{}", row.group(), row.title));
            if let Some(img) = s.app_icon(row) {
                q.push((589, 148, logo(img, 80)?));
            } else {
                let icon = ui.symbol(row.icon(), 43., 0xffffffff)?;
                q.push((
                    590,
                    149,
                    rect(78, 78, 21., t.accent)?
                        .continuous(true)
                        .with_children(vec![(
                            39 - icon.size().0 / 2,
                            39 - icon.size().1 / 2,
                            icon,
                        )])?,
                ));
            }
            // A meaning shows its word as the title and the meaning below the action.
            let (title, meaning) = match &row.target {
                Target::Define(word) => (word, Some(&row.title)),
                _ => (&row.title, None),
            };
            for (y, v, z, c) in [
                (244, title, 20., t.ink),
                (
                    279,
                    &row.note,
                    13.,
                    if row.stale {
                        if t.light { 0xff934d00 } else { 0xffffbd52 }
                    } else {
                        t.muted
                    },
                ),
            ] {
                let a = label(v, z, 600, 334, c)?;
                q.push((629 - a.size().0 / 2, y, a))
            }
            q.push((463, 331, rect(332, 1, 0., t.faint)?));
            for (i, (title, key)) in s.actions().iter().enumerate() {
                let hint = label(key, 12., 500, 138, t.muted)?;
                let body = vec![
                    (9, 6, label(title, 14., 500, 185, t.ink)?),
                    (335 - hint.size().0, 8, hint),
                ];
                targets.push(30 + i);
                areas.push((30 + i, [455, 345 + i as u32 * 36, 347, 33]));
                q.push((
                    455,
                    345 + i as u32 * 36,
                    rect(347, 33, 8., if i == 0 { t.control } else { 0 })?
                        .keyed(30 + i)
                        .with_children(body)?,
                ));
            }
            for (j, line) in meaning
                .map(|m| wrap(m, 46, 5))
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                q.push((463, 394 + j as u32 * 21, label(line, 14., 400, 334, t.ink)?));
            }
        }
        if !q.is_empty() {
            let (x0, y0) = (437, 121);
            let q = q.into_iter().map(|(x, y, n)| (x - x0, y - y0, n)).collect();
            p.push((
                x0,
                y0,
                Node::leaf(W - x0, H - y0, Paint::Empty)?
                    .keyed(pane)
                    .entering(Appear {
                        offset: [0., if s.look { 4. } else { 8. }],
                        scale: 1.,
                        ms: 180.,
                        ..Appear::ENTER
                    })
                    .with_children(q)?,
            ));
        }
    }
    if let Some(menu) = s.menu.as_ref().filter(|_| expanded) {
        let [x, y] = menu.xy;
        p.push((x, y, sheet(ui, *t, &menu.names, MENU, menu.hover)?));
        // Open, only its rows answer; a click anywhere else on the glass closes it.
        targets = vec![HEAD];
        let rows =
            (0..menu.names.len()).map(|i| (MENU + i, [x + 4, y + 4 + i as u32 * 36, 194, 36]));
        targets.extend(rows.clone().map(|r| r.0));
        areas = rows.collect();
    }
    let plate = rect(W, h, 24., t.tint())?
        .material(Material {
            active: true,
            wash: t.wash,
            squircle: true,
            frosted: t.frosted,
        })
        .readable_tint()
        .keyed(HEAD)
        .with_children(p)?;
    areas.push((HEAD, [0, 0, W, h]));
    Ok(View {
        tree: Node::leaf(W, H, Paint::Empty)?
            .transparent()
            .with_children(vec![(0, 0, plate)])?,
        targets,
        areas,
        caret,
        caret_key,
    })
}

/// Greedy word wrap into at most `lines` lines of about `width` characters; "…" if cut.
fn wrap(text: &str, width: usize, lines: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for word in text.split_whitespace() {
        let fits = out
            .last()
            .is_some_and(|l| l.chars().count() + 1 + word.chars().count() <= width);
        if fits && let Some(l) = out.last_mut() {
            l.push(' ');
            l.push_str(word)
        } else if out.len() == lines {
            out[lines - 1].push('…');
            break;
        } else {
            out.push(word.into())
        }
    }
    out
}
/// Open like a window: scale 0.96 on the snappy spring while fading in 160 ms.
fn open(host: &glass_ui::Host, m: Motion) -> Result<()> {
    host.seed(HEAD, if m.instant || m.fade { 1. } else { 0.96 }, 0.)?;
    host.anchored(HEAD, [0.5, 0.5])?.press(1., m)?;
    host.ease(HEAD, "Opacity", 1., 160., Curve::Out, m)?;
    Ok(())
}
/// `--motion-frames`: Spotlight (fixture index, not focused) opens, types 12 keys
/// 120 ms apart and closes on screen; WGC of its own window only.
pub fn frames(dir: &std::path::Path) -> Result<Vec<String>> {
    use std::time::Instant;
    let ui = Ui::new()?;
    let t = Theme::new(0x182233, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let mut s = sample();
    s.edit("");
    let mut view = draw(&ui, &s, &t)?;
    // A preview host: never takes focus, clicks pass through to the desktop.
    let mut host = ui.host(Kind::Panel, &view.tree, preview::display().percent, true)?;
    let area = glass_sys::desktop::work_area()?;
    host.place(
        [
            area.left + (area.right - area.left - (W as f32 * host.scale()) as i32) / 2,
            area.top + ((area.bottom - area.top - (H as f32 * host.scale()) as i32) / 3).max(0),
        ],
        24.,
        0,
    )?;
    // WGC needs a shown window: show it clear, then start capturing and open.
    host.seed(HEAD, 0.96, 0.)?;
    host.show_inactive()?;
    let mut rec = crate::frames::Rec::new(&host)?;
    rec.run(100)?;
    rec.report("")?;
    let mut out = vec![];
    let start = Instant::now();
    open(&host, m)?;
    view.blink(&host)?;
    rec.handled(start);
    rec.run(450)?;
    out.push(rec.report("spotlight open")?);
    let mut prior = 0;
    for c in "studio brief".chars() {
        let start = Instant::now();
        s.edit(&c.to_string());
        view = draw(&ui, &s, &t)?;
        host.animate_tree(view.tree.clone(), m)?;
        view.blink(&host)?;
        for i in prior..s.rows.len() {
            host.arrive(500 + i, [0., 7.], m)?;
            host.stagger(TOP + i, i - prior, false, m)?;
        }
        prior = s.rows.len();
        rec.handled(start);
        rec.run(120)?;
    }
    rec.run(400)?;
    out.push(rec.report("spotlight typing (12 keys, 120 ms apart)")?);
    rec.shot(&host, HEAD, &dir.join("spotlight-results.png"))?;
    rec.report("")?;
    let done = host.batched(|h| h.transition(HEAD, CLOSE, true, m))?;
    rec.until(&done)?;
    out.push(rec.report("spotlight close")?);
    host.park();
    Ok(out)
}
/// Close like a window: 110 ms fade to 0.98 on the leave curve, then the caller parks.
const CLOSE: Appear = Appear {
    ms: 110.,
    scale: 0.98,
    ..Appear::EXIT
};
fn close(host: &mut glass_ui::Host, input: &mut Input, m: Motion) -> Result<()> {
    let done = host.batched(|h| h.transition(HEAD, CLOSE, true, m))?;
    crate::settle(host, input, done)
}
fn settings() -> String {
    glass_sys::settings_text()
}
fn get<'a>(s: &'a str, k: &str) -> Option<&'a str> {
    s.lines()
        .filter_map(|l| l.trim_start_matches('\u{feff}').split_once('='))
        .find_map(|(name, v)| (name == k).then_some(v))
}
fn sample() -> State {
    State {
        index: Arc::new(Index::named_fixture(&[
            "Studio",
            "Studio Camera",
            "Studio Notes",
            "Studio Timer",
            "Studio Recorder",
        ])),
        web: true,
        ..Default::default()
    }
}
enum Ready {
    Unavailable,
    Paused,
    Index(Arc<Index>, Vec<u32>),
    Rates(spotlight::Rates),
}
fn recent_file() -> Option<std::path::PathBuf> {
    Some(
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("GlassV2/Spotlight/recent"),
    )
}
/// The program file behind an app: its shortcut or program, or the program its Start entry
/// runs (a desktop app with its own id). None for Store apps.
pub(crate) fn app_file(app: &glass_sys::catalog::App) -> Option<std::path::PathBuf> {
    match &app.launch {
        Launch::File(p) => Some(p.clone()),
        Launch::AppId(_) => {
            if let Some(shortcut) = app.matched_shortcut() {
                return Some(shortcut.to_owned());
            }
            let exe = app.identity().0;
            let p = std::path::Path::new(exe);
            (exe.ends_with(".exe") && p.is_absolute()).then(|| p.to_owned())
        }
        Launch::Fixture => None,
    }
}
/// What "Run as administrator" starts: the program itself when the entry passes no arguments
/// (so ModePicker's always-admin list matches it), else the shortcut, which keeps them.
pub(crate) fn admin_target(app: &glass_sys::catalog::App) -> Option<std::path::PathBuf> {
    let (exe, args) = app.identity();
    if args.is_empty() && exe.ends_with(".exe") && std::path::Path::new(exe).is_absolute() {
        return Some(exe.into());
    }
    let p = app_file(app)?;
    (p.is_absolute()
        && p.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("lnk") || (args.is_empty() && e.eq_ignore_ascii_case("exe"))
        }))
    .then_some(p)
}
#[test]
#[ignore = "Read-only current Windows catalog, aggregate counts only"]
fn real_admin_targets() {
    use glass_sys::catalog::{Update, start_index};
    let rx = start_index().expect("catalog");
    let mut count = 0;
    for update in rx {
        if let Update::Indexed(index) = update {
            let mut eligible = 0;
            let mut shortcuts = 0;
            let mut stale = 0;
            let mut native = 0;
            for app in index.apps() {
                count += 1;
                if let Some(target) = admin_target(app) {
                    assert!(target.is_absolute());
                    let link = target
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
                    assert!(link || app.identity().1.is_empty());
                    if link {
                        shortcuts += 1;
                    }
                    if !target.is_file() {
                        stale += 1;
                    }
                    eligible += 1;
                } else if let Launch::AppId(id) = &app.launch
                    && glass_sys::app_actions::registered_admin(id, false)
                {
                    native += 1;
                }
            }
            println!(
                "catalog={count} eligible={eligible} shortcuts={shortcuts} native={native} stale={stale}"
            );
            assert!(eligible > 0);
            break;
        }
    }
    assert!(count > 0);
}
/// 0 open, 1 open file location, 2 run as administrator, 3 uninstall.
pub(crate) fn app_action(app: &glass_sys::catalog::App, action: u8) -> Result<()> {
    let done = match (action, app_file(app)) {
        (1, Some(f)) => shell::reveal(&f),
        (2, _) => {
            let sent = if let Some(target) = admin_target(app) {
                glass_sys::app_actions::run_as_admin(&target)
            } else if let Launch::AppId(id) = &app.launch {
                std::env::current_exe().is_ok_and(|p| {
                    std::process::Command::new(p.with_file_name("ModePickerV2.exe"))
                        .args(["--glass-registered", id])
                        .spawn()
                        .is_ok()
                })
            } else {
                false
            };
            if !sent {
                glass_sys::app_actions::admin_notice(true);
            }
            sent
        }
        _ => shell::launch(app, action),
    };
    if done {
        Ok(())
    } else {
        Err("shell action unavailable".into())
    }
}
pub(crate) fn token(app: &glass_sys::catalog::App) -> u64 {
    let (a, b) = app.identity();
    a.bytes()
        .chain([0])
        .chain(b.bytes())
        .fold(0xcbf29ce484222325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        })
}
pub(crate) fn recent() -> Vec<u64> {
    recent_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
        .lines()
        .take(40)
        .filter_map(|s| s.parse().ok())
        .collect()
}
pub(crate) fn record(app: &glass_sys::catalog::App) {
    use std::fmt::Write;
    let Some(file) = recent_file() else { return };
    let mut text = format!("{}\n", token(app));
    for id in recent().into_iter().take(39) {
        let _ = writeln!(text, "{id}");
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, text);
}
fn workers(online: bool) -> mpsc::Receiver<Ready> {
    let (tx, rx) = mpsc::channel();
    let a = tx.clone();
    let wake = preview::wake();
    std::thread::spawn(move || {
        for _ in 0..2 {
            let Ok(stream) = glass_sys::catalog::start_index() else {
                continue;
            };
            for change in stream {
                let index = match change {
                    glass_sys::catalog::Update::Indexed(index) => index,
                    glass_sys::catalog::Update::Paused => {
                        if a.send(Ready::Paused).is_err() {
                            return;
                        }
                        wake();
                        continue;
                    }
                    _ => continue,
                };
                let history = recent();
                let usage = index
                    .apps()
                    .iter()
                    .map(|app| {
                        let id = token(app);
                        history.iter().filter(|v| **v == id).count() as u32
                    })
                    .collect();
                let _ = a.send(Ready::Index(index, usage));
                wake();
                return;
            }
        }
        let _ = a.send(Ready::Unavailable);
        wake();
    });
    let wake = preview::wake();
    std::thread::spawn(move || {
        if let Some(root) = std::env::var_os("LOCALAPPDATA") {
            let dir = std::path::PathBuf::from(root).join("GlassV2/Spotlight");
            let rates = spotlight::Rates::load(&dir, now(), online, glass_sys::agenda::daily_rates);
            let _ = tx.send(Ready::Rates(rates));
            wake();
        }
    });
    rx
}
pub fn run(watch: Option<std::sync::Arc<preview::Surface>>) -> Result<()> {
    let fixture = watch.is_none();
    let mut fullscreen = glass_sys::desktop::Fullscreen::default();
    if fullscreen.active(&[])? {
        return Ok(());
    }
    let watch = match watch {
        Some(w) => w,
        None => {
            let Some(w) = preview::Surface::open("spotlight", true)? else {
                return Ok(());
            };
            std::sync::Arc::new(w)
        }
    };
    let ui = Ui::new()?;
    let prefs = if fixture { String::new() } else { settings() };
    let read = |k: &str| get(&prefs, k);
    let t = Theme::new(
        preview::glass_tone(),
        bar::config::color(read("glass_colour").unwrap_or_default()),
        read("glass_material") == Some("frosted"),
    );
    let mut m = Motion::current(Preset::Snappy, "spotlight", read);
    let mut s = if fixture {
        sample()
    } else {
        State {
            indexing: true,
            currency: shell::regional_currency(),
            hour24: preview::clock_24h(),
            favorites: read("spotlight_favorites")
                .unwrap_or_default()
                .split(';')
                .filter_map(|v| v.parse().ok())
                .take(3)
                .collect(),
            ..Default::default()
        }
    };
    let mut changes = (!fixture)
        .then(|| glass_sys::catalog::Changes::new(preview::wake()).ok())
        .flatten();
    let mut ready = (!fixture).then(|| {
        workers(!matches!(
            read("spotlight_rates"),
            Some("0" | "false" | "off")
        ))
    });
    'mount: loop {
        let mut view = draw(&ui, &s, &t)?;
        let mut host = ui.host(Kind::Panel, &view.tree, 0, false)?;
        let area = glass_sys::desktop::work_area()?;
        host.place(
            [
                area.left + (area.right - area.left - (W as f32 * host.scale()) as i32) / 2,
                area.top + ((area.bottom - area.top - (H as f32 * host.scale()) as i32) / 3).max(0),
            ],
            24.,
            0,
        )?;
        host.exclude_capture()?;
        host.regions(&view.areas)?;
        let mut input = Input::default();
        input.search_keys();
        let _key = fixture.then(|| shell::Shortcut::register(host.hwnd()));
        loop {
            // A pre-warm only mounts (never shown) and waits parked for the first real open.
            let focus = if watch.take_warm() {
                None
            } else {
                // Re-read reduce motion, power and the speed/style settings on every open.
                let now_prefs = if fixture { String::new() } else { settings() };
                if !fixture {
                    let installed = glass_sys::friday_link::installed_companion().is_some();
                    s.refresh_providers(&now_prefs, installed);
                }
                m = Motion::current(Preset::Snappy, "spotlight", |k| get(&now_prefs, k));
                open(&host, m)?;
                view.blink(&host)?;
                crate::mark(0, 1);
                let focus = host.show_menu()?;
                crate::shown(0);
                Some(focus)
            };
            let mut high = None;
            let (requests, found) = file_worker(fixture);
            let (looks, pictures) = file_worker(fixture);
            // Its own worker: the find worker's debounce would swallow icon requests.
            // Pending requests belonged to the old worker. Retry missing logos
            // once per opening, never on a redraw loop.
            s.icons.retain(|_, img| img.is_some());
            let (logos, logo_found) = file_worker(fixture);
            for (k, launch) in s.wanted_icons() {
                let _ = logos.send(Request::Icon(k, launch));
            }
            let (defines, meanings) = file_worker(fixture);
            let mut sent = 0;
            let mut looking = None;
            let mut prior = 0;
            let mut chip = 0;
            let mut raised = (focus.is_some() && s.pick < s.rows.len()).then_some(FACE + s.pick);
            if let Some(id) = raised {
                host.icon_depth(id, true, m)?;
            }
            let mut pressed = None;
            while let Some(focus) = &focus {
                let event = input.poll(&mut host, &view.targets)?;
                let mut dirty = false;
                if event.is_none() {
                    if changes
                        .as_mut()
                        .is_some_and(glass_sys::catalog::Changes::changed)
                    {
                        s.indexing = true;
                        ready = Some(workers(!matches!(
                            read("spotlight_rates"),
                            Some("0" | "false" | "off")
                        )));
                    }
                    for result in found
                        .try_iter()
                        .chain(pictures.try_iter())
                        .chain(logo_found.try_iter())
                        .chain(meanings.try_iter())
                    {
                        if let Found::Hits(g, _) = result {
                            s.settled = g
                        }
                        dirty |= s.accept(result);
                    }
                    if let Some(rx) = &ready {
                        for change in rx.try_iter() {
                            match change {
                                Ready::Paused => s.paused = true,
                                Ready::Unavailable => {
                                    s.paused = false;
                                    s.indexing = false;
                                }
                                Ready::Index(index, usage) => {
                                    s.paused = false;
                                    s.indexing = false;
                                    s.index = index;
                                    s.usage = usage
                                }
                                Ready::Rates(rates) => {
                                    dirty |= s.refresh_rates(rates);
                                    continue;
                                }
                            }
                            s.update();
                            dirty = true;
                        }
                    }
                }
                if matches!(event, Some(Event::Hover(_)))
                    && let Ok(icon) = logo_found.try_recv()
                {
                    dirty |= s.accept(icon);
                }
                if watch.stopped() {
                    return Ok(());
                }
                if watch.requested()
                    || focus.lost()
                    || fullscreen.active(&[])?
                    || glass_sys::notifications::sharing()
                {
                    break;
                }
                if let Some(event) = event {
                    let mut action = None;
                    // The press springs back on release, wherever the button went up.
                    if matches!(
                        event,
                        Event::Activate(_) | Event::Release(_) | Event::Cancel
                    ) && let Some(id) = pressed.take()
                    {
                        if id >= TOP {
                            let face = FACE + (id - TOP);
                            host.icon_depth(face, raised == Some(face), m)?;
                        } else {
                            host.press(id, false, 1., m)?;
                        }
                    }
                    // The right-click menu takes every event while it is up.
                    if let Some(menu) = s.menu.as_mut() {
                        let row = |id: usize| (MENU..MENU + menu.names.len()).contains(&id);
                        match event {
                            Event::Hover(h) => {
                                let h = h.filter(|id| row(*id)).map(|id| id - MENU);
                                if h == menu.hover {
                                    continue;
                                }
                                menu.hover = h
                            }
                            Event::Press(id) if row(id) => {
                                host.press(id, true, 0.96, m)?;
                                pressed = Some(id);
                                continue;
                            }
                            Event::Activate(id) if row(id) => action = s.choose(id),
                            Event::Release(_) | Event::Character(_) => continue,
                            _ => s.menu = None,
                        }
                    } else {
                        match event {
                            Event::Close | Event::Activate(ESC) if s.look => s.look = false,
                            Event::Close | Event::Activate(ESC) => break,
                            Event::Cancel => {
                                if let Some((key, ctrl, shift)) = input.command() {
                                    match key {
                                        0 => s.marked = shell::composition(host.hwnd(), false),
                                        86 if ctrl => {
                                            if let Some(text) = glass_sys::lyrics_paste::read() {
                                                s.paste(&text)
                                            }
                                        }
                                        1 => {
                                            s.marked.clear();
                                            let text = shell::composition(host.hwnd(), true);
                                            s.edit(&text);
                                            if ctrl {
                                                s.marked = shell::composition(host.hwnd(), false)
                                            }
                                        }
                                        2 => s.marked.clear(),
                                        32 if (s.navigated || s.look) && s.file().is_some() => {
                                            s.look = !s.look
                                        }
                                        80 if ctrl && shift => {
                                            action = s.actions().iter().position(|a| a.1 == PIN)
                                        }
                                        13 => action = s.chord(ctrl, shift),
                                        _ => s.navigate(key, ctrl, shift),
                                    }
                                }
                            }
                            Event::Character(unit) if unit >= 32 => {
                                if (0xd800..=0xdbff).contains(&unit) {
                                    high = Some(unit);
                                    continue;
                                }
                                let pair = [high.take().unwrap_or(0), unit];
                                if let Ok(text) =
                                    String::from_utf16(&pair[usize::from(pair[0] == 0)..])
                                {
                                    s.edit(&text)
                                }
                            }
                            Event::Hover(Some(id)) if id >= TOP && s.pick != id - TOP => {
                                s.pick = id - TOP;
                                s.hover = None
                            }
                            Event::Hover(h) => {
                                let chip = h.filter(|id| (10..16).contains(id)).map(|id| id - 10);
                                if chip == s.hover {
                                    continue;
                                }
                                s.hover = chip
                            }
                            Event::Press(id)
                                if id == ESC || id >= TOP || (10..16).contains(&id) =>
                            {
                                host.press(
                                    if id >= TOP { FACE + (id - TOP) } else { id },
                                    true,
                                    0.94,
                                    m,
                                )?;
                                pressed = Some(id);
                                continue;
                            }
                            Event::Activate(id) if id >= TOP => {
                                s.pick = id - TOP;
                                action = Some(0)
                            }
                            Event::Activate(id) if (30..40).contains(&id) => action = Some(id - 30),
                            Event::Context(id) if id >= TOP => {
                                s.context(id - TOP, input.position())
                            }
                            Event::Activate(17) => {
                                if let Some(word) = s.correction().map(str::to_owned) {
                                    s.selected = true;
                                    s.edit(&word);
                                }
                            }
                            Event::Activate(id) if (10..16).contains(&id) => {
                                s.chip = id - 10;
                                s.update()
                            }
                            _ => {
                                if !dirty {
                                    continue;
                                }
                            }
                        }
                    }
                    if let Some(a) = action
                        && s.activate(a, fixture)
                    {
                        break;
                    }
                    dirty = true;
                }
                if dirty {
                    if sent != s.revision {
                        sent = s.revision;
                        if matches!(s.chip, 0 | 2 | 3) && !s.query.trim().is_empty() {
                            let _ = requests.send(Request::Find(sent, s.chip, s.query.clone()));
                        }
                        if let Some(word) = s.wanted_define() {
                            let _ = defines.send(Request::Define(word));
                        }
                    }
                    for (k, launch) in s.wanted_icons() {
                        let _ = logos.send(Request::Icon(k, launch));
                    }
                    if s.file().is_none() {
                        s.look = false
                    }
                    let current = s
                        .file()
                        .filter(|_| s.look)
                        .map(|p| (s.revision, s.pick, p.to_owned()));
                    if looking != current {
                        s.picture = None;
                        s.bytes = None;
                        if let Some((g, i, p)) = &current {
                            let _ = looks.send(Request::Look(*g, *i, p.clone()));
                        }
                        looking = current;
                    }
                    view = draw(&ui, &s, &t)?;
                    if !s.marked.is_empty() || input.composing_search() {
                        shell::candidate(
                            host.hwnd(),
                            (view.caret as f32 * host.scale()) as i32,
                            (52. * host.scale()) as i32,
                        );
                    }
                    host.animate_tree(view.tree.clone(), m)?;
                    let next = (pressed.is_none() && s.menu.is_none() && s.pick < s.rows.len())
                        .then_some(FACE + s.pick);
                    if raised != next {
                        if let Some(old) = raised {
                            host.icon_depth(old, false, m)?;
                        }
                        if let Some(id) = next {
                            host.icon_depth(id, true, m)?;
                        }
                        raised = next;
                    }
                    view.blink(&host)?;
                    host.regions(&view.areas)?;
                    // Rows new to this frame rise in; late rows from the worker too.
                    let first = if prior == 0 || chip != s.chip {
                        0
                    } else {
                        prior
                    };
                    for i in first..s.rows.len() {
                        host.arrive(500 + i, [0., 7.], m)?;
                        host.stagger(TOP + i, i - first, false, m)?;
                    }
                    chip = s.chip;
                    prior = s.rows.len();
                } else {
                    Input::wait_events(Some(&host), &watch.signals(), Duration::MAX)?
                }
            }
            if let Some(old) = raised {
                host.icon_depth(old, false, m)?;
            }
            drop(requests);
            drop(found);
            drop(looks);
            drop(pictures);
            drop(logos);
            drop(logo_found);
            drop(defines);
            drop(meanings);
            // Unanswered (or failed) logos are asked again next time.
            s.icons.retain(|_, v| v.is_some());
            if focus.is_some() {
                drop(focus);
                close(&mut host, &mut input, m)?;
            }
            host.park();
            if watch.stopped() {
                return Ok(());
            }
            // A parked search needs no layouts or thumbnails from the previous query.
            s.labels.get_mut().clear();
            s.picture = None;
            s.reset_query();
            s.hover = None;
            s.menu = None;
            s.marked.clear();
            let keep: Vec<_> = s
                .rows
                .iter()
                .filter_map(|row| match row.target {
                    Target::App(i) => s.index.apps().get(i).map(token),
                    _ => None,
                })
                .collect();
            s.icons.retain(|id, _| keep.contains(id));
            view = draw(&ui, &s, &t)?;
            host.set_tree(view.tree.clone())?;
            host.regions(&view.areas)?;
            ui.trim_idle();
            input = Input::default();
            input.search_keys();
            let parked = crate::Parked::now(0);
            loop {
                if watch.stopped() {
                    return Ok(());
                }
                let pressed = watch.requested()
                    || matches!(input.poll(&mut host, &[])?, Some(Event::Close))
                        && input.command().is_some_and(|v| v.0 == 612);
                if pressed {
                    crate::mark(0, 0);
                }
                if pressed && !fullscreen.active(&[])? && !glass_sys::notifications::sharing() {
                    break;
                }
                let remaining = parked.remaining(fixture);
                if remaining.is_zero() {
                    drop(_key);
                    drop(view);
                    drop(host);
                    if !parked.wait(&ui, &watch)? {
                        return Ok(());
                    }
                    continue 'mount;
                }
                host.sync_dpi()?;
                Input::wait_events(Some(&host), &watch.signals(), remaining)?;
            }
            host.sync_dpi()?;
        }
    }
}
fn rounded(mut image: glass_sys::pilot_data::Image) -> glass_sys::pilot_data::Image {
    let (w, h) = (image.width as usize, image.height as usize);
    let r = (w.min(h) / 12).min(24);
    let pixels = Arc::make_mut(&mut image.pixels);
    for y in 0..r {
        for x in 0..r {
            let d = ((r - x) as f32 - 0.5).hypot((r - y) as f32 - 0.5);
            let alpha = (r as f32 + 0.5 - d).clamp(0., 1.);
            for i in [
                y * w + x,
                y * w + w - 1 - x,
                (h - 1 - y) * w + x,
                (h - y) * w - 1 - x,
            ] {
                for c in &mut pixels[4 * i..4 * i + 4] {
                    *c = (*c as f32 * alpha).round() as u8
                }
            }
        }
    }
    image
}
fn sample_image() -> glass_sys::pilot_data::Image {
    let mut pixels = Vec::with_capacity(252 * 174 * 4);
    for y in 0i32..174 {
        for x in 0i32..252 {
            let c = if y > 124 + (x - 128).abs() / 6 - (x - 94).abs() / 3 {
                [76, 50, 33, 255]
            } else if y > 62 + (x - 156).abs() / 2 {
                [143, 101, 80, 255]
            } else if y > 45 + (x - 78).abs() * 2 / 3 {
                [165, 129, 118, 255]
            } else if (x - 176).pow(2) + (y - 45).pow(2) < 400 {
                [191, 238, 255, 255]
            } else {
                [
                    210 - y as u8 / 2,
                    135 + y as u8 / 2,
                    126u8.saturating_add(y as u8),
                    255,
                ]
            };
            pixels.extend_from_slice(&c)
        }
    }
    glass_sys::pilot_data::Image {
        width: 252,
        height: 174,
        pixels: pixels.into(),
    }
}
pub fn proof() -> Result<()> {
    let ui = Ui::new_proof()?;
    for (name, bg) in [
        ("bright", 0xffebf3ff),
        ("dark", 0xff18233b),
        ("striped", 0xff122140),
        ("quick-look", 0xff122140),
        ("bar", 0xffdee9f8),
        ("paused", 0xff18233b),
        ("answer", 0xff18233b),
        ("define", 0xff18233b),
        ("url", 0xffebf3ff),
        ("friday", 0xff18233b),
        ("favorites", 0xff122140),
    ] {
        let mut s = sample();
        if name == "define" {
            s.edit("define serendipity");
            s.accept(Found::Defined(
                "serendipity".into(),
                Some((
                    "The occurrence and development of events by chance in a happy or beneficial way, as when you find something valuable you were not looking for.".into(),
                    "noun".into(),
                )),
            ));
        } else if name == "url" {
            s.edit("github.com");
        } else if name == "friday" {
            s.friday = true;
            s.edit("Studio");
            s.pick = s.rows.len() - 1;
        } else if name == "favorites" {
            s.favorites = vec![token(&s.index.apps()[2]), token(&s.index.apps()[0])];
            s.edit("");
        } else if name == "paused" {
            s.paused = true;
            s.indexing = true;
            s.edit("Unavailable");
        } else if name == "answer" {
            s.edit("50 USD to EUR")
        } else if name != "bar" {
            s.edit("Studio");
            s.accept(Found::Hits(s.revision, shell::find("Studio", 0, true)));
            if name == "quick-look" {
                s.pick = 3;
                s.look = true;
                s.picture = Some(rounded(sample_image()));
                s.bytes = Some(862430);
            }
        }
        let t = Theme::new(bg, 0, false);
        let mut p = vec![];
        for x in (0..W + 40).step_by(48) {
            let color = if name == "striped" {
                [bg, 0xff325ca1, 0xfff59171, 0xff64ced6][(x / 48 % 4) as usize]
            } else {
                bg
            };
            p.push((x, 0, rect((W + 40 - x).min(48), H + 40, 0., color)?))
        }
        p.push((20, 20, draw(&ui, &s, &t)?.tree));
        let tree = Node::leaf(W + 40, H + 40, Paint::Empty)?
            .transparent()
            .with_children(p)?;
        let host = ui.host(Kind::Bar, &tree, 100, false)?;
        let mut obs = Observer::proof(&host)?;
        let path = format!("spotlight-{name}.png");
        let mut saved = false;
        for _ in 0..70 {
            Input::pump(&mut [])?;
            Input::wait(&host, Duration::from_millis(12))?;
            if obs.save_fixture(path.as_ref())? {
                saved = true;
                break;
            }
        }
        if !saved {
            return Err("no isolated frame".into());
        }
    }
    Ok(())
}
#[test]
fn field_navigation() {
    let mut s = sample();
    s.marked = "東京".into();
    assert_eq!(s.revision, 0);
    s.marked.clear();
    s.edit("🎧");
    s.navigate(8, false, false);
    assert_eq!(s.query, "");
    s.edit("Studio");
    assert_eq!(s.rows.len(), 6);
    s.navigate(38, false, false);
    assert!(matches!(s.rows[s.pick].target, Target::Web));
    assert!(!s.activate(0, true));
    s.navigate(9, false, false);
    assert_eq!(s.rows.len(), 5);
    s.navigate(65, true, false);
    s.navigate(8, false, false);
    assert!(s.rows.is_empty());
}

enum Found {
    Hits(u64, Vec<shell::Hit>),
    Picture(
        u64,
        usize,
        Option<glass_sys::pilot_data::Image>,
        Option<u64>,
        std::path::PathBuf,
    ),
    Icon(u64, Option<glass_sys::pilot_data::Image>),
    Defined(String, Option<(String, String)>),
}
enum Request {
    Find(u64, usize, String),
    Define(String),
    Look(u64, usize, std::path::PathBuf),
    Icon(u64, Launch),
}
fn file_worker(fixture: bool) -> (mpsc::Sender<Request>, mpsc::Receiver<Found>) {
    let (tx, rx) = mpsc::channel();
    let (out, results) = mpsc::channel();
    let wake = preview::wake();
    std::thread::spawn(move || {
        let Ok(_com) = glass_sys::status::Worker::new() else {
            return;
        };
        while let Ok(mut req) = rx.recv() {
            if matches!(req, Request::Look(..)) {
                for later in rx.try_iter() {
                    req = later;
                }
            }
            // Only the words you stopped typing go to the index or the dictionary (V1 120/250 ms).
            while let Request::Find(..) | Request::Define(..) = req {
                let ms = if matches!(req, Request::Find(..)) {
                    120
                } else {
                    250
                };
                match rx.recv_timeout(Duration::from_millis(ms)) {
                    Ok(later) => req = later,
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(_) => return,
                }
            }
            let result = match req {
                Request::Find(g, chip, q) => Found::Hits(g, shell::find(&q, chip, fixture)),
                Request::Look(g, i, p) => Found::Picture(
                    g,
                    i,
                    if fixture {
                        p.extension().is_some_and(|x| x == "png").then(sample_image)
                    } else {
                        glass_sys::pilot_data::cached_preview(&p).ok()
                    }
                    .map(rounded),
                    if fixture {
                        Some(862430)
                    } else {
                        p.metadata().ok().map(|v| v.len())
                    },
                    p,
                ),
                Request::Define(word) => {
                    let meaning = if fixture {
                        Some((
                            "The faculty of making fortunate discoveries by accident.".into(),
                            "noun".into(),
                        ))
                    } else {
                        shell::define(&word)
                    };
                    Found::Defined(word, meaning)
                }
                Request::Icon(k, launch) => Found::Icon(
                    k,
                    match launch {
                        Launch::AppId(id) => glass_sys::pilot_data::app_icon(&id).ok(),
                        Launch::File(p) => {
                            p.to_str().and_then(|p| glass_sys::pilot_data::icon(p).ok())
                        }
                        Launch::Fixture => None,
                    },
                ),
            };
            if out.send(result).is_err() {
                return;
            }
            wake();
        }
    });
    (tx, results)
}
impl State {
    fn accept(&mut self, result: Found) -> bool {
        match result {
            Found::Hits(g, hits) if g == self.revision => {
                let selected = self.rows.get(self.pick).map(|r| r.target.clone());
                self.rows.retain(|r| !matches!(r.target, Target::Local(_)));
                let at = self
                    .rows
                    .iter()
                    .position(|r| r.target.tail())
                    .unwrap_or(self.rows.len());
                let tail = self.rows.split_off(at);
                let mut hits = hits;
                hits.sort_by_key(|h| !matches!(h, shell::Hit::Page(..)));
                let limit = 6 - tail.len();
                let reserve = usize::from(matches!(hits.first(), Some(shell::Hit::Page(..))));
                let capacity = if !hits.is_empty() && self.chip == 0 {
                    3.max(self.pick + 1).min(limit - reserve)
                } else {
                    limit - reserve
                };
                while self.rows.len() > capacity {
                    let last = self.rows.len() - 1;
                    let keep = selected.as_ref() == Some(&self.rows[last].target);
                    self.rows.remove(last - usize::from(keep));
                }
                for hit in hits {
                    if self.rows.len() >= limit {
                        break;
                    }
                    let title = hit.name();
                    let note = match &hit {
                        shell::Hit::Page(..) => "Windows Settings".into(),
                        shell::Hit::Item { folder: true, .. } => "Folder".into(),
                        shell::Hit::Item { modified, .. } if *modified > 0 => {
                            match (now() - *modified).max(0) / 86400 {
                                0 => "Today".into(),
                                1 => "Yesterday".into(),
                                n => format!("{n}d ago"),
                            }
                        }
                        _ => "File".into(),
                    };
                    self.rows.push(Row {
                        title,
                        note,
                        target: Target::Local(hit),
                        stale: false,
                    })
                }
                self.rows.extend(tail);
                self.pick = selected
                    .filter(|v| !v.tail() || self.navigated)
                    .and_then(|v| self.rows.iter().position(|r| r.target == v))
                    .unwrap_or(0);
                true
            }
            Found::Picture(g, i, img, bytes, path)
                if g == self.revision
                    && i == self.pick
                    && self.look
                    && self.file() == Some(path.as_path()) =>
            {
                self.bytes = bytes;
                self.picture = img;
                true
            }
            Found::Icon(k, img) => {
                let shown = img.is_some();
                self.icons.insert(k, img);
                shown
            }
            Found::Defined(word, meaning) => {
                if self.defined.len() > 200 {
                    self.defined.clear()
                }
                self.defined.insert(word.clone(), meaning.clone());
                let Some((title, note)) = meaning.filter(|_| {
                    self.define_word().as_ref() == Some(&word)
                        && !self.rows.iter().any(|r| r.target == Target::Answer)
                }) else {
                    return false;
                };
                // The meaning becomes the top hit; a row you moved to stays picked.
                self.rows.insert(
                    0,
                    Row {
                        target: Target::Define(word),
                        title,
                        note,
                        stale: false,
                    },
                );
                if self.navigated {
                    self.pick += 1
                } else {
                    self.pick = 0
                }
                true
            }
            _ => false,
        }
    }
    fn file(&self) -> Option<&std::path::Path> {
        match &self.rows.get(self.pick)?.target {
            Target::Local(shell::Hit::Item {
                path,
                folder: false,
                ..
            }) => Some(path),
            _ => None,
        }
    }
}
#[test]
fn app_logos_are_asked_once_and_shown() {
    let mut s = sample();
    s.edit("Studio");
    let wanted = s.wanted_icons();
    assert_eq!(wanted.len(), 5, "one per app row, none for the web row");
    assert!(s.wanted_icons().is_empty(), "never asked twice");
    assert!(
        !s.accept(Found::Icon(wanted[1].0, None)),
        "no logo: glyph stays"
    );
    let img = glass_sys::pilot_data::Image {
        width: 1,
        height: 1,
        pixels: vec![1, 2, 3, 255].into(),
    };
    assert!(s.accept(Found::Icon(wanted[0].0, Some(img))));
    assert_eq!(s.rows.iter().filter(|r| s.app_icon(r).is_some()).count(), 1);
    assert!(s.wanted_icons().is_empty(), "a found logo is kept");
}
#[test]
fn replacing_a_file_in_place_rejects_its_old_picture() {
    let mut s = sample();
    s.chip = 2;
    s.edit("brief");
    let hit = |name: &str| shell::Hit::Item {
        path: name.into(),
        folder: false,
        modified: 1,
    };
    let g = s.revision;
    s.accept(Found::Hits(g, vec![hit("brief.png")]));
    s.look = true;
    s.accept(Found::Hits(g, vec![hit("brief2.png")]));
    assert!(!s.accept(Found::Picture(g, 0, None, Some(55), "brief.png".into())));
    assert!(s.accept(Found::Picture(g, 0, None, Some(32), "brief2.png".into())));
    assert_eq!(s.bytes, Some(32));
}
#[test]
fn rates_keep_file_selection_and_reopen_restores_favorites() {
    let mut s = sample();
    s.favorites.push(token(&s.index.apps()[0]));
    s.chip = 2;
    s.edit("file");
    s.accept(Found::Hits(
        s.revision,
        (0..3)
            .map(|i| shell::Hit::Item {
                path: format!("file{i}.png").into(),
                folder: false,
                modified: 1,
            })
            .collect(),
    ));
    s.pick = 2;
    assert!(s.file().is_some());
    s.look = true;
    s.navigated = true;
    let g = s.revision;
    assert!(!s.refresh_rates(Default::default()));
    assert!(s.look && s.navigated && s.pick == 2 && s.revision == g);
    s.reset_query();
    assert!(s.rows.len() == 1 && s.rows[0].target == Target::App(0));
}
#[test]
fn stale_results_and_preview() {
    let mut s = sample();
    s.chip = 2;
    s.edit("studio");
    let g = s.revision;
    s.edit(" brief");
    assert!(!s.accept(Found::Hits(g, shell::find("studio", 2, true))));
    assert!(s.accept(Found::Hits(
        s.revision,
        shell::find("studio brief", 2, true)
    )));
    assert_eq!(s.rows.len(), 1);
    assert!(s.file().is_some());
    s.look = true;
    assert!(!s.accept(Found::Picture(
        g,
        0,
        None,
        None,
        s.file().expect("file").to_owned()
    )));
    assert!(!s.activate(0, true))
}

pub fn budget() -> Result<()> {
    use glass_ui::diagnostics as diag;
    use std::{io::Write, time::Instant};
    let mut guard = glass_sys::desktop::Fullscreen::default();
    if guard.active(&[])? {
        return Err("fullscreen".into());
    }
    let mut log = std::fs::File::create("spotlight-budget.txt")?;
    let cold = Instant::now();
    let ui = Ui::new_proof()?;
    let ui_us = cold.elapsed().as_micros();
    let mut s = sample();
    let theme = Theme::new(0x182233, 0, false);
    let m = Motion::resolve(
        Preset::Snappy,
        "spotlight",
        |_| None,
        glass_ui::windows_motion()?,
        glass_sys::status::power().is_ok_and(|p| p.ac == Some(false)),
        false,
    );
    let baseline = glass_sys::sample()?.private_working_set;
    let mut host = ui.host(
        Kind::Panel,
        &draw(&ui, &s, &theme)?.tree,
        preview::display().percent,
        false,
    )?;
    let adapter = host.adapter()?;
    let scale = host.scale();
    writeln!(
        log,
        "hidden=true scale={scale} hz={} dwm_hz={} ui_us={ui_us} cold_handler_us={} base_ws={baseline}",
        diag::display_mode(&host)?.hz,
        diag::timing()?.0,
        cold.elapsed().as_micros()
    )?;
    let mut obs = Observer::proof(&host)?;
    let wait = crate::wait_fixture;
    wait(350)?;
    let mut dropped = 0;
    for cycle in 0..50 {
        if host.visible() || guard.active(&[])? {
            return Err("interrupted".into());
        }
        for _ in 0..8 {
            if obs.coverage(scale)?.is_none() {
                break;
            }
        }
        host.panel_visible(false, 0.)?;
        wait(80)?;
        let mut clear = false;
        for _ in 0..70 {
            if let Some((_, 0)) = obs.coverage(scale)? {
                clear = true;
                break;
            }
            wait(2)?
        }
        if !clear {
            writeln!(log, "failed=clear")?;
            return Err("missing clear frame".into());
        }
        let (vblank, period, _) = diag::refresh_grid()?;
        let start = diag::clock()?;
        host.panel_visible(true, 0.)?;
        open(&host, m)?;
        let end = diag::clock()?;
        let mut first = None;
        for _ in 0..125 {
            wait(2)?;
            if let Some((t, w)) = obs.coverage(scale)?
                && w > 1
                && t >= start
            {
                first = Some(t);
                break;
            }
        }
        if first.is_none() {
            writeln!(log, "failed=first")?;
        }
        let t = first.ok_or("no new frame")?;
        let next = period - (end - vblank).rem_euclid(period);
        let refresh = 1 + ((t - end - next + period / 2).div_euclid(period)).max(0);
        let mut max = 0;
        let before_drops = diag::timing()?.1;
        for query in ["S", "St", "", "Studio", ""] {
            let before = Instant::now();
            s.selected = true;
            s.edit(query);
            host.animate_tree(draw(&ui, &s, &theme)?.tree, m)?;
            max = max.max(before.elapsed().as_micros());
            Input::pump(&mut [])?;
            wait(22)?
        }
        wait(260)?;
        dropped += diag::timing()?.1.saturating_sub(before_drops);
        if cycle == 49 {
            writeln!(log, "edits_global_drops={dropped}")?;
        }
        Input::pump(&mut [])?;
        let mem = glass_sys::sample()?;
        let (local, shared) = glass_sys::gpu_bytes(&adapter)?;
        writeln!(
            log,
            "cycle={cycle} handler_us={} opacity_proxy_us={} refresh={refresh} max_edit_us={max} private={} peak_commit={} local={local} shared={shared} handles={}",
            (end - start) / 10,
            (t - start) / 10,
            mem.private_working_set,
            mem.peak_commit,
            glass_sys::handle_count()?
        )?;
    }
    Ok(())
}

pub fn memory_tree(ui: &Ui) -> Result<Node> {
    let s = sample();
    Ok(draw(ui, &s, &Theme::new(0x182233, 0, false))?.tree)
}

#[test]
fn local_rows_survive_edits_and_deliveries() {
    let mut s = sample();
    s.chip = 2;
    s.edit("stud");
    s.accept(Found::Hits(s.revision, shell::find("stud", 2, true)));
    s.edit("io");
    assert!(s.file().is_some());
    s.navigate(32, false, false);
    assert_eq!(s.query, "studio ");
    assert!(!s.look);
    s.chip = 0;
    s.selected = true;
    s.edit("sound");
    s.accept(Found::Hits(
        s.revision,
        vec![
            shell::Hit::Item {
                path: "sound.mp3".into(),
                folder: false,
                modified: 1,
            },
            shell::Hit::Page("Sound", "ms-settings:sound"),
        ],
    ));
    assert!(s.rows.iter().any(|r| r.group() == "Settings"));
    s.selected = true;
    s.edit("studio");
    s.pick = 3;
    s.navigated = true;
    let chosen = s.rows[s.pick].target.clone();
    s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
    assert!(s.rows[s.pick].target == chosen);
    s.pick = s.rows.len() - 1;
    s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
    assert!(s.rows[s.pick].target == Target::Web);
}

#[test]
fn paste_controls_and_utf8_limits() {
    let mut s = State::default();
    s.paste("a\tb\rc\u{1b}d");
    assert_eq!(s.query, "a b c d");
    s.selected = true;
    s.paste(&("x".repeat(1021) + "🎧x"));
    assert_eq!(s.query.len(), 1021);
    s.paste("€xx");
    assert_eq!(s.query.len(), 1024);
}

#[test]
fn reserve_settings_with_a_late_selection() {
    for web in [true, false] {
        let mut s = sample();
        s.web = web;
        s.chip = 0;
        s.rows = (0..6)
            .map(|i| Row {
                target: Target::App(i),
                title: i.to_string(),
                note: String::new(),
                stale: false,
            })
            .collect();
        s.pick = 5;
        if web {
            s.rows.push(Row {
                target: Target::Web,
                title: String::new(),
                note: String::new(),
                stale: false,
            });
        }
        s.accept(Found::Hits(
            s.revision,
            vec![shell::Hit::Page("Sound", "ms-settings:sound")],
        ));
        assert_eq!(s.rows.len(), 6);
        assert!(s.rows[s.pick].target == Target::App(5));
        assert!(s.rows.iter().any(|r| r.group() == "Settings"));
        assert_eq!(s.rows.last().is_some_and(|r| r.target == Target::Web), web);
    }
}
#[test]
fn web_waits_for_file_hits() {
    let mut s = sample();
    s.edit("report2024.pdf");
    assert!(matches!(s.rows[s.pick].target, Target::Web));
    // Not settled: refused before any browser is opened.
    assert!(!s.activate(0, false));
    s.settled = s.revision;
    assert!(s.accept(Found::Hits(s.revision, vec![])));
    assert!(matches!(s.rows[s.pick].target, Target::Web));
}
#[test]
fn caret_blinks_where_it_stands_and_rows_lay_out_once() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("");
    // An empty field still shows the caret, at the start.
    assert_eq!(draw(&ui, &s, &t)?.caret_key, Some(CARET));
    s.edit("studio");
    let end = draw(&ui, &s, &t)?;
    let x = end.caret_key.ok_or("caret")? & !CARET;
    assert!(x > 0 && end.caret == 61 + x as u32);
    s.selected = true;
    assert_eq!(
        draw(&ui, &s, &t)?.caret_key,
        None,
        "selected text hides the caret"
    );
    let rows = s.labels.borrow().len();
    // Typing over the selection brings back the same rows.
    s.edit("studio");
    draw(&ui, &s, &t)?;
    assert_eq!(
        s.labels.borrow().len(),
        rows,
        "unchanged rows reuse their layout"
    );
    Ok(())
}
#[test]
fn favorites_round_trip_and_list_when_empty() {
    let mut s = sample();
    s.edit("Studio Notes");
    s.pick = s
        .rows
        .iter()
        .position(|r| r.title == "Studio Notes")
        .expect("app row");
    let pin = s.actions().iter().position(|a| a.1 == PIN).expect("pin");
    assert_eq!(s.actions()[pin].0, "Pin to favorites");
    assert!(!s.activate(pin, true), "pinning keeps Spotlight open");
    assert_eq!(s.actions()[pin].0, "Remove favorite");
    let notes = token(
        s.index
            .apps()
            .iter()
            .find(|a| a.name == "Studio Notes")
            .expect("app"),
    );
    assert_eq!(s.favorites, vec![notes]);
    // Saved as V1's key, read back by `run`.
    let saved = s
        .favorites
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(";");
    let back: Vec<u64> = saved.split(';').filter_map(|v| v.parse().ok()).collect();
    assert_eq!(back, s.favorites);
    // Newest first, at most 3.
    for name in ["Studio", "Studio Camera", "Studio Timer"] {
        s.selected = true;
        s.edit(name);
        s.pick = s.rows.iter().position(|r| r.title == name).expect("row");
        s.toggle_favorite();
    }
    assert_eq!(s.favorites.len(), 3);
    assert!(!s.favorites.contains(&notes), "the oldest falls off");
    s.selected = true;
    s.edit("");
    assert!(s.tall(), "favourites grow the glass");
    assert_eq!(
        s.rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
        ["Studio Timer", "Studio Camera", "Studio"]
    );
    // Unpinning from the list removes the row at once.
    s.pick = 0;
    s.toggle_favorite();
    assert_eq!(s.rows.len(), 2);
    s.favorites.clear();
    s.update();
    assert!(!s.tall());
}
#[test]
fn parked_search_rechecks_providers_before_another_query() {
    let mut s = sample();
    for (prefs, installed, friday, web) in [
        ("", false, false, true),
        ("", true, true, true),
        ("spotlight_friday=0\nspotlight_web=off", true, false, false),
        ("", false, false, true),
    ] {
        s.reset_query();
        s.refresh_providers(prefs, installed);
        s.edit("define example");
        assert_eq!(
            s.rows.iter().any(|r| matches!(r.target, Target::Friday)),
            friday
        );
        assert_eq!(s.wanted_define().is_some(), web);
        s.accept(Found::Defined("example".into(), None));
        assert!(s.wanted_define().is_none());
    }
}
#[test]
fn define_url_web_and_friday_rows() {
    let mut s = sample();
    s.edit("define serendipity");
    assert_eq!(s.wanted_define().as_deref(), Some("serendipity"));
    assert!(!s.accept(Found::Defined(
        "other".into(),
        Some(("x".into(), "y".into()))
    )));
    s.navigated = true;
    s.pick = 0;
    assert!(s.accept(Found::Defined(
        "serendipity".into(),
        Some(("A happy accident.".into(), "noun".into()))
    )));
    assert_eq!(s.pick, 1, "a row you moved to stays picked");
    assert!(s.rows[0].target == Target::Define("serendipity".into()));
    assert_eq!(s.wanted_define(), None, "asked once");
    // Cached: the next edit shows it at once, as the top hit.
    s.edit(" ");
    assert!(matches!(s.rows[0].target, Target::Define(_)));
    assert_eq!(s.actions(), vec![("Open dictionary", "Enter")]);
    // Unknown words are remembered too, and web results off means no lookups.
    s.selected = true;
    s.edit("define zzzq");
    s.accept(Found::Defined("zzzq".into(), None));
    assert!(
        s.rows
            .iter()
            .all(|r| !matches!(r.target, Target::Define(_)))
    );
    s.web = false;
    s.selected = true;
    s.edit("define cat");
    assert_eq!(s.wanted_define(), None);
    s.web = true;
    s.selected = true;
    s.edit("github.com");
    assert!(s.rows[0].target == Target::Url("https://github.com".into()));
    assert!(matches!(
        s.rows.last().map(|r| &r.target),
        Some(Target::Web)
    ));
    assert_eq!(s.rows.last().map(|r| r.note.as_str()), Some("Google"));
    // FRIDAY: the last row, only when on; the fixture never hands anything over.
    s.friday = true;
    s.selected = true;
    s.edit("Studio");
    let last = s.rows.len() - 1;
    assert!(s.rows[last].target == Target::Friday);
    assert!(s.rows[last - 1].target == Target::Web);
    assert_eq!(s.rows[last].title, "Ask FRIDAY about “Studio”");
    s.pick = last;
    assert!(!s.activate(0, true));
    // Late file hits keep both tail rows at the end, and the total at most 6.
    s.settled = s.revision;
    s.accept(Found::Hits(s.revision, shell::find("Studio", 0, true)));
    assert!(s.rows.len() <= 6);
    assert!(s.rows[s.rows.len() - 1].target == Target::Friday);
    assert!(s.rows[s.rows.len() - 2].target == Target::Web);
    assert_eq!(
        wrap("one two three four five six", 9, 2),
        ["one two", "three…"]
    );
}
#[test]
fn timer_and_stopwatch_rows() {
    let mut s = sample();
    s.edit("timer 1h 30m");
    assert!(s.rows[0].target == Target::Timer(5400));
    assert_eq!(s.rows[0].title, "Start a 90:00 timer");
    assert_eq!(s.actions(), vec![("Start", "Enter")]);
    s.pick = 0;
    assert!(!s.activate(0, true), "the fixture starts nothing");
    s.selected = true;
    s.edit("stopwatch");
    assert!(s.rows[0].target == Target::Stopwatch);
    s.selected = true;
    s.edit("timer");
    assert!(s.rows.iter().all(|r| !matches!(r.target, Target::Timer(_))));
}
#[test]
fn every_row_chip_and_action_takes_its_own_click() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("studio");
    s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
    for pick in [0, s.rows.len() - 1] {
        s.pick = pick;
        let v = draw(&ui, &s, &t)?;
        // The glass is the last area, so it only takes clicks no target took (V2 live bug:
        // one area over the whole glass made every row and action unclickable).
        assert_eq!(v.areas.last().map(|a| a.0), Some(HEAD));
        assert_eq!(v.areas.len(), v.targets.len());
        assert!(v.areas.contains(&(ESC, [750, 16, 58, 36])));
        assert!(v.areas.iter().any(|a| a.0 == TOP) && v.areas.iter().any(|a| a.0 == 30));
        for &(id, [x, y, w, h]) in &v.areas[..v.areas.len() - 1] {
            let (cx, cy) = (x + w / 2, y + h / 2);
            let first = v.areas.iter().find(|(_, [ax, ay, aw, ah])| {
                cx >= *ax && cx < ax + aw && cy >= *ay && cy < ay + ah
            });
            assert_eq!(first.map(|a| a.0), Some(id), "area order");
            assert_eq!(
                v.tree.hit(cx as i32, cy as i32, &v.targets),
                Some(id),
                "area matches the drawing"
            );
        }
    }
    Ok(())
}
/// Every Spotlight target presses: rows (0.97) and chips (0.94) on Spotlight's own press,
/// the action buttons and the rest on the engine's default. Only the glass is a region.
#[test]
fn every_button_presses() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("studio");
    s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
    let v = draw(&ui, &s, &t)?;
    let own: Vec<_> = (v.targets.iter().copied())
        .filter(|&id| id >= TOP || (10..16).contains(&id))
        .collect();
    let gaps = glass_ui::diagnostics::press_gaps(&ui, &v.tree, &v.targets, &own)?;
    assert_eq!(gaps, [HEAD], "targets with no press");
    Ok(())
}
#[test]
fn enter_chords_follow_the_row_actions() {
    let mut s = sample();
    s.edit("studio");
    s.pick = s
        .rows
        .iter()
        .position(|r| matches!(r.target, Target::App(_)))
        .expect("app");
    let names: Vec<_> = s.actions().iter().map(|a| a.0).collect();
    assert_eq!(names, ["Open", REVEAL_APP, ADMIN, COPY, "Pin to favorites"]);
    assert_eq!(s.chord(false, false), Some(0));
    assert_eq!(s.chord(true, false), Some(1));
    assert_eq!(s.chord(true, true), Some(2));
    // A row without them: Ctrl+Enter no longer falls on another action (it pinned before).
    s.pick = s
        .rows
        .iter()
        .position(|r| r.target == Target::Web)
        .expect("web");
    assert_eq!((s.chord(true, false), s.chord(true, true)), (None, None));
    assert!(!s.activate(3, true));
    let app = &s.index.apps()[0];
    assert!(
        app_file(app).is_none() && admin_target(app).is_none(),
        "fixtures run nothing"
    );
}
#[test]
fn right_click_menu_runs_the_rows_actions() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("studio");
    s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
    let app = (s.rows.iter())
        .position(|r| matches!(r.target, Target::App(_)))
        .expect("app");
    s.context(app, [800., 520.]);
    let menu = s.menu.as_ref().expect("menu");
    assert_eq!(menu.names, ["Open", ADMIN, REVEAL_APP, COPY]);
    assert!(
        menu.xy[0] + 202 <= W && menu.xy[1] + 4 * 36 + 8 <= H,
        "inside the glass"
    );
    // Open, only its rows answer, and every one of them presses.
    let v = draw(&ui, &s, &t)?;
    assert_eq!(v.targets, [HEAD, MENU, MENU + 1, MENU + 2, MENU + 3]);
    let gaps = glass_ui::diagnostics::press_gaps(&ui, &v.tree, &v.targets, &v.targets[1..])?;
    assert_eq!(gaps, [HEAD], "targets with no press");
    // "Run as administrator" is the same action as Ctrl+Shift+Enter on that row.
    s.pick = 0;
    assert_eq!(s.choose(MENU + 1), s.chord(true, true));
    assert_eq!(s.pick, app);
    assert!(s.menu.is_none());
    // Files get Open, Show in folder, Copy path; the web row has no menu.
    if let Some(file) =
        (s.rows.iter()).position(|r| matches!(r.target, Target::Local(shell::Hit::Item { .. })))
    {
        s.context(file, [0., 0.]);
        assert_eq!(
            s.menu.as_ref().expect("file menu").names,
            ["Open", REVEAL_FILE, COPY]
        );
    }
    let web = (s.rows.iter())
        .position(|r| r.target == Target::Web)
        .expect("web");
    s.context(web, [0., 0.]);
    assert!(s.menu.is_none());
    Ok(())
}
