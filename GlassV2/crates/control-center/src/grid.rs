//! The compact V1 tile grammar. Never persist rendered coordinates.
use Tile::*;
pub const DEFAULT: &str = "conn:s,focus:s,power:s,studio:w,captions:s,camera:s,presenter:w,display:w,sound:w,glass:w,buttons:w,media:w";
/// What the built-in layout held before a new tile could be told from a removed one. A default
/// tile not in this list is offered once to a saved layout that never named it ([`Grid::saved`]).
const FIRST: [Tile; 11] = [
    Connections,
    Focus,
    Power,
    Studio,
    Captions,
    Camera,
    Display,
    Sound,
    Glass,
    Buttons,
    Media,
];
pub const GRID: u32 = 340;
pub const GAP: u32 = 8;
pub const UNIT: u32 = 64;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    Connections,
    Focus,
    Power,
    Studio,
    Captions,
    Camera,
    Display,
    Sound,
    Glass,
    Buttons,
    Media,
    Night,
    Saver,
    Nearby,
    Battery,
    Airplane,
    Hotspot,
    Awake,
    Presenter,
}
pub const TILES: [Tile; 19] = [
    Connections,
    Focus,
    Power,
    Studio,
    Captions,
    Camera,
    Display,
    Sound,
    Glass,
    Buttons,
    Media,
    Night,
    Saver,
    Nearby,
    Battery,
    Airplane,
    Hotspot,
    Awake,
    Presenter,
];
impl Tile {
    pub fn key(self) -> &'static str {
        [
            "conn",
            "focus",
            "power",
            "studio",
            "captions",
            "camera",
            "display",
            "sound",
            "glass",
            "buttons",
            "media",
            "nightlight",
            "saver",
            "nearby",
            "battery",
            "airplane",
            "hotspot",
            "awake",
            "presenter",
        ][self as usize]
    }
    pub fn title(self) -> &'static str {
        [
            "Connections",
            "Focus",
            "Power Mode",
            "Studio Effects",
            "Live Captions",
            "Camera",
            "Display",
            "Sound",
            "Liquid Glass",
            "Quick actions",
            "Now Playing",
            "Night light",
            "Battery saver",
            "Nearby sharing",
            "Battery",
            "Airplane mode",
            "Mobile hotspot",
            "Keep awake",
            "Presenter",
        ][self as usize]
    }
    /// The Windows setting a small tile switches (V1 Toggles.cs).
    pub fn toggle(self) -> Option<glass_sys::controls::Toggle> {
        use glass_sys::controls::Toggle as T;
        Some(match self {
            Captions => T::Captions,
            Camera => T::Camera,
            Night => T::NightLight,
            Saver => T::Saver,
            Nearby => T::Nearby,
            Airplane => T::Airplane,
            Hotspot => T::Hotspot,
            Awake => T::Awake,
            _ => return None,
        })
    }
    pub fn resizable(self) -> bool {
        !matches!(self, Connections | Buttons | Media)
    }
    fn normalize(self, wide: bool) -> bool {
        match self {
            Connections => false,
            Buttons | Media => true,
            _ => wide,
        }
    }
    fn units(self) -> u32 {
        if self == Connections { 2 } else { 1 }
    }
}
#[derive(Clone, Copy)]
pub enum Edit {
    Move(isize),
    Resize,
    Remove,
    Add,
    Reset,
}
#[derive(Clone, PartialEq, Eq)]
pub struct Grid(Vec<(Tile, bool)>);
#[derive(Clone, Copy)]
pub struct Slot {
    pub tile: Tile,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}
