//! Retained trees for the Games window, its sheets and the learn-from-play prompt.
//! 8-pt grid, one type scale (26 / 17 / 13 / 12 / 11), the bar's glass and tint table.
use crate::{
    art::Bitmap,
    model::{CAPS, Filter, LIDS, Profile, Side, Sort, Title, ago, duration, lid_name},
    moments::Moment,
};
use glass_ui::{Appear, Material, Node, Paint, Ui};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Parts = Vec<(u32, u32, Node)>;
/// A tree and its input targets.
pub type Built = (Node, Vec<usize>);

pub const W: u32 = 1048;
pub const H: u32 = 712;
pub const COVER: [u32; 2] = [144, 216];
pub const RADIUS: f32 = 24.;
pub const COLS: usize = 6;
const GAP: u32 = 24;
pub const ROW: u32 = 284;
/// Viewport top inside the window; cards scroll under the header edge.
pub const TOP: u32 = 112;
/// The grid's visible height.
pub const VIEW_H: u32 = H - TOP;

pub const ROOT: usize = 1;
pub const CLOSE: usize = 2;
/// The big banner: a right click only.
pub const BANNER: usize = 30;
pub const ADD: usize = 4;
pub const GEAR: usize = 5;
pub const SORT: usize = 6; // 6..=8
pub const CHIP: usize = 10; // 10..=12
pub const LAYOUT: usize = 15;
pub const LIST_ROW: u32 = 60;
pub const PIN: usize = S + 70;
pub const EMPTY_ADD: usize = 16;
/// "Continue playing" pills, 24..=26 (27: its label).
/// The "Recently played" label is `RECENT + 3`.
pub const RECENT: usize = 24;
/// A "Recently played" pill. Its id comes from the game, not the place, so a rescan that
/// adds or reorders pills never turns one game's layer into another's in flight.
pub const PILL: usize = 1 << 36;
pub fn pill(game: &str) -> usize {
    PILL + (hash(game) & 0xffff_ffff) as usize
}
fn hash(game: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    game.hash(&mut h);
    h.finish()
}
pub const HERO_PLAY: usize = 36;
pub const HERO_PLAN: usize = 37;
pub const HERO_W: u32 = W - 64;
pub const HERO_H: u32 = 196;
const HERO_GAP: u32 = 20;
/// A banner chooser tile: the banner's own shape.
pub const BANNER_TILE: (u32, u32) = (328, 66);
pub const VIEW: usize = 20;
pub const ROWS: usize = 21;
/// Cards have their own id range, far above every control and sheet id (each card uses 16).
pub const CARD: usize = 1 << 32;
pub const STRIDE: usize = 16;
pub const LIFT: usize = 1;
pub const SHADE: usize = 11;
pub const PLAY: usize = 6;
pub const SCRIM: usize = 40_000;
pub const PANEL: usize = 40_001;
/// Everything under a sheet: it steps back as one layer (the glass plate stays).
pub const PAGE: usize = 28;
/// On the page, not targets, and still no empty space: the search field, a problem's words,
/// the sort switch's rim and the places of games that are still loading.
pub const SOLID: [usize; 10] = [
    40,
    22,
    SORT | DECOR | 1 << 38,
    SOON,
    SOON + 1,
    SOON + 2,
    SOON + 3,
    SOON + 4,
    SOON + 5,
    SOON + 6,
];
/// The cover in flight; every flight takes the other one of two ids (`FLY`, `FLY + 1`).
pub const FLY: usize = 40_002;
/// The two layers that take turns showing a game's colour, behind the page.
pub const WASH: usize = 40_004; // ..+1
/// The pictures in a game's "From this game" row.
pub const MOMENT: usize = S + 180; // ..+5
pub const MOMENT_SIZE: [u32; 2] = [66, 44];
/// The pictures' top in that row: 8 below its title.
const MOMENT_TOP: u32 = 24;
/// The empty place a flying cover fills in a game's sheet.
pub const SHEET_COVER: usize = S + 120;
/// The places of the banner and the first covers while the library is not known.
pub const SOON: usize = 50; // ..=56
/// "Clear" under a search that found nothing.
pub const CLEAR: usize = 3;
pub const S: usize = 40_010;
pub const CANCEL: usize = S;
pub const OK: usize = S + 1;
pub const RESET: usize = S + 2;
pub const CHOOSE_FILE: usize = S + 3;
pub const CHOOSE_COVER: usize = S + 4;
pub const PLAY_NOW: usize = S + 5;
pub const CHOOSE_BANNER: usize = S + 6;
pub const OPTION: usize = S + 10; // ..+8
pub const FIELD: usize = S + 20; // ..+2
pub const SET_SORT: usize = S + 30; // ..+2
pub const SHOW_HIDDEN: usize = S + 33;
pub const LEARN: usize = S + 34;
pub const RESCAN: usize = S + 35;
pub const ADD_FOLDER: usize = S + 36;
pub const KEY_FIELD: usize = S + 37;
pub const KEY_SAVE: usize = S + 38;
pub const RESET_TIME: usize = S + 39;
/// Folder rows: Remove buttons and names, one each, in their own range (any number of folders).
pub const FOLDER: usize = 1 << 31;
const FOLDER_NAME: usize = FOLDER + (1 << 16);
/// The folder list scrolls past three rows.
pub const FOLDER_VIEW: usize = S + 140;
pub const FOLDER_ROWS: usize = S + 141;
/// Its soft edge (DIP).
pub const FOLDER_FADE: f32 = 16.;
pub const FORGET: usize = S + 50;
pub const FAV: usize = S + 60;
pub const HIDE: usize = S + 61;
pub const ARGS: usize = S + 62;
/// "Change" beside "When you play", and that sheet's own controls.
pub const CHANGE: usize = S + 200;
/// "Done" on that second page: an id of its own, or the pages hand one button over and the new
/// page waits for it.
pub const PLAN_OK: usize = S + 208;
/// On the Play button while the game's mode and GPU change.
const GETTING: &str = "Getting ready\u{2026}";
pub const SAME: usize = S + 201;
pub const ON: usize = S + 202; // plugged in, on battery: ..+1
/// A profile's values: each of the two sides has its own ids, so one set fades into the other.
const VALUES: usize = S + 300;
const PER_SIDE: usize = 100;
pub const VALUES_END: usize = VALUES + 2 * PER_SIDE;
/// Where the five rows start in a side's ids; a row's first choice is always "Leave".
const ROW_AT: [usize; 5] = [0, 10, 20, 30, 40];
/// What a click on a profile's value picks: the side, the row (mode, cap, rate, GPU, lid
/// light) and the choice in it.
pub fn picked(id: usize) -> Option<(usize, usize, usize)> {
    let at = id.checked_sub(VALUES).filter(|a| *a < 2 * PER_SIDE)?;
    let (side, at) = (at / PER_SIDE, at % PER_SIDE);
    let row = ROW_AT.iter().rposition(|r| *r <= at)?;
    Some((side, row, at - ROW_AT[row]))
}
fn value(side: usize, row: usize) -> usize {
    VALUES + side * PER_SIDE + ROW_AT[row]
}
/// The first id of every segmented control.
pub fn segments() -> impl Iterator<Item = usize> {
    let values = (0..2).flat_map(|side| (0..4).map(move |row| value(side, row)));
    [SORT, SET_SORT, ON].into_iter().chain(values)
}
/// The glass drop under the chosen option of the segmented control `base`.
pub fn drop_of(base: usize) -> usize {
    base | DECOR | 1 << 39
}
/// The words of its option `i`.
pub fn word_of(base: usize, i: usize) -> usize {
    (base + i) | DECOR
}
/// The plate that lights under the option `id` of a segmented control: under the drop, so the
/// drop and the words stay clean. `None`: no such option. Bit 37 is also on covers' pictures
/// (ids from `CARD` up) and on a picture chooser's second outline (`OPTION`..+8): never on an
/// option's id.
pub fn hover_plate(id: usize) -> Option<usize> {
    let option = (SORT..SORT + 3).contains(&id)
        || (SET_SORT..SET_SORT + 3).contains(&id)
        || (ON..ON + 2).contains(&id)
        // The fifth row, lid light, is made of chips.
        || picked(id).is_some_and(|(_, row, _)| row < 4);
    option.then_some(id | DECOR | 1 << 37)
}
/// The option its drop stands on in `tree`.
pub fn chosen(tree: &Node, base: usize) -> Option<usize> {
    let [x, _, w, _] = tree.rect_of(drop_of(base))?;
    let [left, ..] = tree.rect_of(base | DECOR | 1 << 38)?;
    Some(((x - left - 3) / w) as usize)
}
pub const REMOVE: usize = S + 69;
pub const EDIT: usize = S + 71;
pub const OPEN_FOLDER: usize = S + 72;
const DECOR: usize = 1 << 40;
/// A game's card, from the game and not its place: a search or another order moves the cover it
/// has instead of turning one game's card into another's.
pub fn card(game: &str) -> usize {
    CARD + STRIDE * (hash(game) & 0x7fff_ffff) as usize
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub light: bool,
    pub tone: u32,
    pub wash: u32,
    pub frosted: bool,
    pub ink: u32,
    pub muted: u32,
    pub faint: u32,
    pub control: u32,
    pub selected: u32,
    pub accent: u32,
    pub sheet: u32,
    pub group: u32,
    pub field: u32,
    pub scrim: u32,
    pub danger: u32,
}
/// A card or field on the window's glass: thinner as the glass clears.
pub fn thin(argb: u32) -> u32 {
    glass_ui::inner(argb, (glass_ui::optical_mix() * 100.).round() as u8)
}
/// A dialog or menu laid over the window's own text: thinner too, but it keeps a body.
fn modal(argb: u32) -> u32 {
    argb & 0xffffff | (thin(argb) >> 24).max(160) << 24
}
impl Theme {
    /// `tone` is the wallpaper's average colour (Review 12: bright wallpaper, light glass, dark ink).
    pub fn new(tone: u32, wash: u32, frosted: bool) -> Self {
        let light = glass_core::luminance(tone) > 0.32;
        if light {
            Self {
                light,
                tone,
                wash,
                frosted,
                ink: 0xff1b1d24,
                muted: 0xff2b303b,
                faint: 0x1c18203a,
                control: 0x1a1c2a44,
                selected: 0xf2ffffff,
                accent: 0xff0a6cd8,
                sheet: modal(0xf5f6f7fa),
                group: thin(0xb0ffffff),
                field: thin(0xd9ffffff),
                scrim: 0x40101828,
                danger: 0xffcf2232,
            }
        } else {
            Self {
                light,
                tone,
                wash,
                frosted,
                ink: 0xfffafbff,
                muted: 0xffdfe3ea,
                faint: 0x22ffffff,
                control: 0x1fffffff,
                selected: 0x47ffffff,
                accent: 0xff2a7de1,
                sheet: modal(0xf7222630),
                group: thin(0x14ffffff),
                field: thin(0x1fffffff),
                scrim: 0x73000000,
                danger: 0xffff6961,
            }
        }
    }
    fn material(&self) -> Material {
        Material {
            squircle: true,
            wash: self.wash,
            frosted: self.frosted,
            active: true,
        }
    }
    /// The native edit box's one opaque colour.
    pub fn edit_box(&self) -> u32 {
        glass_ui::over(self.field, self.sheet)
    }
    /// Same table as the bar, Dock and Notification Center.
    pub fn tint(&self) -> u32 {
        glass_core::glass_fill(self.wash, self.tone, self.frosted)
    }
}
fn rect(w: u32, h: u32, argb: u32, radius: f32) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb,
            radius,
            border: None,
        },
    )?
    .continuous(true))
}
fn outline(w: u32, h: u32, fill: u32, line: u32, radius: f32) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: fill,
            radius,
            border: Some(line),
        },
    )?
    .continuous(true))
}
fn empty(w: u32, h: u32) -> Result<Node> {
    Ok(Node::leaf(w, h, Paint::Empty)?)
}
fn text(ui: &Ui, s: &str, size: f32, weight: i32, max: u32, argb: u32) -> Result<Node> {
    Ok(ui.label(s, size, weight, max, false, argb)?)
}
fn mid(outer: u32, inner: u32) -> u32 {
    outer.saturating_sub(inner) / 2
}
/// A glass plate: the shared material plus the shared tint, rim and continuous corners.
fn glass(t: &Theme, w: u32, h: u32, key: usize, radius: f32, tint: u32) -> Result<Node> {
    Ok(outline(
        w,
        h,
        tint,
        if t.light { 0x8cffffff } else { 0x52ffffff },
        radius,
    )?
    .keyed(key)
    .material(t.material())
    .transparent())
}
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Secondary,
    Plain,
    Danger,
}
fn button(ui: &Ui, t: &Theme, id: usize, s: &str, w: u32, h: u32, kind: Kind) -> Result<Node> {
    let (fill, ink) = match kind {
        Kind::Primary => (t.accent, 0xffffffff),
        Kind::Secondary => (t.control, t.ink),
        // Blue words on dark glass need a lighter blue to read.
        Kind::Plain => (0, if t.light { t.accent } else { 0xff6aaeff }),
        Kind::Danger => (0, t.danger),
    };
    let label = text(ui, s, 13., 600, w - 16, ink)?.keyed(id | DECOR);
    let (lw, lh) = label.size();
    Ok(rect(w, h, fill, h as f32 / 2.)?
        .keyed(id)
        .accessible(s, glass_ui::Role::Button)
        .with_children(vec![(mid(w, lw), mid(h, lh), label)])?)
}
fn round_icon(
    ui: &Ui,
    id: usize,
    glyph: char,
    side: u32,
    fill: u32,
    ink: u32,
    size: f32,
) -> Result<Node> {
    let g = ui.symbol(glyph, size, ink)?.keyed(id | DECOR);
    let (gw, gh) = g.size();
    Ok(rect(side, side, fill, side as f32 / 2.)?
        .keyed(id)
        .with_children(vec![(mid(side, gw), mid(side, gh), g)])?)
}
/// A segmented control. The selected pill is one keyed layer, a glass drop, so a change glides
/// (FLIP); the window lifts it on the way (`Window::hop`).
fn segmented(
    ui: &Ui,
    t: &Theme,
    base: usize,
    labels: &[&str],
    selected: usize,
    seg: u32,
    h: u32,
) -> Result<Node> {
    let w = seg * labels.len() as u32 + 6;
    let r = (h - 6) as f32 / 2.;
    let mut parts: Parts = vec![];
    // Clear until the pointer is on their option (`hover_plate`).
    for i in 0..labels.len() {
        let plate = rect(seg, h - 6, 0, r)?.keyed((base + i) | DECOR | 1 << 37);
        parts.push((3 + seg * i as u32, 3, plate));
    }
    parts.push((
        3 + seg * selected as u32,
        3,
        glass_ui::drop_rim(rect(seg, h - 6, t.selected, r)?).keyed(drop_of(base)),
    ));
    for (i, s) in labels.iter().enumerate() {
        let on = i == selected;
        let label = text(
            ui,
            s,
            // Six of ModePicker's modes share one row: a size smaller, as macOS does.
            if labels.len() > 5 { 11. } else { 12. },
            if on { 600 } else { 500 },
            seg - 6,
            if on { t.ink } else { t.muted },
        )?
        .keyed(word_of(base, i));
        let (lw, lh) = label.size();
        parts.push((
            3 + seg * i as u32,
            3,
            empty(seg, h - 6)?
                .keyed(base + i)
                .accessible(s, glass_ui::Role::Button)
                .with_children(vec![(mid(seg, lw), mid(h - 6, lh), label)])?,
        ));
    }
    Ok(rect(w, h, t.control, h as f32 / 2.)?
        .keyed(base | DECOR | 1 << 38)
        .with_children(parts)?)
}
/// Switch: the knob is its own keyed layer, so turning it on slides the knob.
fn switch(t: &Theme, id: usize, on: bool) -> Result<Node> {
    let track = match (on, t.light) {
        (true, _) => 0xff30b158,
        (false, true) => 0x33787880,
        (false, false) => 0x3d787880,
    };
    Ok(rect(40, 24, track, 12.)?
        .keyed(id)
        .accessible(if on { "On" } else { "Off" }, glass_ui::Role::Button)
        .with_children(vec![(
            if on { 18 } else { 2 },
            2,
            outline(20, 20, 0xffffffff, 0x1f000000, 10.)?.keyed(id | DECOR),
        )])?)
}
#[allow(clippy::too_many_arguments)]
fn field(
    ui: &Ui,
    t: &Theme,
    id: usize,
    value: &str,
    hint: &str,
    w: u32,
    h: u32,
    focus: bool,
) -> Result<Node> {
    let shown = if value.is_empty() { hint } else { value };
    let label = text(
        ui,
        shown,
        13.,
        400,
        w - 26,
        if value.is_empty() { t.muted } else { t.ink },
    )?
    .keyed(id | DECOR);
    let (lw, lh) = label.size();
    let mut parts = vec![(12, mid(h, lh), label)];
    if focus {
        let x = if value.is_empty() { 12 } else { 12 + lw + 1 };
        parts.push((
            x.min(w - 12),
            mid(h, 18),
            rect(2, 18, t.accent, 1.)?.keyed(id | DECOR | 1 << 39),
        ));
    }
    Ok(outline(
        w,
        h,
        if focus { t.edit_box() } else { t.field },
        if focus { t.accent } else { t.faint },
        10.,
    )?
    .keyed(id)
    .accessible(hint, glass_ui::Role::Button)
    .with_children(parts)?)
}
fn image(b: &Bitmap, w: u32, h: u32, key: usize) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Image {
            width: b.width,
            height: b.height,
            bgra: b.bgra.clone(),
        },
    )?
    .keyed(key))
}
/// The faint plate where a picture is still to come. It fades out as the picture fades in.
fn place(t: &Theme, w: u32, h: u32, radius: f32, key: usize) -> Result<Node> {
    Ok(rect(w, h, t.faint, radius)?.keyed(key).leaving(Appear {
        ms: 200.,
        scale: 1.,
        ..Appear::EXIT
    }))
}
/// Cover or, without art, a calm placeholder with the controller glyph and the name. While its
/// picture is read (`loading`) only its place shows.
#[allow(clippy::too_many_arguments)]
fn art(
    ui: &Ui,
    t: &Theme,
    b: Option<&Bitmap>,
    name: &str,
    w: u32,
    h: u32,
    key: usize,
    caption: bool,
    loading: bool,
) -> Result<Node> {
    let Some(b) = b else {
        if loading {
            return place(t, w, h, 12., key | DECOR | 1 << 38);
        }
        let glyph = ui
            .symbol('\u{e7fc}', (w / 4) as f32, t.muted)?
            .keyed(key | DECOR);
        let (gw, gh) = glyph.size();
        let mut parts = vec![(mid(w, gw), mid(h, gh) - h / 10, glyph)];
        if caption {
            let n = text(ui, name, 12., 600, w - 16, t.muted)?.keyed(key | DECOR | 1 << 39);
            parts.push((mid(w, n.size().0), h / 2 + h / 8, n));
        }
        return Ok(outline(w, h, t.control, t.faint, 12.)?
            .keyed(key)
            .with_children(parts)?);
    };
    // Its own key: a cover that arrives crossfades over the placeholder instead of popping.
    Ok(image(b, w, h, key | DECOR | 1 << 37)?.entering(Appear {
        ms: 200.,
        scale: 1.,
        ..Appear::ENTER
    }))
}

