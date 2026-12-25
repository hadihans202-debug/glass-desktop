//! Read V1 defaults in memory. Only explicit V2 preferences are saved.
use crate::{Settings, parse};
use glass_sys::desktop::dock::{AppWindow, Group, Identity};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
};

#[derive(Clone, Copy, Hash, Eq, PartialEq, Debug)]
pub enum Fixed {
    Apps,
    Mission,
    Games,
    Downloads,
    Control,
    Trash,
}
use Fixed::*;
pub const FIXED: [Fixed; 6] = [Apps, Mission, Games, Downloads, Control, Trash];
impl Fixed {
    pub fn key(self) -> &'static str {
        match self {
            Apps => "dock_fixed_apps",
            Mission => "dock_fixed_mission",
            Games => "dock_fixed_games",
            Downloads => "dock_fixed_downloads",
            Control => "dock_fixed_control",
            Trash => "dock_fixed_trash",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Bottom,
    Left,
    Right,
}
#[derive(Clone, Hash, PartialEq, Eq)]
pub enum Key {
    Fixed(Fixed),
    App(Identity),
    Folder(String),
}
#[derive(Clone)]
pub struct Item {
    pub key: Key,
    pub pinned: bool,
    pub windows: Vec<AppWindow>,
}
impl Item {
    pub fn running(&self) -> bool {
        self.windows.iter().any(|w| !w.tucked)
    }
}
pub struct Model {
    pins: Vec<Key>,
    fixed: HashSet<Fixed>,
    order: Vec<Identity>,
    pub edge: Edge,
    pub size: u32,
    pub magnify: bool,
    /// An app that opens a dragged file lights up and takes it.
    pub file_drop: bool,
    pub games: Vec<String>,
    pub motion: HashMap<String, String>,
    pub by_date: bool,
    pub wash: u32,
    pub frosted: bool,
}
fn pin(id: &str) -> Key {
    let id = id.replace('/', "\\").to_lowercase();
    if id.contains('\\') || id.contains('/') {
        if id.ends_with(".exe") {
            Key::App(Identity::Exe(id))
        } else {
            Key::Folder(id)
        }
    } else {
        Key::App(Identity::App(id))
    }
}
impl Model {
    pub fn load(settings: &Settings, v1: Option<&Path>) -> io::Result<Self> {
        let defaults = v1
            .map(fs::read_to_string)
            .transpose()?
            .map(|v| parse(&v))
            .unwrap_or_default();
        let get = |k: &str| {
            settings
                .get(k)
                .or_else(|| defaults.get(k).map(String::as_str))
        };
        let enabled = |key: &str| !matches!(get(key), Some("0" | "false" | "off"));
        let mut pins = Vec::new();
        let mut seen = HashSet::new();
        for id in get("dock_pins")
            .unwrap_or("Microsoft.Windows.Explorer")
            .split('|')
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            let key = if id == "::apps" {
                Key::Fixed(Apps)
            } else {
                pin(id)
            };
            if seen.insert(key.clone()) {
                pins.push(key)
            }
        }
        if !seen.contains(&Key::Fixed(Apps)) {
            let explorer = pin("Microsoft.Windows.Explorer");
            let pos = pins
                .iter()
                .position(|p| *p == explorer)
                .map_or(0, |v| v + 1);
            pins.insert(pos, Key::Fixed(Apps));
        }
        Ok(Self {
            pins,
            fixed: FIXED.into_iter().filter(|k| enabled(k.key())).collect(),
            order: Vec::new(),
            size: get("dock_size")
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(48)
                .clamp(36, 72),
            edge: match get("dock_position") {
                Some("left") => Edge::Left,
                Some("right") => Edge::Right,
                _ => Edge::Bottom,
            },
            magnify: enabled("magnify"),
            file_drop: enabled("dock_file_drop"),
            games: crate::decode(get("games_manual").unwrap_or_default(), 3)
                .into_iter()
                .filter_map(|row| row.into_iter().next())
                .collect(),
            motion: [
                "anim",
                "anim_layout",
                "anim_layout_speed",
                "anim_layout_style",
                "anim_dock_magnify",
                "anim_dock_launch",
                "anim_dock_squash",
                "anim_minimize",
                "anim_minimize_dive",
                "anim_bell",
                "anim_download",
                "anim_dock_progress",
                "anim_trash",
                "anim_glass_colour",
                "anim_glass_colour_speed",
                "reduce_motion",
                "anim_follow_windows",
                "anim_battery_simple",
            ]
            .into_iter()
            .filter_map(|key| get(key).map(|value| (key.to_owned(), value.to_owned())))
            .collect(),
            wash: crate::glass_color(get("glass_colour").unwrap_or_default()),
            frosted: get("glass_material") == Some("frosted"),
            by_date: get("stack_sort").unwrap_or("date") == "date",
        })
    }
    /// Pinned keys in Dock order (Mission and Games ride after Apps when shown).
    pub fn pins(&self) -> &[Key] {
        &self.pins
    }
    /// Drag-to-reorder: move a pinned `key` to `index` in `pins()` (clamped) and save.
    pub fn move_pin(&mut self, settings: &mut Settings, key: &Key, index: usize) -> io::Result<()> {
        let from = self
            .pins
            .iter()
            .position(|k| k == key)
            .ok_or(io::ErrorKind::NotFound)?;
        let key = self.pins.remove(from);
        self.pins.insert(index.min(self.pins.len()), key);
        self.save_pins(settings)
    }
    /// Keep an open app in the Dock: pin `key` at `index` in `pins()` (clamped) and save.
    /// Already pinned: it moves there. The other open apps keep their order.
    pub fn pin(&mut self, settings: &mut Settings, key: Key, index: usize) -> io::Result<()> {
        if !matches!(key, Key::App(_) | Key::Folder(_)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.pins.retain(|k| *k != key);
        if let Key::App(id) = &key {
            self.order.retain(|k| k != id);
        }
        self.pins.insert(index.min(self.pins.len()), key);
        self.save_pins(settings)
    }
    /// Dragged off the Dock: `key` is no longer kept there (an open app stays among the
    /// open ones, after them). Saves; the other open apps keep their order.
    pub fn unpin(&mut self, settings: &mut Settings, key: &Key) -> io::Result<()> {
        if matches!(key, Key::Fixed(_)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let from = self
            .pins
            .iter()
            .position(|k| k == key)
            .ok_or(io::ErrorKind::NotFound)?;
        self.pins.remove(from);
        self.save_pins(settings)
    }
    fn save_pins(&self, settings: &mut Settings) -> io::Result<()> {
        let saved = self
            .pins
            .iter()
            .map(|k| match k {
                Key::Fixed(_) => "::apps",
                Key::App(Identity::App(id) | Identity::Exe(id)) | Key::Folder(id) => id,
            })
            .collect::<Vec<_>>()
            .join("|");
        settings.set("dock_pins", &saved)
    }
    pub fn enabled(&self, k: Fixed) -> bool {
        self.fixed.contains(&k)
    }
    pub fn set_fixed(&mut self, settings: &mut Settings, k: Fixed, show: bool) -> io::Result<()> {
        settings.set(k.key(), if show { "1" } else { "0" })?;
        if show {
            self.fixed.insert(k);
        } else {
            self.fixed.remove(&k);
        }
        Ok(())
    }
    /// Preserve unpinned order across foreground changes. A profile pin takes
    /// precedence over an executable pin. Never merge two distinct profiles.
    pub fn reconcile(&mut self, groups: Vec<Group>) -> Vec<Item> {
        let mut windows = HashMap::<Identity, Vec<AppWindow>>::new();
        let mut active = Vec::new();
        let mut result = Vec::new();
        let mut pins = self.pins.clone();
        // Prefer an exact executable group, otherwise the same profile wins
        // regardless of foreground order. Explicit profile pins always win first.
        let mut aliases = HashMap::<Identity, (bool, String)>::new();
        for group in &groups {
            let Some(w) = group.windows.first() else {
                continue;
            };
            let exe = Identity::Exe(w.path.to_lowercase());
            if !pins.contains(&Key::App(exe.clone())) {
                continue;
            }
            let rank = match &group.identity {
                Identity::Exe(_) => (false, String::new()),
                Identity::App(id) if !pins.contains(&Key::App(group.identity.clone())) => {
                    (true, id.clone())
                }
                _ => continue,
            };
            aliases
                .entry(exe)
                .and_modify(|r| {
                    if rank < *r {
                        r.clone_from(&rank)
                    }
                })
                .or_insert(rank);
        }
        for group in groups {
            let mut id = group.identity;
            if let Identity::App(name) = &id
                && let Some(w) = group.windows.first()
            {
                let exe = Identity::Exe(w.path.to_lowercase());
                if aliases
                    .get(&exe)
                    .is_some_and(|(profile, target)| *profile && target == name)
                {
                    id = exe;
                }
            }
            if !pins.contains(&Key::App(id.clone())) && group.windows.iter().any(|w| !w.tucked) {
                active.push(id.clone());
            }
            windows.entry(id).or_default().extend(group.windows);
        }
        self.order.retain(|k| active.contains(k));
        for k in active {
            if !self.order.contains(&k) {
                self.order.push(k)
            }
        }
        if let Some(i) = pins.iter().position(|k| *k == Key::Fixed(Apps)) {
            pins.splice(i + 1..i + 1, [Key::Fixed(Mission), Key::Fixed(Games)]);
        }
        let pinned = pins.len();
        pins.extend(self.order.iter().cloned().map(Key::App));
        pins.extend([Downloads, Control, Trash].map(Key::Fixed));
        for (i, key) in pins.into_iter().enumerate() {
            if let Key::Fixed(k) = key
                && !self.enabled(k)
            {
                continue;
            }
            let members = if let Key::App(id) = &key {
                windows.remove(id).unwrap_or_default()
            } else {
                vec![]
            };
            result.push(Item {
                pinned: i < pinned || matches!(key, Key::Fixed(_)),
                windows: members,
                key,
            })
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn group(id: &str, tucked: bool) -> Group {
        let w = AppWindow {
            id: 1,
            pid: 2,
            path: r"C:\Test\sample.exe".into(),
            aumid: Some(id.into()),
            minimized: true,
            tucked,
            foreground: false,
        };
        Group {
            identity: w.identity(),
            windows: vec![w],
        }
    }
    #[test]
    fn switches_and_order() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "glass-dock-model-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let mut settings = Settings::open(&dir, None)?;
        let src = dir.join("fixture");
        let body = "dock_pins=A|::apps|a|C:\\Test\\Folder|B\nglass_colour=rose\nglass_material=frosted\ndock_size=88\ndock_position=right\nmagnify=0\ndock_fixed_games=0\nreduce_motion=1\n";
        fs::write(&src, body)?;
        let mut m = Model::load(&settings, Some(&src))?;
        assert!(m.frosted && m.wash == 0xf05a96);
        assert_eq!(m.motion.get("reduce_motion").map(String::as_str), Some("1"));
        assert!(m.edge == Edge::Right && !m.magnify && m.size == 72 && !m.enabled(Games));
        for mask in 0..64 {
            for (i, k) in FIXED.into_iter().enumerate() {
                let show = mask & (1 << i) != 0;
                if show != m.enabled(k) {
                    m.set_fixed(&mut settings, k, show)?;
                }
            }
            m = Model::load(&Settings::open(&dir, None)?, Some(&src))?;
            let items = m.reconcile(vec![
                group("b", true),
                group("C", false),
                group("d", true),
                group("a", false),
            ]);
            let expected = [
                pin("a"),
                Key::Fixed(Apps),
                Key::Fixed(Mission),
                Key::Fixed(Games),
                pin(r"C:\Test\Folder"),
                pin("b"),
                pin("c"),
                Key::Fixed(Downloads),
                Key::Fixed(Control),
                Key::Fixed(Trash),
            ];
            let visible = expected.iter().filter(|k| match k {
                Key::Fixed(f) => {
                    mask & (1 << FIXED.iter().position(|x| x == f).expect("fixed")) != 0
                }
                _ => true,
            });
            assert!(items.iter().map(|v| &v.key).eq(visible));
            assert!(items[0].running() && items[0].windows[0].minimized);
            assert!(
                items
                    .iter()
                    .any(|v| v.key == pin("b") && !v.running() && v.windows[0].tucked)
            );
        }
        m.pins = vec![pin(r"C:\Test\sample.exe")];
        for groups in [
            vec![group("a", false), group("b", false)],
            vec![group("b", false), group("a", false)],
        ] {
            let items = m.reconcile(groups);
            assert_eq!(items[0].windows[0].aumid.as_deref(), Some("a"));
            assert!(items[1].key == pin("b"));
        }
        assert_eq!(fs::read_to_string(&src)?, body);
        assert!(settings.get("dock_pins").is_none());
        let keys = |items: Vec<Item>| items.into_iter().map(|v| v.key).collect::<Vec<_>>();
        assert!(
            keys(m.reconcile(vec![group("c", false), group("d", false)]))
                == keys(m.reconcile(vec![group("d", false), group("c", false)]))
        );
        // Drag-to-reorder saves the new order; a reload keeps it.
        let mut m = Model::load(&settings, Some(&src))?;
        m.move_pin(&mut settings, &pin(r"C:\Test\Folder"), 0)?;
        m.move_pin(&mut settings, &pin("b"), 99)?;
        assert!(m.move_pin(&mut settings, &pin("zz"), 0).is_err());
        let order = [pin(r"C:\Test\Folder"), pin("a"), Key::Fixed(Apps), pin("b")];
        assert!(m.pins() == order);
        assert!(Model::load(&settings, Some(&src))?.pins() == order);
        // Pin an open app among the pins, then drag it off again: saved each time, and
        // the other open apps keep their order (no reload restarts it).
        let open = |m: &mut Model| {
            let items = m.reconcile(vec![
                group("c", false),
                group("d", false),
                group("e", false),
            ]);
            let (pinned, open): (Vec<Item>, Vec<Item>) = items
                .into_iter()
                .filter(|v| !matches!(v.key, Key::Fixed(_)))
                .partition(|v| v.pinned);
            (keys(pinned), keys(open))
        };
        assert!(open(&mut m).1 == [pin("c"), pin("d"), pin("e")]);
        m.pin(&mut settings, pin("d"), 1)?;
        let (pinned, rest) = open(&mut m);
        assert!(pinned[..2] == [pin(r"C:\Test\Folder"), pin("d")] && rest == [pin("c"), pin("e")]);
        assert!(Model::load(&settings, Some(&src))?.pins()[1] == pin("d"));
        m.unpin(&mut settings, &pin("d"))?;
        assert!(open(&mut m).1 == [pin("c"), pin("e"), pin("d")]);
        assert!(Model::load(&settings, Some(&src))?.pins() == order);
        assert!(m.unpin(&mut settings, &Key::Fixed(Apps)).is_err());
        assert!(m.unpin(&mut settings, &pin("zz")).is_err());
        assert!(m.pin(&mut settings, Key::Fixed(Trash), 0).is_err());
        for path in [
            src,
            dir.join("glass-v2-settings.txt"),
            dir.join("glass-v2-settings.lock"),
        ] {
            fs::remove_file(path)?;
        }
        fs::remove_dir(dir)
    }
}