impl Grid {
    pub fn parse(text: &str) -> Self {
        let mut items = Vec::new();
        for pair in text.split(',') {
            let (id, size) = pair.split_once(':').unwrap_or((pair, ""));
            if size.trim() != "off"
                && let Some(tile) = TILES.into_iter().find(|t| t.key() == id.trim())
                && !items.iter().any(|&(old, _)| old == tile)
            {
                items.push((tile, tile.normalize(size.trim() == "w")));
            }
        }
        if items.is_empty() {
            return Self::parse(DEFAULT);
        }
        Self(items)
    }
    /// The owner's saved layout, with each newer default tile it has never seen on a row of its
    /// own at its default place. One he removed is saved as "off" and stays away.
    pub fn saved(text: &str) -> Self {
        let mut grid = Self::parse(text);
        let default = Self::parse(DEFAULT).0;
        for (i, &(tile, wide)) in default.iter().enumerate() {
            let named = text
                .split(',')
                .any(|pair| pair.split(':').next().unwrap_or("").trim() == tile.key());
            if FIRST.contains(&tile) || named || grid.contains(tile) {
                continue;
            }
            let before = default[..i].iter().rev();
            let mut at = before
                .filter_map(|b| grid.0.iter().position(|p| p.0 == b.0))
                .next()
                .map_or(0, |p| p + 1);
            // Never between two half tiles that share a row.
            while grid.0.get(at).is_some_and(|p| !p.1) {
                at += 1;
            }
            grid.0.insert(at, (tile, wide));
        }
        grid
    }
    pub fn text(&self) -> String {
        let removed = Self::parse(DEFAULT).0.into_iter().map(|p| p.0);
        let removed = removed.filter(|t| !FIRST.contains(t) && !self.contains(*t));
        self.0
            .iter()
            .map(|(tile, wide)| format!("{}:{}", tile.key(), if *wide { "w" } else { "s" }))
            .chain(removed.map(|tile| format!("{}:off", tile.key())))
            .collect::<Vec<_>>()
            .join(",")
    }
    pub fn contains(&self, tile: Tile) -> bool {
        self.0.iter().any(|&(t, _)| t == tile)
    }
    pub fn tiles(&self) -> impl Iterator<Item = Tile> + '_ {
        self.0.iter().map(|p| p.0)
    }
    pub fn edit(&mut self, tile: Tile, change: Edit) {
        if matches!(change, Edit::Reset) {
            *self = Self::parse(DEFAULT);
            return;
        }
        let Some(i) = self.0.iter().position(|p| p.0 == tile) else {
            if matches!(change, Edit::Add) {
                self.0.push((tile, tile.normalize(false)))
            }
            return;
        };
        match change {
            Edit::Move(delta) => {
                let to = i.saturating_add_signed(delta).min(self.0.len() - 1);
                let item = self.0.remove(i);
                self.0.insert(to, item);
            }
            Edit::Resize => self.0[i].1 = tile.normalize(!self.0[i].1),
            Edit::Remove => {
                self.0.remove(i);
                if self.0.is_empty() {
                    *self = Self::parse(DEFAULT)
                }
            }
            _ => {}
        }
    }
    /// Read one row at a time. A tall connections tile lets the opposite column stack.
    pub fn pack(&self, media: bool) -> Vec<Slot> {
        let half = (GRID - GAP) / 2;
        let mut slots = Vec::new();
        let mut y = 0;
        let mut items = self
            .0
            .iter()
            .copied()
            .filter(|(t, _)| *t != Media || media)
            .peekable();
        while let Some((tile, wide)) = items.next() {
            if wide {
                slots.push(Slot {
                    tile,
                    x: 0,
                    y,
                    w: GRID,
                    h: UNIT,
                });
                y += UNIT + GAP;
                continue;
            }
            let next = items.next_if(|p| !p.1);
            let units = tile.units().max(next.map_or(0, |p| p.0.units()));
            let tall = units * UNIT + (units - 1) * GAP;

            for (side, item) in [Some(tile), next.map(|p| p.0)].into_iter().enumerate() {
                let Some(tile) = item else { break };
                let bottom = if tile.units() < units {
                    items.next_if(|p| !p.1 && p.0.units() == 1)
                } else {
                    None
                };
                let x = side as u32 * (half + GAP);
                slots.push(Slot {
                    tile,
                    x,
                    y,
                    w: half,
                    h: if bottom.is_some() { UNIT } else { tall },
                });
                if let Some((tile, _)) = bottom {
                    slots.push(Slot {
                        tile,
                        x,
                        y: y + UNIT + GAP,
                        w: half,
                        h: UNIT,
                    })
                }
            }
            y += tall + GAP;
        }
        slots
    }
}
#[test]
fn layout_parity() {
    let g = Grid::parse(DEFAULT);
    assert_eq!(g.text(), DEFAULT);
    let a = g.pack(true);
    assert_eq!(a.len(), 12);
    assert_eq!((a[0].x, a[0].w, a[0].h), (0, 166, 136));
    assert_eq!((a[1].x, a[2].y, a[3].y), (174, 72, 144));
    assert_eq!(
        Grid::parse("unknown,conn:w,conn:s,buttons:s,media:s").text(),
        "conn:s,buttons:w,media:w,presenter:off"
    );
    assert_eq!(Grid::parse("").text(), DEFAULT);
    assert_eq!(Grid::parse("focus:s,conn:s,power:s").pack(true)[1].y, 72);
}
#[test]
fn a_new_default_tile_is_offered_once_to_a_saved_layout() {
    let old = "conn:s,focus:s,power:s,studio:w,captions:s,camera:s,saver:s,nearby:s,display:w";
    let mut g = Grid::saved(old);
    assert_eq!(
        g.text(),
        old.replace("display:w", "presenter:w,display:w"),
        "on a row of its own, the rest untouched"
    );
    assert!(Grid::saved(&g.text()) == g);
    g.edit(Presenter, Edit::Remove);
    let again = Grid::saved(&g.text());
    assert!(!again.contains(Presenter) && again == g, "removed for good");
    g.edit(Presenter, Edit::Add);
    assert!(Grid::saved(&g.text()) == g && g.contains(Presenter));
    // Older default tiles that are missing were removed by the owner.
    let few = Grid::saved("sound:w");
    assert_eq!(few.text(), "presenter:w,sound:w");
    assert_eq!(Grid::saved("").text(), DEFAULT);
}
#[test]
fn edit_roundtrip() {
    let mut g = Grid::parse("display:w");
    g.edit(Display, Edit::Remove);
    assert_eq!(g.text(), DEFAULT);
    g.edit(Studio, Edit::Resize);
    g.edit(Studio, Edit::Move(-3));
    g.edit(Battery, Edit::Add);
    g.edit(Battery, Edit::Add);
    g.edit(Connections, Edit::Resize);
    assert!(g.text().starts_with("studio:s,conn:s"));
    assert!(g.text().ends_with("battery:s"));
    assert!(Grid::parse(&g.text()) == g);
    for tile in TILES {
        g.edit(tile, Edit::Add);
        g.edit(tile, Edit::Move(-1));
        g.edit(tile, Edit::Resize);
        let slots = g.pack(true);
        for (i, a) in slots.iter().enumerate() {
            assert!(a.x + a.w <= GRID);
            for b in slots.iter().skip(i + 1) {
                assert!(
                    a.x + a.w + GAP <= b.x
                        || b.x + b.w + GAP <= a.x
                        || a.y + a.h + GAP <= b.y
                        || b.y + b.h + GAP <= a.y
                );
            }
        }
    }
    g.edit(Studio, Edit::Reset);
    assert_eq!(g.text(), DEFAULT);
}