pub struct Grid<'a> {
    pub compact: bool,
    pub pinned: &'a str,
    pub titles: &'a [&'a Title],
    pub counts: [usize; 3],
    pub sort: Sort,
    pub filter: Filter,
    pub now: u64,
    pub cover: &'a dyn Fn(&Title) -> Option<&'a Bitmap>,
    /// Is the picture of this key ("hero:" and the game for the banner) still being read?
    pub loading: &'a dyn Fn(&str) -> bool,
    /// The library is not known yet.
    pub looking: bool,
    /// Live windows build every play button and fade it on hover; pictures show only the hovered one.
    pub play: &'a dyn Fn(usize) -> bool,
    /// Rows that get cards (on screen, plus one); the content keeps its full height.
    pub rows: std::ops::Range<usize>,
    /// "Continue playing": the games played last (`model::recent`).
    pub recent: &'a [&'a Title],
    pub banner: Option<&'a Bitmap>,
    /// The last failure, shown at the bottom of the grid.
    pub problem: &'a str,
    /// The game whose mode and GPU are changing before it starts.
    pub getting: Option<&'a str>,
    /// What was typed to find a game; `titles` holds only the matches.
    pub query: &'a str,
    pub flying: Option<Flyer<'a>>,
}
/// A cover between its card and its game's sheet. The tree only gives it its card's place;
/// the window moves the layer.
pub struct Flyer<'a> {
    pub id: usize,
    pub at: [u32; 2],
    pub art: &'a Bitmap,
    /// On its way back: it is gone the moment its card shows again.
    pub home: bool,
}
/// Latest played game in this filter. Steam uses the Unix epoch for "never".
pub fn hero<'a>(titles: &[&'a Title]) -> Option<&'a Title> {
    hero_for(titles, "")
}
pub fn hero_for<'a>(titles: &[&'a Title], pinned: &str) -> Option<&'a Title> {
    titles
        .iter()
        .copied()
        .filter(|g| !g.hidden && g.last > 946_684_800)
        .max_by_key(|g| g.last)
        .or_else(|| {
            titles
                .iter()
                .copied()
                .find(|g| !g.hidden && g.key == pinned)
        })
        .or_else(|| titles.iter().copied().find(|g| !g.hidden && g.fav))
}
fn banner(ui: &Ui, t: &Theme, g: &Grid, title: &Title, keys: &mut Vec<usize>) -> Result<Node> {
    let mut parts = vec![];
    if let Some(b) = g.banner {
        parts.push((
            0,
            0,
            image(b, HERO_W, HERO_H, 31)?.entering(Appear {
                ms: 260.,
                scale: 1.,
                ..Appear::ENTER
            }),
        ));
    } else if let Some(cover) = (g.cover)(title)
        && !(g.loading)(&format!("hero:{}", title.key))
    {
        // No wide artwork: preserve the poster ratio and the play target.
        let h = HERO_H - 24;
        let w = (h * 2 / 3).min(HERO_W / 4);
        parts.push((
            HERO_W - w - 24,
            12,
            image(cover, w, h, 38)?.entering(Appear {
                ms: 220.,
                scale: 0.98,
                ..Appear::ENTER
            }),
        ));
    }
    let mut stats = vec![];
    for (n, period) in [(title.minutes, "total"), (title.week, "this week")] {
        if n > 0 {
            stats.push(format!(
                "{} {period}",
                duration(n).trim_end_matches(" played")
            ));
        }
    }
    if let Some(when) = ago(title.last, g.now) {
        stats.push(format!("last played {}", when.to_lowercase()));
    }
    for (i, (y, label, size, color)) in [
        (
            26,
            if title.last > 946_684_800 {
                "CONTINUE PLAYING"
            } else if title.key == g.pinned {
                "PINNED"
            } else {
                "FAVORITE"
            },
            11.,
            0xaaffffff,
        ),
        (44, title.name.as_str(), 32., 0xffffffff),
        (91, &stats.join("  ·  "), 13., 0xcdffffff),
    ]
    .into_iter()
    .enumerate()
    {
        parts.push((
            32,
            y,
            text(ui, label, size, 600, HERO_W * 62 / 100, color)?.keyed(32 + i),
        ));
    }
    keys.push(BANNER);
    let (play, pw) = if g.getting == Some(title.key.as_str()) {
        (GETTING, 128)
    } else {
        ("▶   Play", 104)
    };
    parts.push((
        32,
        127,
        button(ui, t, HERO_PLAY, play, pw, 36, Kind::Primary)?,
    ));
    keys.push(HERO_PLAY);
    if title.watchable() {
        let label = text(ui, "Set a plan", 13., 600, 122, 0xffffffff)?.keyed(35);
        parts.push((
            42 + pw,
            127,
            rect(132, 36, 0x30ffffff, 18.)?
                .keyed(HERO_PLAN)
                .accessible("Set a plan", glass_ui::Role::Button)
                .with_children(vec![(
                    mid(132, label.size().0),
                    mid(36, label.size().1),
                    label,
                )])?,
        ));
        keys.push(HERO_PLAN);
    }
    Ok(rect(HERO_W, HERO_H, 0xff262939, 18.)?
        .keyed(BANNER)
        .with_children(parts)?)
}
/// A full-width hit target, with the same activation and context actions as the grid.
/// Only the poster lifts. Scaling a whole row would push its edges outside the viewport.
fn list_node(ui: &Ui, t: &Theme, g: &Grid, title: &Title) -> Result<Node> {
    let base = card(&title.key);
    let w = HERO_W;
    // The spring owns a local offset about zero. Keep the row inset on
    // its parent so entering/leaving a compact poster never shifts it left.
    let art = art(
        ui,
        t,
        (g.cover)(title),
        &title.name,
        28,
        42,
        base + 2,
        false,
        (g.loading)(&title.key),
    )?;
    let mut parts = vec![
        (12, 8, rect(28, 42, 0, 5.)?.keyed(base + SHADE)),
        (
            12,
            6,
            empty(28, 42)?.keyed(base + 12).with_children(vec![(
                0,
                0,
                empty(28, 42)?
                    .keyed(base + LIFT)
                    .with_children(vec![(0, 0, art)])?,
            )])?,
        ),
        (
            54,
            16,
            text(ui, &title.name, 15., 600, w - 452, t.ink)?.keyed(base + 3),
        ),
        (
            w - 340,
            18,
            text(ui, &duration(title.minutes), 12., 400, 140, t.muted)?.keyed(base + 4),
        ),
        (
            w - 190,
            18,
            text(
                ui,
                &ago(title.last, g.now).unwrap_or_else(|| "Never played".into()),
                12.,
                400,
                128,
                t.muted,
            )?
            .keyed(base + 8),
        ),
        (
            w - 46,
            11,
            round_icon(ui, base + PLAY, '\u{e768}', 32, t.accent, 0xffffffff, 13.)?,
        ),
    ];
    if title.hidden || title.key == g.pinned || title.fav {
        let glyph = if title.hidden {
            '\u{ed1a}'
        } else if title.key == g.pinned {
            '\u{e718}'
        } else {
            '\u{e735}'
        };
        parts.push((
            w - 380,
            17,
            ui.symbol(glyph, 14., t.accent)?.keyed(base + 5),
        ));
    }
    Ok(rect(w, LIST_ROW - 6, t.control, 12.)?
        .keyed(base)
        .accessible(&title.name, glass_ui::Role::Button)
        .with_children(parts)?)
}
fn card_node(ui: &Ui, t: &Theme, g: &Grid, i: usize, title: &Title) -> Result<Node> {
    let base = card(&title.key);
    let [cw, ch] = COVER;
    let cover = (g.cover)(title);
    let mut lift: Parts = vec![(
        0,
        0,
        art(
            ui,
            t,
            cover,
            &title.name,
            cw,
            ch,
            base + 2,
            true,
            (g.loading)(&title.key),
        )?,
    )];
    if title.hidden {
        let veil = if t.light { 0x99f4f5f8 } else { 0x99101218 };
        let eye = ui.symbol('\u{ed1a}', 24., t.muted)?.keyed(base + 10);
        let (ew, eh) = eye.size();
        lift.push((
            0,
            0,
            rect(cw, ch, veil, 12.)?
                .keyed(base + 7)
                .with_children(vec![(mid(cw, ew), mid(ch, eh), eye)])?,
        ));
    }
    if title.fav {
        lift.push((
            cw - 32,
            8,
            round_icon(
                ui,
                base + 5,
                '\u{e735}',
                24,
                0x8c000000,
                glass_sys::tint::hue(0xffffd60a, 0xffffffff),
                12.,
            )?,
        ));
    }
    if (g.play)(i) {
        lift.push((
            mid(cw, 48),
            mid(ch, 48),
            round_icon(ui, base + PLAY, '\u{e768}', 48, 0xf2ffffff, 0xff1b1d24, 18.)?,
        ));
    }
    let name = text(ui, &title.name, 13., 600, cw, t.ink)?.keyed(base + 3);
    let sub = match (title.minutes, ago(title.last, g.now)) {
        (0, Some(a)) => a,
        (m, _) => duration(m),
    };
    let sub = text(ui, &sub, 11., 400, cw, t.muted)?.keyed(base + 4);
    // Only the artwork floats. Labels and the shadow are in card coordinates.
    Ok(empty(cw, ROW - GAP)?
        .keyed(base)
        .accessible(&title.name, glass_ui::Role::Button)
        .with_children(vec![
            (1, 3, rect(cw - 2, ch, 0, 12.)?.keyed(base + SHADE)),
            (0, 0, empty(cw, ch)?.keyed(base + LIFT).with_children(lift)?),
            (0, ch + 10, name),
            (0, ch + 29, sub),
        ])?)
}
/// The search pill. Typing anywhere in the window fills it, so it is no click target.
fn search(ui: &Ui, t: &Theme, query: &str) -> Result<Node> {
    const PW: u32 = 260;
    const PH: u32 = 32;
    const ROOM: u32 = PW - 34 - 14;
    let icon = ui.symbol('\u{e721}', 13., t.muted)?.keyed(41);
    let (iw, ih) = icon.size();
    let mut parts: Parts = vec![(mid(34, iw), mid(PH, ih), icon)];
    if query.is_empty() {
        let hint = text(ui, "Search games", 13., 400, ROOM, t.muted)?.keyed(42);
        parts.push((34, mid(PH, hint.size().1), hint));
    } else {
        // A long search shows its end: the letters just typed.
        let (mut from, mut end) = (0, query.chars().count());
        let tail = |n: usize| query.chars().skip(n).collect::<String>();
        while from < end {
            let half = usize::midpoint(from, end);
            if text(ui, &tail(half), 13., 400, 8192, t.ink)?.size().0 <= ROOM {
                end = half;
            } else {
                from = half + 1;
            }
        }
        // No keys: a letter and the caret are there at once, nothing glides behind the typing.
        let typed = text(ui, &tail(from), 13., 400, ROOM, t.ink)?;
        let (lw, lh) = typed.size();
        parts.push((34, mid(PH, lh), typed));
        parts.push((34 + lw + 1, mid(PH, 18), rect(2, 18, t.accent, 1.)?));
    }
    let line = if query.is_empty() { t.faint } else { t.accent };
    Ok(outline(PW, PH, t.field, line, 10.)?
        .keyed(40)
        .with_children(parts)?)
}
/// The whole window. With a sheet, only the sheet's controls are targets.
pub fn window(
    ui: &Ui,
    t: &Theme,
    g: &Grid,
    sheet: Option<(Node, Vec<usize>)>,
) -> Result<(Node, Vec<usize>)> {
    let mut keys = vec![
        CLOSE,
        ADD,
        GEAR,
        LAYOUT,
        SORT,
        SORT + 1,
        SORT + 2,
        CHIP,
        CHIP + 1,
    ];
    let close = round_icon(ui, CLOSE, '\u{e8bb}', 28, t.control, t.ink, 10.)?
        .accessible("Close", glass_ui::Role::Button);
    let title = text(ui, "Games", 26., 600, 200, t.ink)?.keyed(13);
    let (tw, th) = title.size();
    // What the grid shows: a search or a chip changes it too.
    let count = match g.titles.len() {
        _ if g.looking => String::new(),
        1 => "1 game".into(),
        n => format!("{n} games"),
    };
    let count = text(ui, &count, 13., 400, 160, t.muted)?.keyed(14);
    let ty = 40 - th / 2;
    let mut parts: Parts = vec![
        (32, 26, close),
        (72, ty, title),
        (72 + tw + 10, ty + th - count.size().1 - 4, count),
        (
            W - 64,
            24,
            round_icon(ui, GEAR, '\u{e713}', 32, t.control, t.ink, 14.)?
                .accessible("Games settings", glass_ui::Role::Button),
        ),
        (
            W - 64 - 12 - 132,
            24,
            button(ui, t, ADD, "+  Add game", 132, 32, Kind::Primary)?,
        ),
    ];
    parts.push((
        W - 524,
        24,
        round_icon(
            ui,
            LAYOUT,
            if g.compact { '\u{e80a}' } else { '\u{ea37}' },
            32,
            t.control,
            t.ink,
            14.,
        )?
        .accessible(
            if g.compact {
                "Show covers"
            } else {
                "Compact list"
            },
            glass_ui::Role::Button,
        ),
    ));
    parts.push((250, 24, search(ui, t, g.query)?));
    let labels: Vec<_> = Sort::ALL.iter().map(|s| s.label()).collect();
    let sel = Sort::ALL.iter().position(|s| *s == g.sort).unwrap_or(0);
    parts.push((
        W - 64 - 12 - 132 - 16 - 264,
        24,
        segmented(ui, t, SORT, &labels, sel, 86, 32)?,
    ));
    let mut x = 32;
    let chips = [
        ("All", g.counts[0], Filter::All),
        ("Favourites", g.counts[1], Filter::Favourites),
        ("Hidden", g.counts[2], Filter::Hidden),
    ];
    for (i, (name, n, f)) in chips.into_iter().enumerate() {
        if f == Filter::Hidden && n == 0 && g.filter != Filter::Hidden {
            continue;
        }
        if i == 2 {
            keys.push(CHIP + 2);
        }
        let on = g.filter == f;
        let ink = if on { 0xffffffff } else { t.ink };
        let a = text(ui, name, 13., 600, 160, ink)?.keyed((CHIP + i) | DECOR);
        let b = text(
            ui,
            &n.to_string(),
            13.,
            400,
            60,
            if on { 0xd9ffffff } else { t.muted },
        )?
        .keyed((CHIP + i) | DECOR | 1 << 39);
        let w = a.size().0 + b.size().0 + 6 + 28;
        let (ay, by) = (mid(28, a.size().1), mid(28, b.size().1));
        let bx = 14 + a.size().0 + 6;
        parts.push((
            x,
            72,
            rect(w, 28, if on { t.accent } else { t.control }, 14.)?
                .keyed(CHIP + i)
                .accessible(name, glass_ui::Role::Button)
                .with_children(vec![(14, ay, a), (bx, by, b)])?,
        ));
        x += w + 8;
    }
    // "Continue playing" (V1): the games played last, right of the chips. A pill starts its
    // game; the oldest go first when the row would reach the chips.
    let mut pills: Vec<(u32, Node)> = vec![];
    for game in g.recent {
        let id = pill(&game.key);
        let icon = ui.symbol('\u{e768}', 11., t.ink)?.keyed(id | DECOR);
        let name = text(ui, &game.name, 13., 600, 120, t.ink)?.keyed(id | DECOR | 1 << 39);
        let ((iw, ih), (nw, nh)) = (icon.size(), name.size());
        let w = 12 + iw + 6 + nw + 14;
        let pill = rect(w, 28, t.control, 14.)?
            .keyed(id)
            .accessible(
                &format!("Continue playing {}", game.name),
                glass_ui::Role::Button,
            )
            .with_children(vec![
                (12, mid(28, ih), icon),
                (12 + iw + 6, mid(28, nh), name),
            ])?;
        pills.push((w, pill));
    }
    let label = text(ui, "Recently played", 12., 600, 160, t.muted)?.keyed(RECENT + 3);
    let room = (W - 32).saturating_sub(x + 16);
    let wide = |n: usize| label.size().0 + pills[..n].iter().map(|p| 8 + p.0).sum::<u32>();
    let n = (0..=pills.len())
        .rev()
        .find(|&n| wide(n) <= room)
        .unwrap_or(0);
    if n > 0 {
        let mut px = W - 32 - wide(n);
        let ly = 72 + mid(28, label.size().1);
        px += label.size().0;
        parts.push((px - label.size().0, ly, label));
        for (game, (w, node)) in g.recent.iter().zip(pills).take(n) {
            px += 8;
            parts.push((px, 72, node));
            keys.push(pill(&game.key));
            px += w;
        }
    }
    let view_h = VIEW_H;
    let (cols, stride) = if g.compact {
        (1, LIST_ROW)
    } else {
        (COLS, ROW)
    };
    let rows = g.titles.len().div_ceil(cols) as u32;
    let mut cards: Parts = vec![];
    let mut top = 8;
    if !g.compact
        && g.query.is_empty()
        && let Some(game) = hero_for(g.titles, g.pinned)
    {
        if g.rows.start == 0 {
            cards.push((8, top, banner(ui, t, g, game, &mut keys)?));
        }
        top += HERO_H + HERO_GAP;
    }
    let content_h = (top + rows * stride + 32).max(view_h);
    for (i, title) in g.titles.iter().enumerate() {
        if !g.rows.contains(&(i / cols)) {
            continue;
        }
        let (c, r) = ((i % cols) as u32, (i / cols) as u32);
        cards.push((
            8 + c * (COVER[0] + GAP),
            top + r * stride,
            if g.compact {
                list_node(ui, t, g, title)?
            } else {
                card_node(ui, t, g, i, title)?
            },
        ));
        keys.push(card(&title.key));
    }
    if g.looking {
        let head = text(ui, "Looking for your games\u{2026}", 13., 400, 400, t.muted)?.keyed(43);
        let mut y = view_h / 2 - 56;
        // The banner's place and a row of covers', so the games come in where they already are.
        // shortcut: the compact list has only the words, add its rows if that open is ever seen.
        if !g.compact {
            cards.push((8, 8, place(t, HERO_W, HERO_H, 18., SOON)?));
            for i in 0..COLS {
                let x = 8 + i as u32 * (COVER[0] + GAP);
                let cell = place(t, COVER[0], COVER[1], 12., SOON + 1 + i)?;
                cards.push((x, 8 + HERO_H + HERO_GAP, cell));
            }
            y = 8 + mid(HERO_H, head.size().1);
        }
        cards.push((mid(W - 48, head.size().0), y, head));
    } else if g.titles.is_empty() {
        let glyph = ui.symbol('\u{e7fc}', 40., t.muted)?.keyed(17);
        let (head, body) = match g.filter {
            _ if !g.query.is_empty() => ("No games match your search", "Esc clears it too."),
            Filter::All => (
                "No games yet",
                "Add a game, or rescan your Steam and Epic libraries.",
            ),
            Filter::Favourites => (
                "No favourites",
                "Right-click a game to add it to your favourites.",
            ),
            Filter::Hidden => ("Nothing hidden", "Hidden games appear here."),
        };
        let head = text(ui, head, 17., 600, 400, t.ink)?.keyed(18);
        let body = text(ui, body, 13., 400, 520, t.muted)?.keyed(19);
        let cw = W - 48;
        let top = view_h / 2 - 120;
        cards.push((mid(cw, glyph.size().0), top, glyph));
        cards.push((mid(cw, head.size().0), top + 64, head));
        cards.push((mid(cw, body.size().0), top + 96, body));
        if !g.query.is_empty() {
            cards.push((
                mid(cw, 96),
                top + 136,
                button(ui, t, CLEAR, "Clear", 96, 32, Kind::Secondary)?,
            ));
            keys.push(CLEAR);
        } else if g.filter == Filter::All {
            cards.push((
                mid(cw, 132),
                top + 136,
                button(ui, t, EMPTY_ADD, "+  Add game", 132, 32, Kind::Primary)?,
            ));
            keys.push(EMPTY_ADD);
        }
    }
    parts.push((
        24,
        TOP,
        empty(W - 48, content_h)?
            .keyed(ROWS)
            .with_children(cards)?
            .viewport(view_h)?
            .keyed(VIEW),
    ));
    let (says, ink) = match g.getting {
        Some(_) => (GETTING, t.ink),
        None => (g.problem, t.danger),
    };
    if !says.is_empty() {
        let l = text(ui, says, 12., 500, 480, ink)?.keyed(23);
        let ((lw, lh), h) = (l.size(), 28);
        parts.push((
            mid(W, lw + 28),
            H - 44,
            rect(lw + 28, h, t.sheet, 14.)?
                .keyed(22)
                .with_children(vec![(14, mid(h, lh), l)])?,
        ));
    }
    // Clear until a cover's colour comes (`Window::wash`).
    let wash = |id| {
        Ok::<_, Box<dyn std::error::Error>>(rect(W, H, 0, RADIUS)?.keyed(id).entering(Appear::NONE))
    };
    // Last, so Tab comes to it after every control.
    keys.push(PAGE);
    let mut parts: Parts = vec![
        (0, 0, wash(WASH)?),
        (0, 0, wash(WASH + 1)?),
        (0, 0, empty(W, H)?.keyed(PAGE).with_children(parts)?),
    ];
    if let Some((panel, sheet_keys)) = sheet {
        let (pw, ph) = panel.size();
        parts.push((
            0,
            0,
            // The window fades both in itself; after a default entrance that would start at full.
            rect(W, H, t.scrim, RADIUS)?
                .keyed(SCRIM)
                .entering(Appear::NONE)
                .leaving(SHEET_OUT),
        ));
        parts.push((mid(W, pw), mid(H, ph), panel));
        keys = sheet_keys;
        // The panel too, or a click on its blank space would be the scrim's and close it.
        keys.extend([SCRIM, PANEL]);
    }
    if let Some(f) = &g.flying {
        let [w, h] = COVER;
        // It fades in over its card, which may be leaning toward the pointer.
        let arrive = Appear {
            ms: 80.,
            scale: 1.,
            ..Appear::ENTER
        };
        let leave = if f.home {
            Appear::NONE
        } else {
            // With the sheet it lies on, at the size it has there.
            Appear {
                offset: [0., 16.],
                scale: 0.5,
                ..SHEET_OUT
            }
        };
        let cover = image(f.art, w, h, f.id)?.entering(arrive).leaving(leave);
        parts.push((f.at[0], f.at[1], cover));
    }
    Ok((
        glass(t, W, H, ROOT, RADIUS, t.tint())?.with_children(parts)?,
        keys,
    ))
}

