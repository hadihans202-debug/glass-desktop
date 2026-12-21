//! Retained trees for the Games window, its sheets and the learn-from-play prompt.
//! 8-pt grid, one type scale (26 / 17 / 13 / 12 / 11), the bar's glass and tint table.
use crate::{
    art::Bitmap,
    model::{Filter, Sort, Title, ago, duration},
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
pub const ADD: usize = 4;
pub const GEAR: usize = 5;
pub const SORT: usize = 6; // 6..=8
pub const CHIP: usize = 10; // 10..=12
pub const LAYOUT: usize = 15;
pub const LIST_ROW: u32 = 60;
pub const PIN: usize = S + 70;
pub const EMPTY_ADD: usize = 16;
/// "Continue playing" pills, 24..=26 (27: its label).
pub const RECENT: usize = 24;
pub const HERO_PLAY: usize = 36;
pub const HERO_PLAN: usize = 37;
pub const HERO_W: u32 = W - 64;
pub const HERO_H: u32 = 196;
const HERO_GAP: u32 = 20;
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
pub const S: usize = 40_010;
pub const CANCEL: usize = S;
pub const OK: usize = S + 1;
pub const RESET: usize = S + 2;
pub const CHOOSE_FILE: usize = S + 3;
pub const CHOOSE_COVER: usize = S + 4;
pub const PLAY_NOW: usize = S + 5;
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
pub const FORGET: usize = S + 50;
pub const FAV: usize = S + 60;
pub const HIDE: usize = S + 61;
pub const ARGS: usize = S + 62;
pub const PLAN: usize = S + 63; // None + up to five modes: ..+5
pub const REMOVE: usize = S + 69;
const DECOR: usize = 1 << 40;
pub fn card(i: usize) -> usize {
    CARD + STRIDE * i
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
                muted: 0xff545a66,
                faint: 0x1c18203a,
                control: 0x1a1c2a44,
                selected: 0xf2ffffff,
                accent: 0xff0a6cd8,
                sheet: 0xf5f6f7fa,
                group: 0xb0ffffff,
                field: 0xd9ffffff,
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
                muted: 0xffbfc4cf,
                faint: 0x22ffffff,
                control: 0x1fffffff,
                selected: 0x47ffffff,
                accent: 0xff2a7de1,
                sheet: 0xf7222630,
                group: 0x14ffffff,
                field: 0x1fffffff,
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
    .readable_tint()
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
        Kind::Plain => (0, t.accent),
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
/// A segmented control. The selected pill is one keyed layer, so a change glides (FLIP).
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
    let mut parts: Parts = vec![(
        3 + seg * selected as u32,
        3,
        rect(seg, h - 6, t.selected, (h - 6) as f32 / 2.)?.keyed(base | DECOR | 1 << 39),
    )];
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
        .keyed((base + i) | DECOR);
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
    Ok(
        outline(w, h, t.field, if focus { t.accent } else { t.faint }, 10.)?
            .keyed(id)
            .accessible(hint, glass_ui::Role::Button)
            .with_children(parts)?,
    )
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
/// Cover or, without art, a calm placeholder with the controller glyph and the name.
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
) -> Result<Node> {
    let Some(b) = b else {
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
    /// Live windows build every play button and fade it on hover; pictures show only the hovered one.
    pub play: &'a dyn Fn(usize) -> bool,
    /// Rows that get cards (on screen, plus one); the content keeps its full height.
    pub rows: std::ops::Range<usize>,
    /// "Continue playing": the games played last (`model::recent`).
    pub recent: &'a [&'a Title],
    pub banner: Option<&'a Bitmap>,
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
    } else if let Some(cover) = (g.cover)(title) {
        // Preserve the poster ratio and the play target while wide artwork loads.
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
    parts.push((
        32,
        127,
        button(ui, t, HERO_PLAY, "▶   Play", 104, 36, Kind::Primary)?,
    ));
    keys.push(HERO_PLAY);
    if title.watchable() {
        let label = text(ui, "Set a plan", 13., 600, 122, 0xffffffff)?.keyed(35);
        parts.push((
            146,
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
        .keyed(30)
        .with_children(parts)?)
}
/// A full-width hit target, with the same activation and context actions as the grid.
/// Only the poster lifts. Scaling a whole row would push its edges outside the viewport.
fn list_node(ui: &Ui, t: &Theme, g: &Grid, i: usize, title: &Title) -> Result<Node> {
    let base = card(i);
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
    let base = card(i);
    let [cw, ch] = COVER;
    let cover = (g.cover)(title);
    let mut lift: Parts = vec![(
        0,
        0,
        art(ui, t, cover, &title.name, cw, ch, base + 2, true)?,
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
            round_icon(ui, base + 5, '\u{e735}', 24, 0x8c000000, 0xffffd60a, 12.)?,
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
    let count = text(
        ui,
        &format!("{} games", g.counts[0]),
        13.,
        400,
        160,
        t.muted,
    )?
    .keyed(14);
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
    for (i, game) in g.recent.iter().enumerate() {
        let id = RECENT + i;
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
        for (i, (w, pill)) in pills.into_iter().take(n).enumerate() {
            px += 8;
            parts.push((px, 72, pill));
            keys.push(RECENT + i);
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
                list_node(ui, t, g, i, title)?
            } else {
                card_node(ui, t, g, i, title)?
            },
        ));
        keys.push(card(i));
    }
    if g.titles.is_empty() {
        let glyph = ui.symbol('\u{e7fc}', 40., t.muted)?.keyed(17);
        let (head, body) = match g.filter {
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
        if g.filter == Filter::All {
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
    if let Some((panel, sheet_keys)) = sheet {
        let (pw, ph) = panel.size();
        parts.push((
            0,
            0,
            rect(W, H, t.scrim, RADIUS)?.keyed(SCRIM).leaving(SHEET_OUT),
        ));
        parts.push((mid(W, pw), mid(H, ph), panel));
        keys = sheet_keys;
        keys.push(SCRIM);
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
    Ok(glass(t, w, h, PANEL, 20., t.sheet)?
        .with_children(parts)?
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
/// Cover chooser: up to 8 portrait candidates, the picked one ringed and ticked.
pub fn covers(
    ui: &Ui,
    t: &Theme,
    name: &str,
    options: &[Bitmap],
    pick: usize,
) -> Result<(Node, Vec<usize>)> {
    const SW: u32 = 480;
    let n = options.len().min(8);
    let sub = if n == 0 {
        name.to_owned()
    } else {
        format!("{name}  ·  {n} covers from SteamGridDB")
    };
    let mut p = heading(ui, t, "Choose a cover", &sub, SW)?;
    let mut keys = vec![CANCEL, OK, RESET, CHOOSE_FILE];
    for (i, b) in options.iter().take(8).enumerate() {
        let id = OPTION + i;
        let mut cell: Parts = vec![(0, 0, image(b, 96, 144, id | DECOR)?)];
        if i == pick {
            for (d, r) in [(0u32, 12.), (1, 11.), (2, 10.)] {
                cell.push((
                    d,
                    d,
                    outline(96 - 2 * d, 144 - 2 * d, 0, t.accent, r)?
                        .keyed(id | DECOR | (d as usize + 1) << 36),
                ));
            }
            cell.push((
                66,
                114,
                round_icon(ui, id | 1 << 41, '\u{e73e}', 22, t.accent, 0xffffffff, 11.)?,
            ));
        }
        let (c, r) = ((i % 4) as u32, (i / 4) as u32);
        p.push((
            24 + c * 112,
            80 + r * 160,
            empty(96, 144)?.keyed(id).with_children(cell)?,
        ));
        keys.push(id);
    }
    let y = 80 + 2 * 160 + 8;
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
        SW - 24 - 112 - 8 - 96,
        y,
        button(ui, t, CANCEL, "Cancel", 96, 32, Kind::Secondary)?,
    ));
    p.push((
        SW - 24 - 112,
        y,
        button(ui, t, OK, "Use cover", 112, 32, Kind::Primary)?,
    ));
    Ok((sheet(t, SW, y + 56, p)?, keys))
}
pub struct AddView<'a> {
    pub fields: [&'a str; 3],
    pub focus: Option<usize>,
    pub cover: Option<&'a Bitmap>,
    pub found: usize,
    pub error: &'a str,
}
pub fn add_game(ui: &Ui, t: &Theme, v: &AddView) -> Result<(Node, Vec<usize>)> {
    const SW: u32 = 480;
    let mut p = heading(
        ui,
        t,
        "Add a game",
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
    p.push((24, 332, art(ui, t, v.cover, "", 48, 72, S + 96, false)?));
    let (a, b) = match v.found {
        0 => (
            "No cover yet".to_owned(),
            "One is looked up when the game is added.",
        ),
        n => (
            format!("{n} covers found on SteamGridDB"),
            "Pick one now, or later from the game's menu.",
        ),
    };
    p.push((88, 344, text(ui, &a, 13., 600, 260, t.ink)?.keyed(S + 97)));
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
        button(ui, t, OK, "Add game", 120, 32, Kind::Primary)?,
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
    pub plans: &'a [(u8, &'a str)],
    pub plan: Option<u8>,
    pub now: u64,
}
// Wrap at a directory boundary when possible. Measure the actual glyphs
// (including non-Latin paths), not UTF-8 bytes or a fixed character count.
fn launch_path<'a>(ui: &Ui, mut path: &'a str) -> Result<Vec<&'a str>> {
    let mut lines = Vec::new();
    while !path.is_empty() && lines.len() < 7 {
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
        art(ui, t, v.cover, &g.name, 72, 108, S + 120, false)?,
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
    p.push((
        112,
        100,
        button(ui, t, PLAY_NOW, "Play", 96, 32, Kind::Primary)?,
    ));
    p.push((
        220,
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
    let mut keys = vec![PLAY_NOW, PIN, OK, FAV, HIDE, CHOOSE_COVER];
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
    // ModePicker's own modes for this PC (G-Helper's Work and Max Battery only when set up);
    // "None" leaves the mode alone.
    let mut labels = vec!["None"];
    labels.extend(v.plans.iter().map(|p| p.1));
    let sel = v
        .plan
        .and_then(|id| v.plans.iter().position(|p| p.0 == id))
        .map_or(0, |i| i + 1);
    keys.extend((0..labels.len()).map(|i| PLAN + i));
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
            row_label(ui, t, "Cover", S + 129, RH, 200)?,
            right(
                GW,
                button(ui, t, CHOOSE_COVER, "Choose…", 88, 28, Kind::Secondary)?,
                RH,
            ),
        ],
    ];
    let (source, file, path) = g.launch_info();
    let lines = launch_path(ui, path)?;
    let height = 48 + lines.len() as u32 * 18;
    let extra = height + 12;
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
    p.push((24, 152 + extra, group(t, GW, rows, S + 130, RH)?));
    p.push((
        40,
        328 + extra,
        text(ui, "POWER MODE", 12., 600, 300, t.muted)?.keyed(S + 128),
    ));
    let seg = (GW - 6) / labels.len() as u32;
    p.push((
        24 + (GW - 6 - seg * labels.len() as u32) / 2,
        352 + extra,
        segmented(ui, t, PLAN, &labels, sel, seg, 32)?,
    ));
    p.push((
        40,
        392 + extra,
        text(
            ui,
            "Your mode comes back when the game quits, unless you change it yourself.",
            11.,
            400,
            GW - 16,
            t.muted,
        )?
        .keyed(S + 131),
    ));
    if g.is_manual() {
        p.push((
            16,
            424 + extra,
            button(ui, t, REMOVE, "Remove game", 120, 32, Kind::Danger)?,
        ));
        keys.push(REMOVE);
    }
    p.push((
        SW - 24 - 88,
        424 + extra,
        button(ui, t, OK, "Done", 88, 32, Kind::Primary)?,
    ));
    Ok((sheet(t, SW, 480 + extra, p)?, keys))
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
        let lines = launch_path(&ui, path)?;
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
                plans: &[
                    (1, "Silent"),
                    (2, "Gaming"),
                    (3, "Turbo"),
                    (4, "Work"),
                    (5, "Max Battery"),
                ],
                plan: None,
                now: 0,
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
        let lines = launch_path(&ui, path)?;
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
                plans: &[],
                plan: None,
                now: 0,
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
