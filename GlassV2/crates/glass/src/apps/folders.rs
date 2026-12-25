//! V1-compatible grouping. V1 supplies defaults only. Apps owns its V2 overrides.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
const SLOTS: usize = 24;
const NOT_GROUP: [&str; 8] = [
    "microsoft",
    "windows",
    "google",
    "visual",
    "my",
    "the",
    "app",
    "new",
];
const MENU: usize = 40;
pub(super) const FOLDER: usize = 1 << 22;
fn slot(n: usize) -> String {
    format!("apps_folder_{n}")
}
fn today() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .saturating_sub(1_704_067_200)
        / 86_400
}
fn hash(key: &str) -> String {
    let h = key
        .to_lowercase()
        .encode_utf16()
        .fold(2_166_136_261u32, |h, c| {
            (h ^ u32::from(c)).wrapping_mul(16_777_619)
        });
    format!("{h:08x}")
}
fn first_seen(known: &str, apps: &[App], now: u64) -> (HashSet<usize>, Option<String>) {
    let mut days: BTreeMap<_, _> = known
        .split('|')
        .filter_map(|s| {
            let (k, t) = s.split_once('*')?;
            (k.len() == 8 && k.bytes().all(|b| b.is_ascii_hexdigit()))
                .then_some((k.to_ascii_lowercase(), t.parse::<u64>().ok()?))
        })
        .collect();
    let n = days.len();
    let current: HashSet<_> = apps.iter().map(|a| hash(id(a))).collect();
    days.retain(|k, _| current.contains(k));
    let removed = days.len() != n;
    let mut dots = HashSet::new();
    for (i, app) in apps.iter().enumerate() {
        let day = *days
            .entry(hash(id(app)))
            .or_insert(if n == 0 { 0 } else { now });
        if day > 0 && day <= now && now - day < 3 {
            dots.insert(i);
        }
    }
    let update = (removed || days.len() != n).then(|| {
        days.into_iter()
            .map(|(k, v)| format!("{k}*{v}"))
            .collect::<Vec<_>>()
            .join("|")
    });
    (dots, update)
}
#[derive(Default)]
pub(super) struct Profile {
    pub values: Options,
    store: Option<glass_core::Settings>,
}
impl Profile {
    pub fn live() -> Result<Self> {
        let mut values = options();
        let dir = std::path::PathBuf::from(
            std::env::var_os("LOCALAPPDATA").ok_or("Apps configuration unavailable")?,
        )
        .join(r"GlassV2\Apps");
        let Ok(store) = glass_core::Settings::open(&dir, None) else {
            eprintln!("Apps settings unreadable; using read-only defaults");
            return Ok(Self {
                values,
                store: None,
            });
        };
        values.extend(store.selected(|key| key.starts_with("apps_")));
        Ok(Self {
            values,
            store: Some(store),
        })
    }
    /// A kept-ready Apps reads the settings again; an unreadable file keeps these.
    pub fn reload(&mut self) {
        if let Ok(fresh) = Self::live()
            && fresh.store.is_some()
        {
            *self = fresh;
        }
    }
    fn set(&mut self, key: &str, v: String) -> Result<()> {
        if v.contains(['\n', '\r', '\0']) {
            return Err("Invalid Apps value".into());
        }
        if let Some(store) = &mut self.store
            && store.set(key, &v).is_err()
        {
            eprintln!("Apps settings write failed; retained in memory");
        }
        self.values.insert(key.into(), v);
        Ok(())
    }
}
#[derive(Clone)]
struct Folder {
    name: String,
    slot: usize,
    members: Vec<usize>,
}
#[derive(Default)]
pub(super) struct Library {
    pub hidden: HashSet<usize>,
    hidden_ids: std::collections::BTreeSet<String>,
    pub dots: HashSet<usize>,
    folders: Vec<Folder>,
    pub member: HashMap<usize, usize>,
    pub opened: Option<usize>,
    /// The grid under the open folder: its page, the first page of its band and its items.
    pub parent_page: usize,
    pub parent_base: usize,
    pub background: Vec<usize>,
    pub rename: Option<Vec<u16>>,
    pub revealing: bool,
    pub menu: Option<Menu>,
}
impl Library {
    pub fn build(index: &Index, tools: &HashSet<usize>, prefs: &Options) -> Self {
        let apps = index.apps();
        let hidden_ids: std::collections::BTreeSet<_> = value(prefs, "apps_hidden")
            .split('|')
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect();
        let by_id: HashMap<_, _> = apps
            .iter()
            .enumerate()
            .map(|(i, a)| (id(a).to_lowercase(), i))
            .collect();
        let hidden = hidden_ids
            .iter()
            .filter_map(|key| by_id.get(key).copied())
            .collect();
        let mut lib = Self {
            hidden_ids,
            hidden,
            ..Self::default()
        };
        for n in 1..=SLOTS {
            let Some((name, ids)) = value(prefs, &slot(n)).split_once('|') else {
                continue;
            };
            let mut members = vec![];
            for key in ids.split('|') {
                if let Some(&i) = by_id.get(&key.to_lowercase())
                    && !lib.hidden.contains(&i)
                    && !lib.member.contains_key(&i)
                    && !members.contains(&i)
                {
                    members.push(i)
                }
            }
            if members.len() >= 2 {
                lib.add(Folder {
                    name: name.to_owned(),
                    members,
                    slot: n,
                })
            }
        }
        let skip: HashSet<_> = value(prefs, "apps_ungrouped").split('|').collect();
        let mut suite = vec![];
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, a) in apps.iter().enumerate() {
            if skip.contains(hash(id(a)).as_str())
                || tools.contains(&i)
                || lib.hidden.contains(&i)
                || lib.member.contains_key(&i)
            {
                continue;
            }
            if office(&a.name) {
                suite.push(i);
                continue;
            }
            let word = a.name.split(' ').next().unwrap_or_default().to_lowercase();
            if word.chars().count() >= 3 && !NOT_GROUP.contains(&word.as_str()) {
                groups.entry(word).or_default().push(i)
            }
        }
        if suite.len() >= 2 {
            lib.add(Folder {
                name: "Office".into(),
                members: suite,
                slot: 0,
            })
        }
        for members in groups.into_values().filter(|v| v.len() >= 3) {
            let name = apps[members[0]]
                .name
                .split(' ')
                .next()
                .unwrap_or_default()
                .to_owned();
            lib.add(Folder {
                name,
                members,
                slot: 0,
            })
        }
        lib
    }
    fn add(&mut self, f: Folder) {
        let key = FOLDER + self.folders.len();
        for &i in &f.members {
            self.member.insert(i, key);
        }
        self.folders.push(f)
    }
    fn folder(&self, key: usize) -> Option<&Folder> {
        self.folders.get(key.checked_sub(FOLDER)?)
    }
    pub fn name(&self, key: usize) -> Option<&str> {
        self.folder(key).map(|f| f.name.as_str())
    }
    pub fn members(&self, key: usize) -> &[usize] {
        self.folder(key).map_or(&[], |f| &f.members)
    }
    pub fn all(&self, n: usize, tools: &HashSet<usize>) -> Vec<usize> {
        let mut seen = HashSet::new();
        (0..n)
            .filter(|i| !tools.contains(i) && !self.hidden.contains(i))
            .map(|i| self.member.get(&i).copied().unwrap_or(i))
            .filter(|i| seen.insert(*i))
            .collect()
    }
    fn save(&self, f: &Folder, apps: &[App], profile: &mut Profile) -> Result<()> {
        if !(1..=SLOTS).contains(&f.slot) {
            return Err("Invalid folder".into());
        }
        let text = if f.members.len() < 2 {
            String::new()
        } else {
            let mut ids = vec![f.name.replace('|', "")];
            for &i in &f.members {
                let key = id(&apps[i]);
                if key.contains('|') {
                    return Err("Invalid folder member".into());
                }
                ids.push(key.into());
            }
            ids.join("|")
        };
        profile.set(&slot(f.slot), text)
    }
    fn free_slot(apps: &[App], profile: &Profile) -> Option<usize> {
        let ids: HashSet<_> = apps.iter().map(|a| id(a).to_lowercase()).collect();
        (1..=SLOTS).find(|n| {
            !value(&profile.values, &slot(*n))
                .split('|')
                .skip(1)
                .any(|s| ids.contains(&s.to_lowercase()))
        })
    }
    fn merge(
        &self,
        app: usize,
        target: usize,
        apps: &[App],
        profile: &mut Profile,
    ) -> Result<bool> {
        if app == target || app >= apps.len() || self.member.contains_key(&app) {
            return Ok(false);
        }
        let mut folder = if let Some(f) = self.folder(target) {
            f.clone()
        } else if target < apps.len() {
            let a = apps[app].name.split(' ').next().unwrap_or_default();
            let b = apps[target].name.split(' ').next().unwrap_or_default();
            let name = if a.chars().count() >= 3 && a.eq_ignore_ascii_case(b) {
                a
            } else {
                "Folder"
            };
            Folder {
                name: name.to_owned(),
                slot: 0,
                members: vec![target],
            }
        } else {
            return Ok(false);
        };
        if folder.slot == 0 {
            let Some(n) = Self::free_slot(apps, profile) else {
                return Ok(false);
            };
            folder.slot = n;
        }
        folder.members.push(app);
        self.save(&folder, apps, profile)?;
        Ok(true)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Open,
    Hide,
    Show,
    Remove,
    Ungroup,
    Rename,
    Reveal,
    Admin,
    NoAdmin,
    Keep,
    Shortcut,
    Properties,
    Settings,
    Uninstall,
}
impl Command {
    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Keep => "Keep in Dock",
            Self::Hide => "Hide from Apps",
            Self::Show => "Show hidden apps",
            Self::Remove => "Remove from folder",
            Self::Rename => "Rename",
            Self::Reveal => "Open file location",
            Self::Admin => "Run as administrator",
            Self::NoAdmin => "Admin unavailable",
            Self::Shortcut => "Create Desktop shortcut",
            Self::Properties => "Properties",
            Self::Settings => "App settings",
            Self::Uninstall => "Uninstall…",
            Self::Ungroup => "Ungroup",
        }
    }
}
pub(super) struct Menu {
    target: usize,
    xy: [u32; 2],
    rows: Vec<Command>,
    /// The row under the pointer.
    hover: Option<usize>,
}
impl Menu {
    pub fn regions(&self, g: Geometry) -> Areas {
        let [x, y] = self.xy;
        let mut areas: Areas = (0..self.rows.len())
            .map(|n| (MENU + n, [x + 4, y + 4 + n as u32 * 36, 194, 36]))
            .collect();
        areas.push((BACK, [0, 0, g.width(), g.height()]));
        areas
    }
    /// Lights the row under the pointer; true when that changed.
    pub fn light(&mut self, target: Option<usize>) -> bool {
        let row = target
            .and_then(|id| id.checked_sub(MENU))
            .filter(|&n| n < self.rows.len());
        std::mem::replace(&mut self.hover, row) != row
    }
    pub fn view(&self, ui: &Ui, t: Theme) -> Result<(u32, u32, Node)> {
        let labels: Vec<_> = self.rows.iter().map(|c| c.label()).collect();
        Ok((
            self.xy[0],
            self.xy[1],
            crate::search::sheet(ui, t, &labels, MENU, self.hover, |_| false)?,
        ))
    }
}
impl Grid {
    pub fn group(&mut self, prefs: &Options) {
        // A hide, a folder action or a catalog refresh stays on its page (a folder's: the
        // page it was opened from).
        let page = if self.lib.opened.is_some() {
            self.lib.parent_page
        } else {
            self.page
        };
        self.lib = Library::build(&self.index, &self.tools, prefs);
        self.lib.dots = first_seen(value(prefs, "apps_first"), self.index.apps(), today()).0;
        self.tiles.clear();
        self.filter();
        self.page = page.min(self.count() - 1);
        self.base = self
            .page
            .saturating_sub(1)
            .min(self.count().saturating_sub(3));
    }
    pub fn mark_seen(&mut self, profile: &mut Profile) -> Result<()> {
        let (dots, save) = first_seen(
            value(&profile.values, "apps_first"),
            self.index.apps(),
            today(),
        );
        if let Some(v) = save {
            profile.set("apps_first", v)?
        }
        self.lib.dots = dots;
        Ok(())
    }
    pub fn clear_dot(&mut self, i: usize, profile: &mut Profile) -> Result<()> {
        if self.lib.dots.remove(&i) {
            let token = hash(id(&self.index.apps()[i]));
            let days = value(&profile.values, "apps_first")
                .split('|')
                .map(|row| {
                    if row.starts_with(&token) {
                        format!("{token}*0")
                    } else {
                        row.to_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join("|");
            profile.set("apps_first", days)?;
            self.tiles.remove(&i);
            if let Some(parent) = self.lib.member.get(&i) {
                self.tiles.remove(parent);
            }
        }
        Ok(())
    }
    pub fn restore(&mut self, i: usize, profile: &mut Profile) -> Result<()> {
        self.lib
            .hidden_ids
            .remove(&id(&self.index.apps()[i]).to_lowercase());
        profile.set(
            "apps_hidden",
            self.lib
                .hidden_ids
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join("|"),
        )?;
        self.group(&profile.values);
        Ok(())
    }
    pub fn finish_name(&mut self, profile: &mut Profile) -> Result<()> {
        let Some(text) = self.lib.rename.take() else {
            return Ok(());
        };
        let name = String::from_utf16_lossy(&text).replace('|', "");
        if !name.trim().is_empty()
            && let Some(mut f) = self.lib.opened.and_then(|k| self.lib.folder(k)).cloned()
        {
            let apps = self.index.apps();
            if f.slot == 0 {
                let Some(n) = Library::free_slot(apps, profile) else {
                    return Ok(());
                };
                f.slot = n;
            }
            f.name = name.trim().to_owned();
            self.lib.save(&f, apps, profile)?;
            let n = f.slot;
            self.group(&profile.values);
            if let Some(index) = self.lib.folders.iter().position(|f| f.slot == n) {
                let key = FOLDER + index;
                if let Some(pos) = self.items.iter().position(|item| *item == key) {
                    self.page = pos / self.geo.capacity();
                    self.enter(key);
                }
            }
        }
        Ok(())
    }
    pub fn merge(&mut self, app: usize, target: usize, profile: &mut Profile) -> Result<bool> {
        let changed = self.lib.merge(app, target, self.index.apps(), profile)?;
        if changed {
            self.group(&profile.values)
        }
        Ok(changed)
    }
    /// Open folder `key`; returns the tapped icon's centre on the plate (DIP),
    /// where the folder grows from.
    pub fn enter(&mut self, key: usize) -> Option<[f32; 2]> {
        if key < FOLDER {
            return None;
        }
        let at = self.page_at(self.page).iter().position(|&i| i == key)?;
        let [x, y, w, h] = self.geo.slot(at);
        self.lib.background = self.items.clone();
        self.lib.parent_page = self.page;
        self.lib.parent_base = self.base;
        self.lib.opened = Some(key);
        self.filter();
        Some([(24 + x + w / 2) as f32, (TOP + y + h / 2) as f32])
    }
    pub fn leave(&mut self) {
        self.lib.rename = None;
        self.lib.revealing = false;
        self.lib.background.clear();
        self.lib.opened = None;
        self.filter();
        self.page = self.lib.parent_page.min(self.count() - 1);
        self.base = self.lib.parent_base.min(self.page);
    }
    pub fn context(&mut self, k: usize, [x, y]: [f32; 2]) {
        let mut rows = vec![];
        if k >= TILE && self.page_at(self.page).contains(&(k - TILE)) {
            let i = k - TILE;
            rows.push(Command::Open);
            if self.lib.folder(i).is_some() {
                rows.extend([Command::Ungroup, Command::Rename]);
            } else {
                // V1 AppMenu's order: what Start offers, then Uninstall, then Apps' own rows.
                let app = &self.index.apps()[i];
                let fixture = matches!(app.launch, Launch::Fixture);
                rows.push(
                    if fixture
                        || matches!(app.launch, Launch::AppId(_))
                        || crate::search::admin_target(app).is_some()
                    {
                        Command::Admin
                    } else {
                        Command::NoAdmin
                    },
                );
                if fixture || crate::search::app_file(app).is_some() {
                    rows.push(Command::Reveal);
                }
                if fixture || crate::search::dock_id(&app.launch, app.identity()).is_some() {
                    rows.push(Command::Keep);
                }
                rows.push(Command::Shortcut);
                if fixture || crate::search::app_file(app).is_some() {
                    rows.push(Command::Properties);
                }
                if glass_sys::app_actions::has_settings(app) {
                    rows.push(Command::Settings);
                }
                rows.push(Command::Uninstall);
                if self
                    .lib
                    .opened
                    .and_then(|key| self.lib.folder(key))
                    .is_some_and(|f| f.slot != 0)
                {
                    rows.push(Command::Remove)
                }
                rows.push(Command::Hide);
            }
        } else if k == BACK && !self.lib.hidden_ids.is_empty() {
            rows.push(Command::Show);
        }
        self.lib.menu = (!rows.is_empty()).then(|| Menu {
            target: k.saturating_sub(TILE),
            xy: [
                (x as u32).clamp(10, self.geo.width() - 212),
                (y as u32).clamp(
                    10,
                    self.geo
                        .height()
                        .saturating_sub(rows.len() as u32 * 36 + 18)
                        .max(10),
                ),
            ],
            rows,
            hover: None,
        });
    }
    pub fn choose(&mut self, k: usize, profile: &mut Profile) -> Result<Option<Event>> {
        let Some(menu) = self.lib.menu.take() else {
            return Ok(None);
        };
        let Some(&cmd) = menu.rows.get(k.wrapping_sub(MENU)) else {
            return Ok(None);
        };
        let i = menu.target;
        let apps = self.index.apps();
        match cmd {
            Command::Open => return Ok(Some(Event::Activate(TILE + i))),
            Command::Hide => {
                let mut hidden = self.lib.hidden_ids.clone();
                let key = id(&apps[i]);
                if key.contains('|') {
                    return Err("Invalid app identifier".into());
                }
                hidden.insert(key.to_lowercase());
                profile.set(
                    "apps_hidden",
                    hidden.into_iter().collect::<Vec<_>>().join("|"),
                )?
            }
            Command::Show => {
                self.lib.revealing = true;
                self.lib.opened = None;
                self.filter();
                return Ok(None);
            }
            Command::Rename => {
                self.enter(i);
                self.lib.rename = Some(Vec::new());
                return Ok(None);
            }
            Command::Keep => {
                let app = &apps[i];
                let done = self.fixture
                    || crate::search::dock_id(&app.launch, app.identity())
                        .is_some_and(|id| dock::pin_app(&id));
                if !done {
                    eprintln!("Apps action unavailable");
                }
                return Ok(None);
            }
            Command::Shortcut | Command::Properties | Command::Settings => {
                let app = &apps[i];
                let done = self.fixture
                    || match cmd {
                        Command::Shortcut => glass_sys::app_actions::desktop_shortcut(app),
                        Command::Settings => glass_sys::app_actions::app_settings(app),
                        _ => crate::search::app_file(app)
                            .is_some_and(|f| glass_sys::app_actions::properties(&f)),
                    };
                if !done {
                    eprintln!("Apps action unavailable");
                }
                return Ok(None);
            }
            Command::NoAdmin => {
                if !self.fixture {
                    glass_sys::app_actions::admin_notice(false);
                }
                return Ok(None);
            }
            Command::Reveal | Command::Admin | Command::Uninstall => {
                if !self.fixture
                    && crate::search::app_action(
                        &apps[i],
                        if cmd == Command::Reveal {
                            1
                        } else if cmd == Command::Admin {
                            2
                        } else {
                            3
                        },
                    )
                    .is_err()
                {
                    eprintln!("Apps action unavailable");
                }
                return Ok(None);
            }
            Command::Remove => {
                if let Some(mut f) = self
                    .lib
                    .opened
                    .and_then(|key| self.lib.folder(key))
                    .cloned()
                {
                    f.members.retain(|&a| a != i);
                    self.lib.save(&f, apps, profile)?
                }
            }
            Command::Ungroup => {
                if let Some(f) = self.lib.folder(i) {
                    let mut keys: std::collections::BTreeSet<String> =
                        value(&profile.values, "apps_ungrouped")
                            .split('|')
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .collect();
                    keys.extend(f.members.iter().map(|&n| hash(id(&apps[n]))));
                    profile.set(
                        "apps_ungrouped",
                        keys.into_iter().collect::<Vec<_>>().join("|"),
                    )?;
                    if f.slot > 0 {
                        profile.set(&slot(f.slot), String::new())?;
                    }
                }
            }
        }
        self.group(&profile.values);
        Ok(None)
    }
    /// `glyph`: the key of the sign on a placeholder.
    pub fn icon(&self, ui: &Ui, i: usize, d: u32, glyph: usize) -> Result<Node> {
        if i >= FOLDER {
            let mini = d * 3 / 8;
            let gap = (d - 2 * mini) / 3;
            // Its small icons wear the folder's key set, not their own.
            let set = self.on(i) - i;
            let mut parts = vec![];
            for (n, &child) in self.lib.members(i).iter().take(4).enumerate() {
                let key = if self.icons.contains_key(&child) {
                    MINI
                } else {
                    MINI_WAIT
                };
                parts.push((
                    gap + n as u32 % 2 * (gap + mini),
                    gap + n as u32 / 2 * (gap + mini),
                    self.icon(ui, child, mini, set + MINI_GLYPH + child)?
                        .keyed(set + key + child),
                ))
            }
            return Ok(rect(d, d, self.theme.field, d as f32 * 0.235)?.with_children(parts)?);
        }
        if let Some(p) = self.icons.get(&i) {
            // An icon as light (or dark) as the plate gets its own contact shadow. Done as the
            // tile is built, so another tone does it again.
            let mut paint = p.clone();
            let on = if self.theme.light {
                glass_ui::Tone::Light
            } else {
                glass_ui::Tone::Dark
            };
            if let Paint::Image {
                width,
                height,
                bgra,
            } = &mut paint
                && let Some(lifted) =
                    glass_ui::lift_icon(bgra, *width as usize, *height as usize, on)
            {
                *bgra = lifted.into();
            }
            return Ok(Node::leaf(d, d, paint)?);
        }
        if self.fixture {
            return placeholder(ui, i, d, glyph);
        }
        // Still being read: the place stays clear and the icon fades in there.
        if !self.bare.contains(&i) {
            return Ok(Node::leaf(d, d, Paint::Empty)?);
        }
        Ok(
            rect(d, d, self.theme.control, d as f32 * 0.235)?.with_children(vec![center(
                d,
                d,
                ui.symbol('\u{E71D}', d as f32 * 0.5, self.theme.muted)?
                    .keyed(glyph),
            )])?,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_seen_uses_the_same_day_epoch_and_hash() -> Result<()> {
        assert_eq!(hash("Hello"), "4f9f2cab");
        let idx = Index::named_fixture(&["Existing", "Fresh", "Expired", "Future"]);
        let apps = idx.apps();
        let (dots, stored) = first_seen("", apps, 90);
        assert!(dots.is_empty());
        let mut days = stored.ok_or("missing first-seen baseline")?;
        for (i, d) in [(1, 88), (2, 87), (3, 91)] {
            days.push_str(&format!("|{}*{d}", hash(id(&apps[i]))))
        }
        assert_eq!(first_seen(&days, apps, 90).0, HashSet::from([1]));
        let idx = Index::named_fixture(&["Existing", "Fresh", "Expired", "Future", "New"]);
        let (dots, update) = first_seen(&days, idx.apps(), 91);
        assert!(dots.contains(&4) && !dots.contains(&1));
        assert!(update.is_some());
        Ok(())
    }
    #[test]
    fn owner_groups_take_precedence_and_do_not_duplicate() {
        let index = Index::named_fixture(&[
            "Suite One",
            "Suite Two",
            "Suite Three",
            "Suite Four",
            "Microsoft Word",
            "Excel",
            "Microsoft Three",
            "Microsoft Four",
        ]);
        let mut prefs = Options::new();
        prefs.insert(
            slot(24),
            "Pair|Fixture000!App|Fixture001!App|Fixture001!App".into(),
        );
        let lib = Library::build(&index, &HashSet::new(), &prefs);
        assert_eq!(lib.folders.len(), 2);
        assert_eq!(lib.members(FOLDER), [0, 1]);
        assert_eq!(lib.name(FOLDER + 1), Some("Office"));
        assert_eq!(
            lib.all(8, &HashSet::new()),
            [FOLDER, 2, 3, FOLDER + 1, 6, 7]
        );
    }
    #[test]
    fn an_open_folder_keeps_a_body_over_the_apps_behind_it() -> Result<()> {
        fn find(n: &Node, key: usize) -> Option<&Node> {
            (n.key() == Some(key))
                .then_some(n)
                .or_else(|| n.children().iter().find_map(|c| find(c, key)))
        }
        let ui = Ui::new_proof()?;
        glass_sys::tint::force_liquid(Some(100));
        let mut g = fixture(0)?;
        g.enter(FOLDER).ok_or("folder")?;
        let tree = g.tree(&ui, true)?;
        glass_sys::tint::force_liquid(None);
        let panel = find(&tree, 15).ok_or("panel")?;
        let glass_ui::Paint::Rect { argb, .. } = panel.paint() else {
            panic!("panel")
        };
        assert!(argb >> 24 >= 160, "names behind show through: {argb:x}");
        Ok(())
    }
    #[test]
    fn merge_remove_hide_restore_and_ungroup() -> Result<()> {
        let mut g = fixture(0)?;
        let mut prefs = Profile::default();
        assert_eq!(g.lib.name(FOLDER), Some("Office"));
        assert_eq!(g.lib.name(FOLDER + 1), Some("Design"));
        assert!(g.merge(2, 1, &mut prefs)?);
        assert_eq!(g.lib.members(FOLDER), [1, 2]);
        assert!(g.merge(3, FOLDER, &mut prefs)?);
        // The folder grows from the tapped icon's centre on the plate.
        let n = g
            .page_at(g.page)
            .iter()
            .position(|&i| i == FOLDER)
            .ok_or("folder")?;
        let [x, y, w, h] = g.geo.slot(n);
        let centre = [(24 + x + w / 2) as f32, (TOP + y + h / 2) as f32];
        assert_eq!(g.enter(FOLDER), Some(centre));
        g.context(TILE + 3, [100., 100.]);
        g.choose(row(&g, Command::Remove), &mut prefs)?;
        assert_eq!(g.lib.members(FOLDER), [1, 2]);
        g.context(TILE + FOLDER, [100., 100.]);
        g.choose(MENU + 1, &mut prefs)?;
        assert_eq!(value(&prefs.values, &slot(1)), "");
        assert!(g.items.contains(&1));
        g.context(TILE + 1, [100., 100.]);
        let labels: Vec<_> = g
            .lib
            .menu
            .as_ref()
            .ok_or("menu")?
            .rows
            .iter()
            .map(|c| c.label())
            .collect();
        assert_eq!(
            labels,
            [
                "Open",
                "Run as administrator",
                "Open file location",
                "Keep in Dock",
                "Create Desktop shortcut",
                "Properties",
                "Uninstall…",
                "Hide from Apps"
            ],
            "V1 AppMenu's rows"
        );
        g.choose(row(&g, Command::Hide), &mut prefs)?;
        assert!(!g.items.contains(&1));
        g.query = "Browser".encode_utf16().collect();
        g.filter();
        assert!(!g.items.contains(&1));
        g.context(BACK, [20., 20.]);
        g.choose(MENU, &mut prefs)?;
        assert_eq!(g.items, [1]);
        g.restore(1, &mut prefs)?;
        assert!(g.items.contains(&1));
        assert!(prefs.store.is_none());
        Ok(())
    }
    /// The menu row that runs `c`.
    fn row(g: &Grid, c: Command) -> usize {
        MENU + g
            .lib
            .menu
            .as_ref()
            .and_then(|m| m.rows.iter().position(|r| *r == c))
            .expect("menu row")
    }
    #[test]
    fn auto_folder_can_be_renamed_and_dissolved() -> Result<()> {
        let mut grid = fixture(0)?;
        let mut profile = Profile::default();
        assert!(grid.enter(FOLDER).is_some());
        let [x, y, w, h] = grid.folder_bounds();
        assert!(w < grid.geo.width() && h < grid.geo.height());
        for slot in 0..grid.items.len() {
            let [dx, dy, c, r] = grid.slot(slot);
            assert!(dx + 24 >= x && dy >= y && dx + 24 + c <= x + w && dy + r <= y + h);
        }
        grid.lib.rename = Some("Work".encode_utf16().collect());
        grid.finish_name(&mut profile)?;
        assert_eq!(grid.lib.name(FOLDER), Some("Work"));
        let members = grid.items.clone();
        grid.leave();
        grid.context(TILE + FOLDER, [40., 40.]);
        grid.choose(MENU + 1, &mut profile)?;
        assert!(members.iter().all(|i| !grid.lib.member.contains_key(i)));
        Ok(())
    }
    #[test]
    fn reclaim_fully_uninstalled_slots() -> Result<()> {
        let mut g = fixture(0)?;
        let mut prefs = Profile::default();
        for n in 1..=SLOTS {
            prefs
                .values
                .insert(slot(n), "External|Offline|Unavailable".into());
        }
        assert!(g.merge(2, 1, &mut prefs)?);
        assert_eq!(prefs.values.len(), SLOTS);
        Ok(())
    }
}
#[test]
fn regrouping_keeps_the_page() -> Result<()> {
    let mut g = fixture(0)?;
    g.page = 3;
    g.base = 2;
    g.group(&Options::new());
    assert_eq!((g.page, g.base), (3, 2), "a hide or a catalog refresh");
    g.page = 2;
    assert!(g.enter(FOLDER).is_none(), "no folder on page 3");
    g.page = 0;
    assert!(g.enter(FOLDER).is_some());
    g.group(&Options::new());
    assert_eq!(g.page, 0, "out of a folder: its parent page");
    Ok(())
}
#[test]
fn a_menu_row_lights_under_the_pointer_and_presses() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut g = fixture(0)?;
    g.context(TILE, [40., 40.]);
    let menu = g.lib.menu.as_mut().expect("menu");
    assert!(menu.light(Some(MENU + 1)) && menu.hover == Some(1));
    assert!(!menu.light(Some(MENU + 1)), "no new frame");
    assert!(menu.light(Some(BACK)) && menu.hover.is_none());
    let tree = g.tree(&ui, false)?;
    let targets: Vec<_> = g.regions().into_iter().map(|(k, _)| k).collect();
    let gaps = glass_ui::diagnostics::press_gaps(&ui, &tree, &targets, &[])?;
    assert_eq!(gaps, [BACK], "the engine presses every row");
    Ok(())
}