/// A closing sheet drops 16 px and fades with its scrim before it is removed.
const SHEET_OUT: Appear = Appear {
    ms: 150.,
    ..Appear::EXIT
};
fn sheet(t: &Theme, w: u32, h: u32, parts: Parts) -> Result<Node> {
    let body = rect(w, h, t.sheet, 20.)?.keyed(PANEL | DECOR);
    Ok(glass(t, w, h, PANEL, 20., t.tint())?
        .with_children([vec![(0, 0, body)], parts].concat())?
        .entering(Appear::NONE)
        .leaving(Appear {
            offset: [0., 16.],
            ..SHEET_OUT
        }))
}
fn heading(ui: &Ui, t: &Theme, title: &str, sub: &str, w: u32) -> Result<Parts> {
    let mut p = vec![(
        24,
        24,
        text(ui, title, 17., 600, w - 48, t.ink)?.keyed(S + 90),
    )];
    if !sub.is_empty() {
        p.push((
            24,
            51,
            text(ui, sub, 12., 400, w - 48, t.muted)?.keyed(S + 91),
        ));
    }
    Ok(p)
}
#[test]
fn chooser_subtitle_names_no_source_and_counts_right() {
    assert_eq!(subtitle("Game", 1, "banner"), "Game  ·  1 banner");
    assert_eq!(subtitle("Game", 3, "cover"), "Game  ·  3 covers");
    assert_eq!(subtitle("Game", 0, "cover"), "Game");
}
fn subtitle(name: &str, n: usize, what: &str) -> String {
    if n == 0 {
        name.to_owned()
    } else {
        format!("{name}  ·  {n} {what}{}", if n == 1 { "" } else { "s" })
    }
}
/// Artwork chooser: up to 8 candidates, the picked one ringed and ticked. Covers are portraits
/// four across; banners (`wide`) two across. `note` says why there are none.
#[allow(clippy::too_many_arguments)]
pub fn covers(
    ui: &Ui,
    t: &Theme,
    name: &str,
    options: &[Bitmap],
    pick: usize,
    wide: bool,
    note: (&str, &str),
    problem: &str,
) -> Result<(Node, Vec<usize>)> {
    let (sw, cols, (tw, th), what) = if wide {
        (720, 2, BANNER_TILE, "banner")
    } else {
        (480, 4, (96, 144), "cover")
    };
    let n = options.len().min(8);
    let sub = subtitle(name, n, what);
    let mut p = heading(ui, t, &format!("Choose a {what}"), &sub, sw)?;
    let mut keys = vec![CANCEL, OK, RESET, CHOOSE_FILE];
    for (i, b) in options.iter().take(8).enumerate() {
        let id = OPTION + i;
        let mut cell: Parts = vec![(0, 0, image(b, tw, th, id | DECOR)?)];
        if i == pick {
            for (d, r) in [(0u32, 12.), (1, 11.), (2, 10.)] {
                cell.push((
                    d,
                    d,
                    outline(tw - 2 * d, th - 2 * d, 0, t.accent, r)?
                        .keyed(id | DECOR | (d as usize + 1) << 36),
                ));
            }
            cell.push((
                tw - 30,
                th - 30,
                round_icon(ui, id | 1 << 41, '\u{e73e}', 22, t.accent, 0xffffffff, 11.)?,
            ));
        }
        let (c, r) = ((i % cols) as u32, (i / cols) as u32);
        p.push((
            24 + c * (tw + 16),
            80 + r * if wide { th + 12 } else { th + 16 },
            empty(tw, th)?.keyed(id).with_children(cell)?,
        ));
        keys.push(id);
    }
    // The buttons sit 24 below the last tile row, with or without tiles.
    let grid = if wide { 4 * th + 3 * 12 } else { 2 * th + 16 };
    let y = 80 + grid + 24;
    if n == 0 {
        for (i, line) in [note.0, note.1].into_iter().enumerate() {
            if !line.is_empty() {
                let l = text(ui, line, 13., 400, sw - 48, t.muted)?.keyed(S + 84 + i);
                let top = 80 + grid / 2 - 20 + 22 * i as u32;
                p.push((mid(sw, l.size().0), top, l));
            }
        }
    }
    if !problem.is_empty() {
        let l = text(ui, problem, 12., 500, sw - 48, t.danger)?.keyed(S + 82);
        p.push((mid(sw, l.size().0), y - 20, l));
    }
    p.push((16, y, button(ui, t, RESET, "Reset", 80, 32, Kind::Plain)?));
    p.push((
        104,
        y,
        button(
            ui,
            t,
            CHOOSE_FILE,
            "From file\u{2026}",
            104,
            32,
            Kind::Secondary,
        )?,
    ));
    p.push((
        sw - 24 - 112 - 8 - 96,
        y,
        button(ui, t, CANCEL, "Cancel", 96, 32, Kind::Secondary)?,
    ));
    p.push((
        sw - 24 - 112,
        y,
        button(ui, t, OK, &format!("Use {what}"), 112, 32, Kind::Primary)?,
    ));
    Ok((sheet(t, sw, y + 56, p)?, keys))
}
/// The Add sheet's two cover lines: none yet, or the picture chosen from this PC.
pub fn cover_note(chosen: Option<&str>) -> (&'static str, &str) {
    match chosen {
        None => ("No cover yet", "One is looked up when the game is added."),
        Some(p) => (
            "Cover picture chosen",
            p.rsplit(['\\', '/']).next().unwrap_or(p),
        ),
    }
}
pub struct AddView<'a> {
    pub fields: [&'a str; 3],
    pub focus: Option<usize>,
    pub cover: Option<&'a Bitmap>,
    /// The picture file chosen for the cover.
    pub chosen: Option<&'a str>,
    /// Editing an added game, not adding one.
    pub editing: bool,
    pub error: &'a str,
}
pub fn add_game(ui: &Ui, t: &Theme, v: &AddView) -> Result<(Node, Vec<usize>)> {
    const SW: u32 = 480;
    let mut p = heading(
        ui,
        t,
        if v.editing { "Edit game" } else { "Add a game" },
        "Anything you can start: a program, a shortcut or a link.",
        SW,
    )?;
    let labels = ["Name", "Program, shortcut or link", "Launch options"];
    let hints = [
        "Game name",
        "Choose a file or paste a link",
        "Optional, for example -windowed",
    ];
    for i in 0..3 {
        let y = 88 + 74 * i as u32;
        p.push((
            24,
            y,
            text(ui, labels[i], 12., 500, 300, t.muted)?.keyed(S + 92 + i),
        ));
        let w = if i == 1 { 432 - 104 } else { 432 };
        p.push((
            24,
            y + 22,
            field(
                ui,
                t,
                FIELD + i,
                v.fields[i],
                hints[i],
                w,
                36,
                v.focus == Some(i),
            )?,
        ));
    }
    p.push((
        SW - 24 - 96,
        184,
        button(ui, t, CHOOSE_FILE, "Choose…", 96, 36, Kind::Secondary)?,
    ));
    p.push((
        24,
        310,
        text(ui, "Cover", 12., 500, 300, t.muted)?.keyed(S + 95),
    ));
    p.push((
        24,
        332,
        art(ui, t, v.cover, "", 48, 72, S + 96, false, false)?,
    ));
    let (a, b) = match cover_note(v.chosen) {
        (_, _) if v.editing && v.chosen.is_none() => {
            ("No picture chosen", "Its artwork stays as it is.")
        }
        note => note,
    };
    p.push((88, 344, text(ui, a, 13., 600, 260, t.ink)?.keyed(S + 97)));
    p.push((88, 364, text(ui, b, 12., 400, 260, t.muted)?.keyed(S + 98)));
    p.push((
        SW - 24 - 96,
        352,
        button(ui, t, CHOOSE_COVER, "Choose…", 96, 32, Kind::Secondary)?,
    ));
    if !v.error.is_empty() {
        p.push((
            24,
            412,
            text(ui, v.error, 12., 500, 280, t.danger)?.keyed(S + 99),
        ));
    }
    p.push((
        SW - 24 - 120 - 8 - 96,
        432,
        button(ui, t, CANCEL, "Cancel", 96, 32, Kind::Secondary)?,
    ));
    p.push((
        SW - 24 - 120,
        432,
        button(
            ui,
            t,
            OK,
            if v.editing { "Save" } else { "Add game" },
            120,
            32,
            Kind::Primary,
        )?,
    ));
    let keys = vec![
        FIELD,
        FIELD + 1,
        FIELD + 2,
        CHOOSE_FILE,
        CHOOSE_COVER,
        CANCEL,
        OK,
    ];
    Ok((sheet(t, SW, 488, p)?, keys))
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key<'a> {
    Missing,
    Saved,
    Editing(&'a str),
}
pub struct SettingsView<'a> {
    pub sort: Sort,
    pub show_hidden: bool,
    pub learn: bool,
    pub folders: &'a [String],
    pub key: Key<'a>,
    pub ignored: usize,
    pub status: &'a str,
}
/// One grouped list (Apple Settings style): rows of `ROW_H`, hairlines inset 16.
fn group(t: &Theme, w: u32, rows: Vec<Parts>, key: usize, row_h: u32) -> Result<Node> {
    let h = row_h * rows.len() as u32;
    Ok(rect(w, h, t.group, 12.)?.keyed(key).with_children(vec![(
        0,
        0,
        lines(t, w, rows, key, row_h)?,
    )])?)
}
/// A group's rows and hairlines without its background.
fn lines(t: &Theme, w: u32, rows: Vec<Parts>, key: usize, row_h: u32) -> Result<Node> {
    let h = row_h * rows.len() as u32;
    let mut parts: Parts = vec![];
    for (i, row) in rows.into_iter().enumerate() {
        let y = i as u32 * row_h;
        if i > 0 {
            parts.push((
                16,
                y,
                rect(w - 16, 1, t.faint, 0.)?.keyed(key | DECOR | i << 30),
            ));
        }
        for (x, dy, n) in row {
            parts.push((x, y + dy, n));
        }
    }
    Ok(empty(w, h)?
        .keyed(key | DECOR | 1 << 39)
        .with_children(parts)?)
}
fn row_label(
    ui: &Ui,
    t: &Theme,
    s: &str,
    key: usize,
    h: u32,
    max: u32,
) -> Result<(u32, u32, Node)> {
    let n = text(ui, s, 13., 400, max, t.ink)?.keyed(key);
    Ok((16, mid(h, n.size().1), n))
}
fn right(w: u32, n: Node, h: u32) -> (u32, u32, Node) {
    let (nw, nh) = n.size();
    (w - 16 - nw, mid(h, nh), n)
}
pub fn settings(ui: &Ui, t: &Theme, v: &SettingsView) -> Result<(Node, Vec<usize>)> {
    const SW: u32 = 520;
    const GW: u32 = SW - 48;
    const RH: u32 = 40;
    let mut p = heading(ui, t, "Games settings", "", SW)?;
    p.push((
        SW - 24 - 80,
        20,
        button(ui, t, OK, "Done", 80, 32, Kind::Primary)?,
    ));
    let mut keys = vec![
        OK,
        SET_SORT,
        SET_SORT + 1,
        SET_SORT + 2,
        SHOW_HIDDEN,
        LEARN,
        RESCAN,
        ADD_FOLDER,
        KEY_FIELD,
        KEY_SAVE,
        RESET_TIME,
    ];
    let header = |s: &str, k: usize| text(ui, s, 12., 600, 300, t.muted).map(|n| n.keyed(k));
    let mut y = 64;
    p.push((40, y, header("LIBRARY", S + 100)?));
    let labels: Vec<_> = Sort::ALL.iter().map(|s| s.label()).collect();
    let sel = Sort::ALL.iter().position(|s| *s == v.sort).unwrap_or(0);
    let library = group(
        t,
        GW,
        vec![
            vec![
                row_label(ui, t, "Sort games by", S + 101, RH, 200)?,
                right(GW, segmented(ui, t, SET_SORT, &labels, sel, 76, 30)?, RH),
            ],
            vec![
                row_label(ui, t, "Show hidden games", S + 102, RH, 300)?,
                right(GW, switch(t, SHOW_HIDDEN, v.show_hidden)?, RH),
            ],
            vec![
                row_label(ui, t, "Offer to add games I play", S + 103, RH, 300)?,
                right(GW, switch(t, LEARN, v.learn)?, RH),
            ],
            vec![
                row_label(
                    ui,
                    t,
                    if v.status.is_empty() {
                        "Rescan Steam, Epic and folders"
                    } else {
                        v.status
                    },
                    S + 104,
                    RH,
                    300,
                )?,
                right(
                    GW,
                    button(ui, t, RESCAN, "Rescan", 88, 28, Kind::Secondary)?,
                    RH,
                ),
            ],
        ],
        S + 105,
        RH,
    )?;
    y += 22;
    let lh = library.size().1;
    p.push((24, y, library));
    y += lh + 16;
    p.push((40, y, header("GAME FOLDERS", S + 106)?));
    let mut rows = vec![];
    for (i, f) in v.folders.iter().enumerate() {
        let n = text(ui, f, 13., 400, GW - 120, t.ink)?.keyed(FOLDER_NAME + i);
        rows.push(vec![
            (16, mid(RH, n.size().1), n),
            right(
                GW,
                button(ui, t, FOLDER + i, "Remove", 80, 28, Kind::Danger)?,
                RH,
            ),
        ]);
        keys.push(FOLDER + i);
    }
    let add = text(ui, "+  Add folder…", 13., 600, 300, t.accent)?.keyed(ADD_FOLDER | DECOR);
    let (aw, ah) = add.size();
    let add = empty(aw, ah)?
        .keyed(ADD_FOLDER)
        .with_children(vec![(0, 0, add)])?;
    // All folders, each removable; past two rows the list scrolls (half a third row peeks out
    // to say so) and "Add folder" stays put, so the sheet always fits the window.
    let shown = match rows.len() {
        n @ 0..=2 => n as u32 * RH,
        _ => 2 * RH + RH / 2,
    };
    let mut parts = vec![];
    if !rows.is_empty() {
        let list = lines(t, GW, rows, S + 107, RH)?
            .keyed(FOLDER_ROWS)
            .viewport(shown)?
            .keyed(FOLDER_VIEW);
        parts.push((0, 0, list));
        parts.push((16, shown, rect(GW - 16, 1, t.faint, 0.)?.keyed(S + 108)));
    }
    parts.push((16, shown + mid(RH, ah), add));
    let folders = rect(GW, shown + RH, t.group, 12.)?
        .keyed(S + 109)
        .with_children(parts)?;
    y += 22;
    let fh = folders.size().1;
    p.push((24, y, folders));
    y += fh + 16;
    p.push((40, y, header("COVER ART", S + 110)?));
    let (value, focus, action) = match v.key {
        Key::Saved => ("••••••••••••••••  Saved".to_owned(), false, "Replace"),
        Key::Editing(s) => ("•".repeat(s.chars().count().min(40)), true, "Save"),
        Key::Missing => (String::new(), false, "Save"),
    };
    let fw = GW - 32 - 88 - 8;
    let cover = group(
        t,
        GW,
        vec![vec![
            (
                16,
                8,
                field(
                    ui,
                    t,
                    KEY_FIELD,
                    &value,
                    "SteamGridDB API key",
                    fw,
                    32,
                    focus,
                )?,
            ),
            (
                GW - 16 - 88,
                10,
                button(
                    ui,
                    t,
                    KEY_SAVE,
                    action,
                    88,
                    28,
                    if action == "Save" {
                        Kind::Primary
                    } else {
                        Kind::Secondary
                    },
                )?,
            ),
        ]],
        S + 111,
        48,
    )?;
    y += 22;
    p.push((24, y, cover));
    y += 48 + 8;
    p.push((
        40,
        y,
        text(
            ui,
            "Kept in Windows Credential Manager. Only a game's name or Steam id is sent.",
            11.,
            400,
            GW - 16,
            t.muted,
        )?
        .keyed(S + 112),
    ));
    y += 16 + 16;
    p.push((40, y, header("PLAY TIME", S + 113)?));
    let mut rows = vec![vec![
        row_label(ui, t, "Session and total play time", S + 114, RH, 300)?,
        right(
            GW,
            button(ui, t, RESET_TIME, "Reset", 80, 28, Kind::Danger)?,
            RH,
        ),
    ]];
    if v.ignored > 0 {
        rows.push(vec![
            row_label(
                ui,
                t,
                &format!("Programs never to offer ({})", v.ignored),
                S + 115,
                RH,
                300,
            )?,
            right(
                GW,
                button(ui, t, FORGET, "Forget", 80, 28, Kind::Secondary)?,
                RH,
            ),
        ]);
        keys.push(FORGET);
    }
    let play = group(t, GW, rows, S + 116, RH)?;
    y += 22;
    let ph = play.size().1;
    p.push((24, y, play));
    y += ph + 24;
    Ok((sheet(t, SW, y.div_ceil(8) * 8, p)?, keys))
}
pub struct GameView<'a> {
    pub pinned: bool,
    pub title: &'a Title,
    pub cover: Option<&'a Bitmap>,
    pub args: &'a str,
    pub focus: bool,
    pub takes_options: bool,
    /// What the game's profile does, in one or two lines.
    pub when: &'a [String],
    /// Glass can see the game run, so it can have a profile.
    pub change: bool,
    /// Its mode and GPU are changing before it starts.
    pub getting: bool,
    pub now: u64,
    /// The flying cover lies here: the sheet leaves its place empty.
    pub flown: bool,
    /// The "From this game" row: none, still looking, or what was found.
    pub moments: Option<Option<&'a [Moment]>>,
}
/// Whose captures the row can know.
fn moments_note(steam: bool) -> &'static str {
    if steam {
        "Steam screenshots, and captures from times you played from Games"
    } else {
        "Only times you played from Games"
    }
}
/// "From this game": a picture opens on a click and is dragged out as a copy.
fn moments_row(
    ui: &Ui,
    t: &Theme,
    w: u32,
    v: &GameView,
    found: Option<&[Moment]>,
    keys: &mut Vec<usize>,
) -> Result<Node> {
    let [mw, mh] = MOMENT_SIZE;
    let title = text(ui, "From this game", 12., 600, 120, t.muted)?.keyed(S + 170);
    let room = w - title.size().0 - 8;
    let note = moments_note(v.title.key.starts_with("steam:"));
    let note = text(ui, note, 10., 400, room, t.muted)?.keyed(S + 171);
    let mut parts: Parts = vec![(0, 0, title), (w - note.size().0, 2, note)];
    let empty_text = match found {
        None => Some("Looking\u{2026}"),
        Some([]) => Some("Nothing from your play times yet"),
        Some(_) => None,
    };
    if let Some(s) = empty_text {
        let s = text(ui, s, 12., 400, w, t.muted)?.keyed(S + 172 + usize::from(found.is_some()));
        parts.push((0, MOMENT_TOP + mid(mh, s.size().1), s));
    }
    for (i, m) in found
        .unwrap_or_default()
        .iter()
        .take(crate::moments::MOST)
        .enumerate()
    {
        let id = MOMENT + i;
        let mut inside: Parts = vec![(
            0,
            0,
            art(ui, t, Some(&m.thumb), "", mw, mh, id, false, false)?,
        )];
        if m.clip {
            let mark = round_icon(ui, S + 190 + i, '\u{e768}', 20, 0x8c000000, 0xffffffff, 9.)?;
            inside.push((mid(mw, 20), mid(mh, 20), mark));
        }
        // Never the file's name.
        let kind = if m.clip { "Clip" } else { "Screenshot" };
        let name = match ago(m.at, v.now) {
            Some(when) => format!("{kind}, {}", when.to_lowercase()),
            None => kind.into(),
        };
        parts.push((
            i as u32 * (mw + 7),
            MOMENT_TOP,
            empty(mw, mh)?
                .keyed(id)
                .accessible(&name, glass_ui::Role::Button)
                .with_children(inside)?,
        ));
        keys.push(id);
    }
    Ok(empty(w, MOMENT_TOP + mh)?
        .keyed(S + 174)
        .with_children(parts)?)
}
// Wrap at a directory boundary when possible. Measure the actual glyphs
// (including non-Latin paths), not UTF-8 bytes or a fixed character count.
// At most `most` lines; the last one takes the rest.
fn launch_path<'a>(ui: &Ui, mut path: &'a str, most: usize) -> Result<Vec<&'a str>> {
    let mut lines = Vec::new();
    while !path.is_empty() && lines.len() + 1 < most {
        let mut end = path.floor_char_boundary(path.len().min(384));
        if text(ui, &path[..end], 12., 400, 8192, 0xffffffff)?.size().0 > 398 {
            let mut lo = 0;
            while lo + 1 < end {
                let mid = usize::midpoint(lo, end);
                let n = path.floor_char_boundary(mid);
                if text(ui, &path[..n], 12., 400, 8192, 0xffffffff)?.size().0 <= 398 {
                    lo = mid;
                } else {
                    end = mid;
                }
            }
            end = path.floor_char_boundary(lo).max(path.ceil_char_boundary(1));
            if let Some(i) = path[..end].rfind(['\\', '/'])
                && i >= end / 2
            {
                end = i + 1;
            }
        }
        lines.push(&path[..end]);
        path = &path[end..];
    }
    if !path.is_empty() {
        lines.push(path);
    }
    Ok(lines)
}

