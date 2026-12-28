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
    /// Opens the island's camera mirror.
    Mirror,
    Prompter,
}
pub const TILES: [Tile; 21] = [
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
    Mirror,
    Prompter,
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
            "mirror",
            "teleprompter",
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
            "Mirror",
            "Teleprompter",
        ][self as usize]
    }
    /// Its name under a tray icon in Edit.
    pub(crate) fn short(self) -> &'static str {
        match self {
            Power => "Power",
            Studio => "Studio",
            Captions => "Captions",
            Glass => "Glass",
            Buttons => "Quick",
            Media => "Music",
            Saver => "Saver",
            Nearby => "Nearby",
            Airplane => "Airplane",
            Hotspot => "Hotspot",
            Awake => "Awake",
            Prompter => "Prompter",
            _ => self.title(),
        }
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
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
    pub(crate) fn place(&self, tile: Tile) -> Option<usize> {
        self.0.iter().position(|p| p.0 == tile)
    }
    /// The layout without `tile`.
    pub(crate) fn without(&self, tile: Tile) -> Self {
        Self(self.0.iter().copied().filter(|p| p.0 != tile).collect())
    }
    /// The layout with `tile` at place `at` of the others; a tile that is there keeps its width.
    /// Round a half tile the other halves keep their columns where they can: they change order
    /// up to the next wide tile instead of all flipping sides.
    pub fn with(&self, tile: Tile, at: usize) -> Self {
        let wide = self.place(tile).map(|i| self.0[i].1);
        let mut grid = self.without(tile);
        let item = (tile, wide.unwrap_or_else(|| tile.normalize(false)));
        let at = at.min(grid.0.len());
        grid.0.insert(at, item);
        if item.1 {
            return grid;
        }
        let home = self.pack(true);
        for i in (0..grid.0.len()).filter(|&i| i != at) {
            let mut run = grid.0[i..].iter().take_while(|p| !p.1 && p.0 != tile);
            let fits = |p: &(Tile, bool)| {
                let list = grid.0[..i].iter().chain([p]).copied().collect();
                let column = |slots: &[Slot]| slots.iter().find(|s| s.tile == p.0).map(|s| s.x);
                column(&Self(list).pack(true)) == column(&home)
            };
            if let Some(j) = run.position(fits) {
                grid.0[i..=i + j].rotate_right(1);
            }
        }
        grid
    }
    /// The size of a tile that is not on the grid yet.
    pub(crate) fn fresh_size(tile: Tile) -> [u32; 2] {
        Self(vec![])
            .with(tile, 0)
            .pack(true)
            .first()
            .map_or([GRID, UNIT], |s| [s.w, s.h])
    }
    /// Where `tile` lands when its middle is at `centre` (from the grid's corner): the place
    /// whose slot is nearest. `now` stays until another is 8 DIP nearer, so it never flickers.
    /// A wide tile has the same slot at several places: the one where the fewest others change
    /// column, so none flies across the words of another.
    pub fn landing(&self, tile: Tile, centre: [f32; 2], now: Option<usize>) -> usize {
        let calm = self.without(tile).pack(true);
        let look = |at: usize| {
            let slots = self.with(tile, at).pack(true);
            let slot = slots.iter().find(|s| s.tile == tile);
            let far = slot.map_or(f32::MAX, |s| {
                let x = s.x as f32 + s.w as f32 / 2. - centre[0];
                let y = s.y as f32 + s.h as f32 / 2. - centre[1];
                x.hypot(y)
            });
            let crossed = |s: &&Slot| calm.iter().any(|c| c.tile == s.tile && c.x != s.x);
            (far, slots.iter().filter(crossed).count())
        };
        let places = 0..self.without(tile).0.len() + 1;
        let best = (places.map(|at| (at, look(at))))
            .min_by(|(_, a), (_, b)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let (best, near) = best.map_or((0, 0.), |(at, look)| (at, look.0));
        now.filter(|&at| look(at).0 < near + 8.).unwrap_or(best)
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
#[cfg(test)]
fn no_overlap(slots: &[Slot]) {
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
#[test]
fn every_place_can_be_reached_and_nothing_overlaps() {
    let g = Grid::parse(DEFAULT);
    for tile in TILES {
        for at in 0..=g.without(tile).len() {
            let slot = |g: &Grid| {
                let s = *g.pack(true).iter().find(|s| s.tile == tile).expect("slot");
                (s.x, s.y, s.w, s.h)
            };
            let want = slot(&g.with(tile, at));
            let centre = [want.0 + want.2 / 2, want.1 + want.3 / 2].map(|v| v as f32);
            let landed = g.with(tile, g.landing(tile, centre, None));
            assert_eq!(slot(&landed), want, "{tile:?} {at}");
            no_overlap(&landed.pack(true));
        }
    }
    let wide = Grid::parse("studio:w,focus:s").with(Studio, 1);
    assert!(wide.text().starts_with("focus:s,studio:w"), "its own width");
    assert_eq!(Grid::fresh_size(Connections), [166, 136]);
    assert_eq!(Grid::fresh_size(Media), [GRID, UNIT]);
}
#[test]
fn a_small_move_keeps_the_slot() {
    let g = Grid::parse("sound:w,display:w,studio:w");
    // Half way between the first two slots, then a little on.
    let at = |y: f32, now| g.landing(Sound, [170., y], now);
    assert_eq!(at(32. + 36. + 3., Some(0)), 0, "6 DIP nearer the next");
    assert_eq!(at(32. + 36. + 5., Some(0)), 1, "10 DIP nearer");
    assert_eq!(at(32. + 36. - 3., Some(1)), 1);
}
#[test]
fn a_wide_tile_passes_without_mixing_the_columns() {
    let g = Grid::parse(DEFAULT);
    let column = |g: &Grid| -> Vec<_> {
        let slots = g.pack(true).into_iter().filter(|s| s.tile != Studio);
        slots.map(|s| (s.tile, s.x)).collect()
    };
    let calm = column(&g.without(Studio));
    for (y, now, want) in [(176., None, 3), (248., Some(3), 5)] {
        let at = g.landing(Studio, [170., y], now);
        assert_eq!(at, want);
        let placed = column(&g.with(Studio, at));
        assert!(calm.iter().all(|t| placed.contains(t)), "{want}");
    }
}
/// B94: Mirror from the tray over the halves: at most one of them changes column.
#[test]
fn a_half_tile_passes_without_flipping_the_columns() {
    let many = "conn:s,focus:s,power:s,captions:s,camera:s,nightlight:s,saver:s,studio:w,sound:w,\
                awake:s,airplane:s,hotspot:s";
    for text in [DEFAULT, many] {
        let g = Grid::parse(text);
        let home = g.pack(true);
        let crossed = |tile, at| {
            let slots = g.with(tile, at).pack(true);
            let moved = |h: &&Slot| slots.iter().any(|s| s.tile == h.tile && s.x != h.x);
            home.iter().filter(|h| h.tile != tile).filter(moved).count()
        };
        for at in 0..=g.len() {
            assert!(crossed(Mirror, at) <= 1, "Mirror at {at} of {text}");
        }
        if text == DEFAULT {
            assert_eq!([crossed(Mirror, 0), crossed(Mirror, 4)], [0, 0]);
        }
        // One of the grid's own too, also over the rows it leaves behind it.
        for at in 0..g.len() {
            assert!(crossed(Focus, at) <= 1, "Focus at {at} of {text}");
        }
        for (i, tile) in g.tiles().enumerate() {
            assert!(g.with(tile, i) == g, "{tile:?} on its own place");
        }
    }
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
        no_overlap(&g.pack(true));
    }
    g.edit(Studio, Edit::Reset);
    assert_eq!(g.text(), DEFAULT);
}