pub fn game(ui: &Ui, t: &Theme, v: &GameView) -> Result<(Node, Vec<usize>)> {
    const SW: u32 = 480;
    const GW: u32 = SW - 48;
    const RH: u32 = 40;
    let g = v.title;
    let mut p: Parts = vec![(
        24,
        24,
        if v.flown {
            empty(72, 108)?.keyed(SHEET_COVER)
        } else {
            art(ui, t, v.cover, &g.name, 72, 108, SHEET_COVER, false, false)?
        },
    )];
    p.push((
        112,
        26,
        text(ui, &g.name, 20., 600, SW - 136, t.ink)?.keyed(S + 121),
    ));
    let week = if g.week > 0 {
        format!(
            "  ·  {} this week",
            duration(g.week).trim_end_matches(" played")
        )
    } else {
        String::new()
    };
    p.push((
        112,
        58,
        text(
            ui,
            &format!("{}{week}", duration(g.minutes)),
            12.,
            400,
            SW - 136,
            t.muted,
        )?
        .keyed(S + 122),
    ));
    let last = ago(g.last, v.now).map_or("Never started from Games".into(), |a| {
        format!("Last played {}", a.to_lowercase())
    });
    p.push((
        112,
        76,
        text(ui, &last, 12., 400, SW - 136, t.muted)?.keyed(S + 123),
    ));
    let (play, pw) = if v.getting {
        (GETTING, 128)
    } else {
        ("Play", 96)
    };
    p.push((
        112,
        100,
        button(ui, t, PLAY_NOW, play, pw, 32, Kind::Primary)?,
    ));
    p.push((
        124 + pw,
        100,
        button(
            ui,
            t,
            PIN,
            if v.pinned {
                "Unpin fallback cover"
            } else {
                "Pin as fallback cover"
            },
            188,
            32,
            Kind::Secondary,
        )?,
    ));
    let mut keys = vec![PLAY_NOW, PIN, OK, FAV, HIDE, CHOOSE_COVER, CHOOSE_BANNER];
    let options = if v.takes_options {
        keys.push(ARGS);
        right(
            GW,
            field(ui, t, ARGS, v.args, "None", 232, 30, v.focus)?,
            RH,
        )
    } else {
        right(
            GW,
            text(ui, "Set in its shortcut", 13., 400, 232, t.muted)?.keyed(S + 124),
            RH,
        )
    };
    let rows = vec![
        vec![
            row_label(ui, t, "Favourite", S + 125, RH, 200)?,
            right(GW, switch(t, FAV, g.fav)?, RH),
        ],
        vec![
            row_label(ui, t, "Hide from Games", S + 126, RH, 200)?,
            right(GW, switch(t, HIDE, g.hidden)?, RH),
        ],
        vec![
            row_label(ui, t, "Launch options", S + 127, RH, 160)?,
            options,
        ],
        vec![
            row_label(ui, t, "Artwork", S + 129, RH, 200)?,
            right(
                GW,
                empty(184, 28)?.keyed(S + 86).with_children(vec![
                    (
                        0,
                        0,
                        button(ui, t, CHOOSE_COVER, "Cover…", 88, 28, Kind::Secondary)?,
                    ),
                    (
                        96,
                        0,
                        button(ui, t, CHOOSE_BANNER, "Banner…", 88, 28, Kind::Secondary)?,
                    ),
                ])?,
                RH,
            ),
        ],
    ];
    let (source, file, path) = g.launch_info();
    // Two lines beside the row: a taller sheet has no room for the cover's flight.
    let lines = launch_path(ui, path, if v.moments.is_some() { 2 } else { 8 })?;
    let height = 48 + lines.len() as u32 * 18;
    let extra = height + 12 + if v.moments.is_some() { 76 } else { 0 };
    let mut info = vec![
        (16, 12, text(ui, file, 13., 600, 252, t.ink)?.keyed(S + 151)),
        right(
            GW,
            text(ui, source, 12., 400, 136, t.muted)?.keyed(S + 152),
            42,
        ),
    ];
    for (i, line) in lines.iter().enumerate() {
        info.push((
            16,
            34 + i as u32 * 18,
            text(ui, line, 12., 400, GW - 32, t.muted)?.keyed(S + 153 + i),
        ));
    }
    p.push((
        24,
        152,
        rect(GW, height, t.group, 15.)?
            .keyed(S + 150)
            .with_children(info)?,
    ));
    if let Some(found) = v.moments {
        p.push((
            24,
            // 10 above and below the row.
            162 + height,
            moments_row(ui, t, GW, v, found, &mut keys)?,
        ));
    }
    p.push((24, 152 + extra, group(t, GW, rows, S + 130, RH)?));
    let mut when = vec![(
        16,
        10,
        text(ui, "When you play", 13., 400, 280, t.ink)?.keyed(S + 128),
    )];
    for (i, line) in v.when.iter().enumerate() {
        when.push((
            16,
            30 + 17 * i as u32,
            text(ui, line, 12., 400, GW - 128, t.muted)?.keyed(S + 131 + i),
        ));
    }
    let wh = 38 + 17 * v.when.len() as u32;
    if v.change {
        keys.push(CHANGE);
        when.push(right(
            GW,
            button(ui, t, CHANGE, "Change", 80, 28, Kind::Secondary)?,
            wh,
        ));
    }
    p.push((
        24,
        324 + extra,
        rect(GW, wh, t.group, 12.)?
            .keyed(S + 207)
            .with_children(when)?,
    ));
    let foot = 340 + extra + wh;
    if g.is_manual() {
        p.push((
            16,
            foot,
            button(ui, t, REMOVE, "Remove game", 120, 32, Kind::Danger)?,
        ));
        keys.push(REMOVE);
        p.push((
            144,
            foot,
            button(ui, t, EDIT, "Edit\u{2026}", 72, 32, Kind::Secondary)?,
        ));
        keys.push(EDIT);
        if g.program_folder().is_some() {
            p.push((
                224,
                foot,
                button(ui, t, OPEN_FOLDER, "Open folder", 104, 32, Kind::Secondary)?,
            ));
            keys.push(OPEN_FOLDER);
        }
    }
    p.push((
        SW - 24 - 88,
        foot,
        button(ui, t, OK, "Done", 88, 32, Kind::Primary)?,
    ));
    Ok((page(t, SW, foot + 56, p, S + 205)?, keys))
}
/// A sheet whose content is one page (`key`): it slides when another page takes its place on
/// the same glass, 100 ms out and 220 ms in.
fn page(t: &Theme, w: u32, h: u32, parts: Parts, key: usize) -> Result<Node> {
    let content = (empty(w, h)?.keyed(key).with_children(parts)?)
        .entering(Appear {
            ms: 220.,
            offset: [16., 0.],
            scale: 1.,
            ..Appear::ENTER
        })
        .leaving(Appear {
            ms: 100.,
            offset: [-8., 0.],
            scale: 1.,
            ..Appear::EXIT
        });
    sheet(t, w, h, vec![(0, 0, content)])
}
pub struct ProfileView<'a> {
    pub name: &'a str,
    pub profile: &'a Profile,
    /// The side shown: 0 plugged in, 1 on battery.
    pub on: usize,
    /// ModePicker's modes for this PC (G-Helper's Work and Max Battery only when set up).
    pub plans: &'a [(u8, String)],
    /// The refresh rates on offer.
    pub rates: &'a [u16],
    pub note: &'a str,
}
/// The FPS cap's own line: what keeps it from working, if anything does.
pub fn cap_note(side: &Side, known: bool, admin: bool) -> &'static str {
    match side.cap {
        Some(_) if side.gpu == Some(0) => "No FPS cap in Eco: only the RTX can hold it.",
        Some(_) if admin => "NVIDIA lets only an administrator set the FPS cap, so it stays off.",
        Some(_) if !known => "The cap starts with the next launch: Games learns the program first.",
        _ => "The FPS cap needs the RTX. The GPU on Leave goes along with the mode.",
    }
}
/// The second page of a game's sheet: what it sets while it runs, plugged in and on battery.
pub fn profile(ui: &Ui, t: &Theme, v: &ProfileView) -> Result<Built> {
    const SW: u32 = 480;
    const GW: u32 = SW - 48;
    let side = &v.profile[v.on];
    let mut p = heading(ui, t, "When you play", v.name, SW)?;
    p.push((
        24,
        78,
        segmented(
            ui,
            t,
            ON,
            &["Plugged in", "On battery"],
            v.on,
            (GW - 6) / 2,
            32,
        )?,
    ));
    let mut keys = vec![ON, ON + 1, SAME, PLAN_OK];
    let mut values: Parts = vec![];
    let base = value(v.on, 0);
    let at = |i: Option<usize>| i.map_or(0, |i| i + 1);
    let leave = |rest: Vec<String>| [vec!["Leave".to_owned()], rest].concat();
    let rows = [
        (
            "Power mode",
            leave(v.plans.iter().map(|p| p.1.clone()).collect()),
            at((v.plans.iter()).position(|p| Some(p.0) == side.mode)),
            [0, 0, GW],
        ),
        (
            "FPS cap",
            leave(CAPS.iter().map(ToString::to_string).collect()),
            at(CAPS.iter().position(|c| Some(*c) == side.cap)),
            [0, 62, GW],
        ),
        (
            "Refresh rate",
            leave(v.rates.iter().map(ToString::to_string).collect()),
            at(v.rates.iter().position(|r| *r == side.hz)),
            [0, 124, 210],
        ),
        (
            "GPU",
            leave(vec!["Eco".into(), "Standard".into()]),
            at(side.gpu.map(usize::from)),
            [222, 124, 210],
        ),
    ];
    for (i, (name, labels, sel, [x, y, w])) in rows.into_iter().enumerate() {
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let id = value(v.on, i);
        keys.extend((0..labels.len()).map(|n| id + n));
        values.push((
            x + 4,
            y,
            text(ui, name, 12., 600, 200, t.muted)?.keyed(base + 70 + i),
        ));
        let seg = (w - 6) / labels.len() as u32;
        values.push((x, y + 20, segmented(ui, t, id, &labels, sel, seg, 30)?));
    }
    values.push((
        4,
        186,
        text(ui, "Lid light", 12., 600, 200, t.muted)?.keyed(base + 74),
    ));
    const COLS: usize = 5;
    let id = value(v.on, 4);
    for i in 0..LIDS {
        let on = usize::from(side.lid) == i;
        let name = lid_name(i as u16);
        let (fill, ink) = if on {
            (t.accent, 0xffffffff)
        } else {
            (t.control, t.ink)
        };
        let label = text(ui, name, 11., if on { 600 } else { 500 }, 78, ink)?;
        let label = label.keyed((id + i) | DECOR);
        let (lw, lh) = label.size();
        values.push((
            (i % COLS) as u32 * 87,
            206 + (i / COLS) as u32 * 31,
            rect(84, 26, fill, 13.)?
                .keyed(id + i)
                .accessible(name, glass_ui::Role::Button)
                .with_children(vec![(mid(84, lw), mid(26, lh), label)])?,
        ));
        keys.push(id + i);
    }
    let vh = 206 + LIDS.div_ceil(COLS) as u32 * 31;
    for (i, note) in [
        v.note,
        "Only for games started here. It all goes back when the game quits.",
    ]
    .into_iter()
    .enumerate()
    {
        values.push((
            4,
            vh + 6 + 17 * i as u32,
            text(ui, note, 11., 400, GW - 8, t.muted)?.keyed(base + 75 + i),
        ));
    }
    let vh = vh + 42;
    // The other side's set takes this one's place: a plain crossfade.
    let fade = Appear {
        ms: 150.,
        offset: [0.; 2],
        scale: 1.,
        ..Appear::ENTER
    };
    p.push((
        24,
        122,
        empty(GW, vh)?
            .keyed(base + 90)
            .with_children(values)?
            .entering(fade)
            .leaving(Appear {
                curve: glass_ui::Curve::Leave,
                ..fade
            }),
    ));
    let foot = 122 + vh + 12;
    let same = ["Use the same on battery", "Use the same plugged in"][v.on];
    p.push((
        24,
        foot,
        button(ui, t, SAME, same, 188, 32, Kind::Secondary)?,
    ));
    p.push((
        SW - 24 - 88,
        foot,
        button(ui, t, PLAN_OK, "Done", 88, 32, Kind::Primary)?,
    ));
    Ok((page(t, SW, foot + 56, p, S + 206)?, keys))
}
/// The game sheet's two pages share only their glass: a control on both would be handed over,
/// and the new page would wait for it.
#[test]
fn a_games_two_pages_share_no_control() -> Result<()> {
    fn ids(n: &Node, out: &mut Vec<usize>) {
        out.extend(n.key());
        n.children().iter().for_each(|c| ids(c, out));
    }
    let ui = Ui::new_proof()?;
    let t = Theme::new(0xff101010, 0, false);
    let g = Title {
        key: "manual:example".into(),
        name: "Example game".into(),
        location: r"C:\Games\Example\Example.exe".into(),
        ..Default::default()
    };
    let (first, first_keys) = game(
        &ui,
        &t,
        &GameView {
            title: &g,
            cover: None,
            pinned: false,
            args: "",
            focus: false,
            takes_options: true,
            when: &["Nothing changes".into()],
            change: true,
            getting: false,
            now: 0,
            flown: false,
            moments: None,
        },
    )?;
    let (second, second_keys) = profile(
        &ui,
        &t,
        &ProfileView {
            name: &g.name,
            profile: &Profile::default(),
            on: 0,
            plans: &[(0, "Gaming".into())],
            rates: &[60, 120],
            note: "",
        },
    )?;
    assert!(first_keys.contains(&OK) && second_keys.contains(&PLAN_OK));
    assert!(!first_keys.iter().any(|k| second_keys.contains(k)));
    let (mut a, mut b) = (vec![], vec![]);
    ids(&first, &mut a);
    ids(&second, &mut b);
    a.retain(|k| b.contains(k));
    assert!(a.iter().all(|k| k & !DECOR == PANEL), "{a:?}");
    Ok(())
}
#[test]
fn launch_details_at_double_scale() -> Result<()> {
    let ui = Ui::new_proof()?;
    let _com = glass_sys::status::Worker::new();
    let g = Title {
        key: "manual:example".into(),
        name: "Example game".into(),
        location: r"C:\Games\Example game\Game files\Content\Windows\Binaries\Win64\Example-Win64-Shipping.exe".into(),
        ..Default::default()
    };
    for path in [&g.location, &"游戏".repeat(120)] {
        let lines = launch_path(&ui, path, 8)?;
        assert_eq!(lines.concat(), *path);
        assert!(lines.len() > 1);
    }
    for (name, tone) in [("light", 0xfffafafa), ("dark", 0xff101010)] {
        let (sheet, keys) = game(
            &ui,
            &Theme::new(tone, 0, false),
            &GameView {
                title: &g,
                cover: None,
                pinned: false,
                args: "",
                focus: false,
                takes_options: true,
                when: &["Plugged in: Turbo".into(), "On battery: Silent".into()],
                change: true,
                getting: true,
                now: 0,
                flown: false,
                moments: None,
            },
        )?;
        assert!(keys.contains(&PLAY_NOW) && keys.contains(&OK) && keys.contains(&REMOVE));
        let (w, h) = sheet.size();
        assert!(h <= H);
        if let Some(dir) = std::env::var_os("GAME_SOURCE_PROOF") {
            glass_ui::diagnostics::png(
                &std::path::PathBuf::from(dir).join(format!("game-info-{name}.png")),
                w * 2,
                h * 2,
                ui.offscreen(&sheet, 200)?,
            )?;
        }
    }
    Ok(())
}
#[test]
#[ignore = "read-only user game metadata, no launches, logs or pictures of personal paths"]
fn owner_launch_info() -> Result<()> {
    let dir = crate::session::dir().ok_or("no games profile")?;
    let games = crate::model::Prefs::open(&dir, None)?.manual();
    assert!(!games.is_empty());
    let ui = Ui::new_proof()?;
    let mut direct = 0;
    for g in &games {
        let (_, _, path) = g.launch_info();
        if g.program_folder().is_some() {
            direct += 1;
            assert!(path == crate::model::launch_target(g, "").0);
        }
        let lines = launch_path(&ui, path, 8)?;
        assert!(lines.concat() == path);
        for line in lines {
            assert!(text(&ui, line, 12., 400, 8192, 0xffffffff)?.size().0 <= 400);
        }
        let (sheet, _) = game(
            &ui,
            &Theme::new(0xfffafafa, 0, false),
            &GameView {
                title: g,
                cover: None,
                pinned: false,
                args: "",
                focus: false,
                takes_options: g.takes_options(),
                when: &[],
                change: false,
                getting: false,
                now: 0,
                flown: false,
                moments: None,
            },
        )?;
        assert!(sheet.size().1 <= H);
        drop(ui.offscreen(&sheet, 200)?);
    }
    eprintln!("manual count={} direct={direct}", games.len());
    Ok(())
}
pub const LEARN_ADD: usize = 2;
pub const LEARN_LATER: usize = 3;
pub const LEARN_NEVER: usize = 4;
/// Learn from play: its own small glass card, offered once the game has closed.
pub fn learn_prompt(ui: &Ui, t: &Theme, name: &str, minutes: u32) -> Result<(Node, Vec<usize>)> {
    const PW: u32 = 360;
    let title = text(
        ui,
        &format!("Add “{name}” to Games?"),
        14.,
        600,
        PW - 84,
        t.ink,
    )?
    .keyed(10);
    let a = text(
        ui,
        &format!("You played it for {minutes} minutes."),
        12.,
        400,
        PW - 84,
        t.muted,
    )?
    .keyed(11);
    let b = text(
        ui,
        "It isn't in your library yet.",
        12.,
        400,
        PW - 84,
        t.muted,
    )?
    .keyed(12);
    let parts = vec![
        (
            16,
            16,
            round_icon(ui, 13, '\u{e7fc}', 40, t.accent, 0xffffffff, 18.)?,
        ),
        (68, 16, title),
        (68, 39, a),
        (68, 56, b),
        (
            60,
            88,
            button(ui, t, LEARN_NEVER, "Never", 72, 32, Kind::Plain)?,
        ),
        (
            PW - 16 - 80 - 8 - 88,
            88,
            button(ui, t, LEARN_LATER, "Not now", 88, 32, Kind::Secondary)?,
        ),
        (
            PW - 16 - 80,
            88,
            button(ui, t, LEARN_ADD, "Add", 80, 32, Kind::Primary)?,
        ),
    ];
    Ok((
        glass(t, PW, 136, ROOT, 20., t.tint())?.with_children(parts)?,
        vec![LEARN_ADD, LEARN_LATER, LEARN_NEVER],
    ))
}

#[test]
fn mono_favourite_star_is_white() -> Result<()> {
    use glass_sys::tint;
    fn inks(n: &Node, out: &mut Vec<u32>) {
        if let Paint::Text { argb, .. } = n.paint() {
            out.push(*argb);
        }
        n.children().iter().for_each(|c| inks(c, out));
    }
    let ui = Ui::new_proof()?;
    let title = Title {
        key: "manual:example".into(),
        name: "Example game".into(),
        fav: true,
        ..Default::default()
    };
    let g = Grid {
        compact: false,
        pinned: "",
        titles: &[&title],
        counts: [1, 1, 0],
        sort: Sort::default(),
        filter: Filter::default(),
        now: 0,
        cover: &|_| None,
        loading: &|_| false,
        looking: false,
        play: &|_| false,
        rows: 0..1,
        recent: &[],
        banner: None,
        problem: "",
        getting: None,
        query: "",
        flying: None,
    };
    let gold = || -> Result<bool> {
        let mut all = vec![];
        inks(
            &card_node(&ui, &Theme::new(0xff101010, 0, false), &g, 0, &title)?,
            &mut all,
        );
        Ok(all.contains(&0xffffd60a))
    };
    assert!(gold()?);
    tint::force_switches(Some(tint::MONO));
    let left = gold()?;
    tint::force_switches(None);
    assert!(!left);
    Ok(())
}

#[test]
fn chooser_and_game_sheet_fit_at_double_scale() -> Result<()> {
    let ui = Ui::new_proof()?;
    let _com = glass_sys::status::Worker::new();
    let t = Theme::new(0xff101010, 0, false);
    let note = (
        "Couldn't load artwork from SteamGridDB.",
        "Check your connection or key, or choose a file.",
    );
    let tiles: Vec<Bitmap> = (0..8).map(|i| crate::art::cover(i, 328, 66, 12.)).collect();
    for (wide, options) in [(true, &tiles[..]), (true, &[]), (false, &[])] {
        let note = if options.is_empty() { note } else { ("", "") };
        let (sheet, keys) = covers(&ui, &t, "Example game", options, 1, wide, note, "")?;
        let (w, h) = sheet.size();
        assert_eq!(w, if wide { 720 } else { 480 });
        assert!(w <= W && h <= H);
        assert_eq!(crate::pictures::check(&sheet, ""), None);
        proof(&ui, &sheet, &format!("chooser-{wide}-{}", options.len()))?;
        let mut texts = 0;
        let mut sizes = vec![];
        walk(&sheet, &mut |n| {
            if matches!(n.paint(), Paint::Text { .. }) {
                texts += 1;
            }
            if matches!(n.paint(), Paint::Image { .. }) {
                sizes.push(n.size());
            }
        });
        // Title, subtitle and four buttons; then the tick, or the two note lines.
        assert_eq!(texts, if options.is_empty() { 8 } else { 7 });
        assert_eq!(sizes, vec![(328, 66); options.len()]);
        assert_eq!(
            keys.iter()
                .filter(|k| (OPTION..OPTION + 8).contains(k))
                .count(),
            options.len()
        );
    }
    let g = Title {
        key: "manual:example".into(),
        name: "Example game".into(),
        location: r"C:\Games\Example.exe".into(),
        ..Default::default()
    };
    let (sheet, keys) = game(
        &ui,
        &t,
        &GameView {
            title: &g,
            cover: None,
            pinned: false,
            args: "",
            focus: false,
            takes_options: true,
            when: &["Nothing changes".into()],
            change: true,
            getting: false,
            now: 0,
            flown: false,
            moments: None,
        },
    )?;
    assert!(
        keys.contains(&CHOOSE_COVER) && keys.contains(&CHANGE) && keys.contains(&CHOOSE_BANNER)
    );
    assert_eq!(crate::pictures::check(&sheet, ""), None);
    proof(&ui, &sheet, "game-artwork-row")?;
    Ok(())
}
/// Both pages of a game's sheet, on a light and a dark wallpaper: every word whole, every
/// choice reachable, the two sides on their own ids, six modes in one row.
#[test]
fn a_profile_page_fits_and_every_choice_can_be_clicked() -> Result<()> {
    let ui = Ui::new_proof()?;
    let plans = crate::pictures::plans();
    let full = Side {
        mode: Some(1),
        gpu: Some(0),
        hz: 120,
        cap: Some(90),
        lid: 6,
    };
    let sides = [full, Side::default()];
    for (tone, shade) in [(0xfffafafa, "light"), (0xff101010, "dark")] {
        let t = Theme::new(tone, 0, false);
        for on in [0, 1] {
            let v = ProfileView {
                name: "Example game",
                profile: &sides,
                on,
                plans: &plans,
                rates: &[60, 120],
                note: cap_note(&sides[on], true, false),
            };
            let (sheet, keys) = profile(&ui, &t, &v)?;
            let (w, h) = sheet.size();
            assert!(w <= W && h <= 652, "{h}");
            assert_eq!(crate::pictures::check(&sheet, ""), None);
            for k in &keys {
                assert!(sheet.rect_of(*k).is_some(), "{k}");
            }
            let values: Vec<_> = keys.iter().filter_map(|k| picked(*k)).collect();
            assert!(values.iter().all(|v| v.0 == on));
            let most = |row| values.iter().filter(|v| v.1 == row).map(|v| v.2).max();
            assert_eq!([0, 1, 2, 3, 4].map(most), [5, 5, 2, 2, LIDS - 1].map(Some));
            proof(&ui, &sheet, &format!("profile-{on}-{shade}"))?;
            let px = ui.offscreen(&sheet, 100)?;
            assert_eq!(px.len(), (w * h * 4) as usize);
        }
    }
    let capped = |gpu, known, admin| {
        let side = Side {
            gpu,
            cap: Some(60),
            ..Side::default()
        };
        cap_note(&side, known, admin)
    };
    // Every line fits: the page was checked with only two of them.
    for note in [
        capped(None, true, true),
        capped(None, false, false),
        capped(Some(0), true, false),
        capped(None, true, false),
    ] {
        let whole = text(&ui, note, 11., 400, 8192, 0xffffffff)?.size().0;
        assert!(whole <= 424, "{whole}: {note}");
    }
    assert_eq!((picked(CHANGE), picked(VALUES_END)), (None, None));
    assert!(text(&ui, GETTING, 13., 600, 8192, 0xffffffff)?.size().0 <= 112);
    Ok(())
}
#[test]
fn a_games_page_shows_its_captures_and_still_fits() -> Result<()> {
    let ui = Ui::new_proof()?;
    let shot = |i: usize| Moment {
        path: format!(r"C:\Private\secret-{i}.png").into(),
        at: 1_000_000 - 90_000 * i as u64,
        clip: i == 1,
        thumb: crate::art::cover(i, MOMENT_SIZE[0] * 2, MOMENT_SIZE[1] * 2, 16.),
    };
    let list: Vec<Moment> = (0..6).map(shot).collect();
    for (key, path) in [
        ("steam:7", String::new()),
        (
            "manual:a",
            format!(r"C:\Games\{}\a.exe", "long name ".repeat(60)),
        ),
    ] {
        let g = Title {
            key: key.into(),
            name: "Example game".into(),
            location: path,
            ..Default::default()
        };
        let note = moments_note(key == "steam:7");
        let whole = text(&ui, note, 10., 400, 8192, 0xffffffff)?.size().0;
        let title = text(&ui, "From this game", 12., 600, 120, 0xffffffff)?
            .size()
            .0;
        assert!(whole + title + 8 <= 432, "the note is cut: {whole}");
        for (name, moments) in [
            ("looking", None),
            ("none", Some(&list[..0])),
            ("full", Some(&list[..])),
        ] {
            for tone in [0xfffafafa, 0xff101010] {
                let view = GameView {
                    title: &g,
                    cover: None,
                    pinned: false,
                    args: "",
                    focus: false,
                    takes_options: true,
                    when: &["Plugged in: Turbo".into(), "On battery: Silent".into()],
                    change: true,
                    getting: false,
                    now: 1_000_000,
                    flown: false,
                    moments: Some(moments),
                };
                let (sheet, keys) = game(&ui, &Theme::new(tone, 0, false), &view)?;
                // Or the cover has no room to fly in (`plan_flight`).
                assert!(sheet.size().1 <= 652, "{}", sheet.size().1);
                // The long path's last line is cut on purpose; its file name is above it.
                if key == "steam:7" {
                    assert_eq!(crate::pictures::check(&sheet, ""), None);
                }
                let shown = (MOMENT..MOMENT + 6)
                    .filter(|k| keys.contains(k) && sheet.rect_of(*k).is_some());
                assert_eq!(shown.count(), moments.map_or(0, <[_]>::len));
                proof(
                    &ui,
                    &sheet,
                    &format!("game-moments-{name}-{}-{tone:x}", &key[..5]),
                )?;
            }
        }
    }
    Ok(())
}
/// Draws offscreen at 200 %; with `GAME_SOURCE_PROOF` set, also saves the flat picture there.
#[cfg(test)]
fn proof(ui: &Ui, sheet: &Node, name: &str) -> Result<()> {
    let px = ui.offscreen(sheet, 200)?;
    if let Some(dir) = std::env::var_os("GAME_SOURCE_PROOF") {
        let (w, h) = sheet.size();
        let path = std::path::PathBuf::from(dir).join(format!("{name}.png"));
        glass_ui::diagnostics::png(&path, w * 2, h * 2, px)?;
    }
    Ok(())
}
#[cfg(test)]
fn walk(n: &Node, f: &mut dyn FnMut(&Node)) {
    f(n);
    n.children().iter().for_each(|c| walk(c, f));
}
#[test]
fn cards_and_dialogs_thin_with_the_glass() {
    use glass_sys::tint;
    for (tone, designed) in [
        (0xfffafafa, [0xb0ffffff, 0xd9ffffff, 0xf5f6f7fa]),
        (0xff101010, [0x14ffffff, 0x1fffffff, 0xf7222630]),
    ] {
        let at = |g| {
            tint::force_liquid(Some(g));
            let t = Theme::new(tone, 0, false);
            tint::force_liquid(None);
            [t.group, t.field, t.sheet]
        };
        assert_eq!(at(0), designed, "as designed when frosted");
        for g in [50, 100] {
            let thin = designed.map(|c| glass_ui::inner(c, g));
            let [group, field, sheet] = at(g);
            assert_eq!([group, field], [thin[0], thin[1]], "{g}");
            // A dialog over text keeps a body.
            assert_eq!(sheet >> 24, (thin[2] >> 24).max(160), "{g}");
        }
        assert!(at(100)[1] >> 24 < designed[1] >> 24);
    }
}
/// The native box is one opaque colour: the field round it is the same while it is up.
#[test]
fn a_field_being_edited_is_the_box_s_own_colour() -> Result<()> {
    let ui = Ui::new_proof()?;
    glass_sys::tint::force_liquid(Some(100));
    let t = Theme::new(0xffffffff, 0, false);
    let fill = |focus| match field(&ui, &t, FIELD, "", "Name", 200, 36, focus)?.paint() {
        Paint::Rect { argb, .. } => Ok::<u32, Box<dyn std::error::Error>>(*argb),
        _ => Ok(0),
    };
    let (still, edited) = (fill(false)?, fill(true)?);
    glass_sys::tint::force_liquid(None);
    assert_eq!((still, edited), (t.field, t.edit_box()));
    assert_eq!(edited >> 24, 0xff);
    Ok(())
}
#[test]
fn a_dialog_lays_its_body_on_the_glass() -> Result<()> {
    let t = Theme::new(0xff101010, 0, false);
    let n = sheet(&t, 300, 200, vec![])?;
    let Paint::Rect { argb, .. } = n.children()[0].paint() else {
        panic!("body")
    };
    assert_eq!((*argb, n.children()[0].size()), (t.sheet, (300, 200)));
    Ok(())
}
/// Words on the plate and its cards, over a black and a white window, at every glass value.
#[test]
fn words_read_on_clear_glass() {
    use glass_sys::tint;
    use glass_ui::over;
    let light = |c| glass_core::luminance(c) + 0.05;
    for tone in [0xfffafafa, 0xff101010] {
        for g in [0, 40, 50, 100] {
            let strength = u32::from(glass_ui::plate_alpha(g, false));
            tint::force_liquid(Some(g));
            let t = Theme::new(tone, 0, false);
            let fill = glass_core::glass_fill(t.wash, t.tone, t.frosted) & 0xffffff;
            // The halo glass-ui bakes round words on glass, opposite to the ink.
            let halo = if t.light { 0xffffff } else { 0 } | u32::from(glass_ui::halo_shade()) << 24;
            for window in [0xff000000, 0xffffffff] {
                let plate = over(fill | strength << 24, window);
                for surface in [plate, over(t.group, plate), over(t.field, plate)] {
                    let back = light(over(halo, surface));
                    for ink in [t.ink, t.muted] {
                        let ink = light(ink);
                        assert!(
                            ink.max(back) / ink.min(back) >= 4.5,
                            "{tone:x} {g} {window:x}"
                        );
                    }
                }
            }
        }
    }
    tint::force_liquid(None);
}
