//! Desktop right-click menu and the logo menu: one glass menu renderer.
use crate::{Act, BLUE, Frame, Look, MARGIN, Result, badge, center, rect, text};
use g14_model::lid::{self, Lid};
use glass_ui::{Node, Paint, Role, Ui};

pub const PAD: u32 = 6;
pub const ROW: u32 = 28;
pub const RADIUS: f32 = 14.;
/// Concentric with RADIUS at PAD.
const INNER_RADIUS: f32 = RADIUS - PAD as f32;
/// The padlock's shackle layer (drops on hover, the owner's pick).
pub const SHACKLE: usize = 90;
/// The little laptop that shuts its lid while Shut Down is held.
pub const LID: usize = 95;
pub const DESKTOP_WIDTH: u32 = 222;
pub const LOGO_WIDTH: u32 = 276;

pub struct Tile {
    pub glyph: char,
    pub label: &'static str,
    pub act: Act,
    pub color: Option<u32>,
    /// A second label line ("Update and" / "restart").
    pub line2: Option<&'static str>,
}
const fn tile(glyph: char, label: &'static str, act: Act, color: Option<u32>) -> Tile {
    Tile {
        glyph,
        label,
        act,
        color,
        line2: None,
    }
}
/// Restart, Shut Down and Log Out (and their update versions) need V1's 0.6 s hold.
pub const HOLD_MS: u64 = 600;
pub fn needs_hold(a: Act) -> bool {
    matches!(
        a,
        Act::Restart | Act::ShutDown | Act::LogOut | Act::UpdateRestart | Act::UpdateShutDown
    )
}
/// Press-and-hold state: completes after HOLD_MS, cancelled by an early release.
#[derive(Default)]
pub struct Hold {
    held: Option<(usize, Act, u64)>,
}
impl Hold {
    pub fn press(&mut self, key: usize, act: Act, now: u64) -> bool {
        self.held = needs_hold(act).then_some((key, act, now));
        self.held.is_some()
    }
    /// True when a hold in progress was cancelled.
    pub fn release(&mut self) -> bool {
        self.held.take().is_some()
    }
    pub fn tick(&mut self, now: u64) -> Option<Act> {
        let (_, act, t) = self.held?;
        (now.saturating_sub(t) >= HOLD_MS).then(|| {
            self.held = None;
            act
        })
    }
    pub fn key(&self) -> Option<usize> {
        self.held.map(|h| h.0)
    }
    /// The held button is Shut Down: the one with the little laptop.
    pub fn shutting(&self) -> bool {
        self.held.is_some_and(|h| shuts_down(h.1))
    }
}
fn shuts_down(a: Act) -> bool {
    matches!(a, Act::ShutDown | Act::UpdateShutDown)
}
/// Where the little laptop stands: right above Shut Down, on the empty end of the rows, clear of
/// the pointer, the words and the "Also running" line. None: this menu has no such row.
pub fn lid_at(f: &Frame) -> Option<[u32; 2]> {
    let of = |want: fn(Act) -> bool| f.hits.iter().find(|h| want(h.2)).map(|h| h.1);
    let ([x, _, w, _], row) = (of(shuts_down)?, of(|a| a == Act::LogOut)?);
    let [wide, high] = lid::SIZE;
    let right = row[0] + row[2] - wide;
    Some([
        (x + w / 2).saturating_sub(wide / 2).min(right),
        (row[1] + row[3] + 4).saturating_sub(high),
    ])
}
/// The little laptop as it stands now.
pub fn lid_picture(l: &Lid, now: u64, scale: f32) -> Result<Node> {
    let ([width, height], bgra) = l.picture(now, scale);
    let [w, h] = lid::SIZE;
    let paint = Paint::Image {
        width,
        height,
        bgra: bgra.into(),
    };
    Ok(Node::leaf(w, h, paint)?.keyed(LID))
}
/// The menu with the little laptop on its glass.
pub fn with_lid(mut f: Frame, picture: Node) -> Result<Frame> {
    let Some([x, y]) = lid_at(&f) else {
        return Ok(f);
    };
    let place = |n: &Node| (n.origin().0, n.origin().1, n.clone());
    let body = &f.tree.children()[0];
    let mut parts: crate::Parts = body.children().iter().map(place).collect();
    parts.push((x, y, picture));
    let body = body.clone().with_children(parts)?;
    f.tree = f.tree.with_children(vec![(0, 0, body)])?;
    Ok(f)
}
/// Keyboard order: the same cycle, turned so neither end is a hold item. With nothing
/// focused, Down takes the first target and Up the last: never a power button.
pub fn nav_order(f: &Frame) -> Vec<usize> {
    let n = f.hits.len();
    let hold = |i: usize| needs_hold(f.hits[i % n].2);
    let r = (0..n).find(|&r| !hold(r) && !hold(r + n - 1)).unwrap_or(0);
    (0..n).map(|i| f.hits[(r + i) % n].0).collect()
}
/// A progress ring as pixels, for pictures (live rings run on the compositor).
/// Drawn at twice its logical size so it stays crisp at 200 %.
pub fn ring(d: u32, progress: f32, argb: u32) -> Result<Node> {
    let n = d * 2;
    let r = n as f32 / 2.;
    // Stroke and centre-line radius in the doubled pixels.
    let (stroke, mid) = (5., r - 3.5);
    let mut bgra = vec![0u8; (n * n * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 + 0.5 - r, y as f32 + 0.5 - r);
            let dist = (dx * dx + dy * dy).sqrt();
            let cover = (stroke / 2. + 0.5 - (dist - mid).abs()).clamp(0., 1.);
            // Clockwise from 12 o'clock.
            let angle = (dx.atan2(-dy) / std::f32::consts::TAU).rem_euclid(1.);
            if cover <= 0. || angle > progress {
                continue;
            }
            let a = (argb >> 24) as f32 / 255. * cover;
            let i = ((y * n + x) * 4) as usize;
            let ch = |s: u32| (((argb >> s) & 255) as f32 * a) as u8;
            bgra[i..i + 4].copy_from_slice(&[ch(0), ch(8), ch(16), (a * 255.) as u8]);
        }
    }
    Ok(Node::leaf(
        d,
        d,
        Paint::Image {
            width: n,
            height: n,
            bgra: bgra.into(),
        },
    )?)
}
pub enum Item {
    Tiles(Vec<Tile>),
    /// Glyph '\0' draws the padlock.
    Row(char, &'static str, Act, bool),
    Line,
    Card(String, String),
    Bars(Vec<(&'static str, String, f32, u32)>),
    /// Muted words, never a target.
    Note(String),
}

pub fn desktop(paste: bool, stacks: bool) -> Vec<Item> {
    let mut make = vec![
        tile('\u{e8f4}', "New Folder", Act::NewFolder, None),
        tile('\u{e8a5}', "New File", Act::NewFile, None),
    ];
    if paste {
        make.push(tile('\u{e77f}', "Paste", Act::Paste, None))
    }
    vec![
        Item::Tiles(make),
        Item::Line,
        Item::Row('\u{e91b}', "Change Wallpaper…", Act::Wallpaper, false),
        Item::Row('\u{e8a9}', "Clean Up", Act::CleanUp, false),
        Item::Row('\u{e81e}', "Use Stacks", Act::Stacks, stacks),
        Item::Line,
        Item::Row('\u{eca5}', "Edit Widgets…", Act::Widgets, false),
        Item::Row('\u{e7f4}', "Display Settings…", Act::Display, false),
        Item::Row('\u{e713}', "Glass Settings…", Act::Settings, false),
    ]
}

/// `running`: what a shut down would cut off (`glass_sys::cut_off::line`), empty for no line.
pub fn logo(s: &crate::about::Specs, running: &str) -> Vec<Item> {
    let pct = |used: u64, total: u64| {
        if total == 0 {
            0.
        } else {
            (used as f32 / total as f32).clamp(0., 1.)
        }
    };
    let (disk, mem) = (
        pct(s.storage.0.saturating_sub(s.storage.1), s.storage.0),
        pct(s.memory.1, s.memory.0),
    );
    // Low battery keeps amber and red with "Colourful icons" off.
    let plain = |c| glass_sys::tint::hue(c, 0xff8e8e93);
    let mut bars = vec![
        (
            "Disk",
            format!("{:.0}%", disk * 100.),
            disk,
            plain(0xff0a84ff),
        ),
        (
            "Memory",
            format!("{:.0}%", mem * 100.),
            mem,
            plain(0xffaf52de),
        ),
    ];
    if let Some((level, charging)) = s.battery {
        let color = match level {
            0..=19 => 0xffff453a,
            20..=39 if !charging => 0xffff9f0a,
            _ => plain(0xff30c759),
        };
        bars.push(("Battery", format!("{level}%"), level as f32 / 100., color))
    }
    let mut items = vec![
        Item::Card(s.model.clone(), format!("{} · Glass V2", s.windows_short())),
        Item::Bars(bars),
        Item::Line,
        Item::Tiles(vec![
            tile('\u{e713}', "Settings", Act::Settings, Some(0xff8e8e93)),
            tile('\u{e719}', "Store", Act::Store, Some(0xff0a84ff)),
            tile('\u{e895}', "Updates", Act::Updates, Some(0xff30b158)),
            tile('\u{e9d9}', "Tasks", Act::Tasks, Some(0xffff9500)),
            tile('\u{e790}', "Glass", Act::Glass, Some(0xffaf52de)),
        ]),
        Item::Line,
        Item::Row('\u{e734}', "What's New", Act::WhatsNew, false),
        Item::Row('\u{e711}', "Force Quit…", Act::ForceQuit, false),
        Item::Row('\u{e772}', "Device Manager", Act::DeviceManager, false),
        Item::Row('\0', "Lock Screen", Act::Lock, false),
        Item::Row('\u{f3b1}', "Log Out…", Act::LogOut, false),
        Item::Line,
    ];
    if !running.is_empty() {
        items.push(Item::Note(format!("Also running: {running}")));
    }
    items.push(Item::Tiles(vec![
        tile('\u{e708}', "Sleep", Act::Sleep, None),
        if s.update_pending {
            Tile {
                line2: Some("restart"),
                ..tile('\u{e777}', "Update and", Act::UpdateRestart, None)
            }
        } else {
            tile('\u{e777}', "Restart", Act::Restart, None)
        },
        if s.update_pending {
            Tile {
                line2: Some("shut down"),
                ..tile('\u{e7e8}', "Update and", Act::UpdateShutDown, None)
            }
        } else {
            tile('\u{e7e8}', "Shut Down", Act::ShutDown, None)
        },
    ]));
    items
}

/// Right-click on a fanned file. Trash is only ever the Recycle Bin.
pub fn file(tools: bool) -> Vec<Item> {
    let mut rows = vec![
        Item::Row('\u{e8e5}', "Open", Act::Open, false),
        Item::Row('\u{ec50}', "Show in File Explorer", Act::Reveal, false),
    ];
    if tools {
        rows.push(Item::Row('\u{e8b9}', "File tools", Act::FileTools, false));
    }
    rows.extend([
        Item::Line,
        Item::Row('\u{e74d}', "Move to Recycle Bin", Act::Recycle, false),
    ]);
    rows
}
/// The File tools menu: `Act::Tool` is the row's place in the list.
pub fn tools(rows: &[glass_sys::file_tools::Pick]) -> Vec<Item> {
    use glass_sys::file_tools::Pick;
    let rows = rows.iter().enumerate();
    rows.map(|(i, r)| {
        let glyph = match r {
            Pick::Tool(_) => '\u{e8b9}',
            Pick::Group(_) => '\u{e76c}',
        };
        Item::Row(glyph, r.label(), Act::Tool(i), false)
    })
    .collect()
}
#[test]
fn a_stack_file_offers_its_tools_only_when_they_are_on() -> Result<()> {
    use glass_sys::file_tools::{Tool, menu};
    let ui = Ui::new_proof()?;
    let look = Look::new(|_| None, 0x101014);
    let acts = |items: &[Item]| -> Result<Vec<Act>> {
        let frame = render(&ui, look, items, DESKTOP_WIDTH, None)?;
        Ok(frame.hits.iter().map(|h| h.2).collect())
    };
    assert_eq!(acts(&file(false))?, [Act::Open, Act::Reveal, Act::Recycle]);
    assert_eq!(
        acts(&file(true))?,
        [Act::Open, Act::Reveal, Act::FileTools, Act::Recycle]
    );
    let offered = [Tool::Png, Tool::TurnLeft, Tool::TurnRight];
    let two = [Act::Tool(0), Act::Tool(1)];
    assert_eq!(acts(&tools(&menu(&offered, None)))?, two);
    assert_eq!(acts(&tools(&menu(&offered, Some("Turn"))))?, two);
    Ok(())
}
/// A padlock drawn from shapes so its shackle is its own layer.
fn padlock(color: u32) -> Result<Node> {
    let shackle = Node::leaf(
        8,
        9,
        Paint::Rect {
            argb: 0,
            radius: 4.,
            border: Some(color),
        },
    )?
    .keyed(SHACKLE + 2);
    // The shackle's own layer sits at (0, 0) so a spring can return it there.
    let lift = Node::leaf(14, 9, Paint::Empty)?
        .keyed(SHACKLE)
        .with_children(vec![(3, 0, shackle)])?;
    Ok(Node::leaf(14, 16, Paint::Empty)?
        .keyed(SHACKLE + 3)
        .with_children(vec![
            (0, 0, lift),
            (1, 6, rect(12, 9, color, 2.5)?.keyed(SHACKLE + 1)),
        ])?)
}

/// Lay out the items. `hover` is a hit key from a previous frame of the same items.
pub fn render(
    ui: &Ui,
    look: Look,
    items: &[Item],
    inner: u32,
    hover: Option<usize>,
) -> Result<Frame> {
    render_held(ui, look, items, inner, hover, None)
}
/// Every hold target has an empty ring slot (key + 4) where the live ring is mounted;
/// `held` paints a static ring there for pictures.
pub fn render_held(
    ui: &Ui,
    look: Look,
    items: &[Item],
    inner: u32,
    hover: Option<usize>,
    held: Option<(usize, f32)>,
) -> Result<Frame> {
    let slot = |key: usize, d: u32, on: bool| -> Result<Node> {
        Ok(match held {
            Some((k, p)) if k == key => ring(d, p, if on { 0xffffffff } else { BLUE })?,
            _ => Node::leaf(d, d, Paint::Empty)?,
        }
        .keyed(key + 4))
    };
    let (ink, muted) = (look.ink(), look.muted());
    let mut parts = vec![];
    let mut hits = vec![];
    let mut key = 100;
    let mut y = PAD;
    let mut target = |parts: &mut crate::Parts,
                      k: usize,
                      r: [u32; 4],
                      fill: u32,
                      name: &str,
                      act: Act,
                      kids: crate::Parts|
     -> Result<()> {
        parts.push((
            r[0],
            r[1],
            rect(r[2], r[3], fill, INNER_RADIUS)?
                .keyed(k)
                .accessible(name, Role::MenuItem)
                .with_children(kids)?,
        ));
        hits.push((k, [r[0] + MARGIN, r[1] + MARGIN, r[2], r[3]], act));
        Ok(())
    };
    for item in items {
        match item {
            Item::Line => {
                parts.push((
                    PAD + 10,
                    y + 5,
                    rect(inner - 20, 1, look.line(), 0.)?.keyed(key),
                ));
                key += 1;
                y += 11;
            }
            Item::Row(glyph, label, act, check) => {
                let on = hover == Some(key);
                let fg = if on { 0xffffffff } else { ink };
                let icon = if *glyph == '\0' {
                    padlock(fg)?
                } else {
                    ui.symbol(*glyph, 15., fg)?.keyed(key + 1)
                };
                let label_node = text(ui, label, 13., 400, inner - 64, fg)?.keyed(key + 2);
                let lh = label_node.size().1;
                let mut kids = vec![
                    center(8, 0, 20, ROW, icon),
                    (36, ROW.saturating_sub(lh) / 2, label_node),
                ];
                if needs_hold(*act) {
                    kids.push((6, (ROW - 24) / 2, slot(key, 24, on)?))
                }
                if *check {
                    kids.push(center(
                        inner - 30,
                        0,
                        20,
                        ROW,
                        ui.symbol('\u{e73e}', 12., fg)?.keyed(key + 3),
                    ))
                }
                target(
                    &mut parts,
                    key,
                    [PAD, y, inner, ROW],
                    if on { BLUE } else { 0 },
                    label,
                    *act,
                    kids,
                )?;
                key += 6;
                y += ROW;
            }
            Item::Tiles(tiles) => {
                let n = tiles.len() as u32;
                let gap = 6;
                let w = (inner - gap * (n - 1)) / n;
                let coloured = tiles.iter().any(|t| t.color.is_some());
                let two = tiles.iter().any(|t| t.line2.is_some());
                // The power row leaves room for the hold ring around each glyph.
                let ringed = tiles.iter().any(|t| needs_hold(t.act));
                let h = match (coloured || ringed, two) {
                    (_, true) => 72,
                    (true, false) => 62,
                    (false, false) => 54,
                };
                let mut x = PAD + (inner - (w * n + gap * (n - 1))) / 2;
                for t in tiles {
                    let on = hover == Some(key);
                    let (fill, fg) = match (t.color.is_some(), on) {
                        (true, false) => (0, ink),
                        (true, true) => (look.tile(), ink),
                        (false, false) => (look.tile(), ink),
                        (false, true) => (BLUE, 0xffffffff),
                    };
                    let icon = match t.color {
                        Some(c) => badge(ui, t.glyph, c, 32, key + 1)?,
                        None => ui.symbol(t.glyph, 17., fg)?.keyed(key + 1),
                    };
                    let label = text(ui, t.label, 11., 500, w - 4, fg)?.keyed(key + 3);
                    let top = if coloured || ringed { 7 } else { 9 };
                    let base = if two { h - 34 } else { h - 22 };
                    let mut kids = vec![center(0, top, w, 32, icon), center(0, base, w, 16, label)];
                    if let Some(l2) = t.line2 {
                        let n = text(ui, l2, 11., 500, w - 4, fg)?.keyed(key + 5);
                        kids.push(center(0, base + 14, w, 16, n))
                    }
                    if needs_hold(t.act) {
                        kids.push(((w - 30) / 2, top + 1, slot(key, 30, on)?))
                    }
                    let name = if t.line2.is_some() {
                        format!("{} {}", t.label, t.line2.unwrap_or(""))
                    } else {
                        t.label.into()
                    };
                    target(&mut parts, key, [x, y, w, h], fill, &name, t.act, kids)?;
                    key += 6;
                    x += w + gap;
                }
                y += h + 2;
            }
            Item::Card(title, line) => {
                let on = hover == Some(key);
                let h = 60;
                let kids = vec![
                    center(
                        10,
                        0,
                        40,
                        h,
                        badge(ui, '\u{e7f8}', 0xff3478f6, 40, key + 1)?,
                    ),
                    (
                        60,
                        13,
                        text(ui, title, 13.5, 600, inner - 120, ink)?.keyed(key + 3),
                    ),
                    (
                        60,
                        32,
                        text(ui, line, 11., 400, inner - 120, muted)?.keyed(key + 4),
                    ),
                    center(
                        inner - 62,
                        0,
                        54,
                        h,
                        text(ui, "About ›", 11., 500, 54, muted)?.keyed(key + 5),
                    ),
                ];
                let fill = if on { look.track() } else { look.tile() };
                target(
                    &mut parts,
                    key,
                    [PAD, y, inner, h],
                    fill,
                    "About This Laptop",
                    Act::About,
                    kids,
                )?;
                key += 6;
                y += h + 8;
            }
            Item::Note(words) => {
                let wide = inner - 20;
                let mut lines = vec![String::new()];
                for part in words.split_inclusive(" · ") {
                    let line = lines.last_mut().expect("starts with one");
                    let next = format!("{line}{part}");
                    if line.is_empty() || text(ui, &next, 11., 400, 8192, muted)?.size().0 <= wide {
                        *line = next;
                    } else {
                        lines.push(part.into());
                    }
                }
                for line in &lines {
                    let node = text(ui, line.trim_end(), 11., 400, wide, muted)?.keyed(key);
                    parts.push((PAD + 10, y, node));
                    key += 1;
                    y += 16;
                }
                y += 6;
            }
            Item::Bars(bars) => {
                let n = bars.len().max(1) as u32;
                let gap = 12;
                let w = (inner - 16 - gap * (n - 1)) / n;
                for (i, (label, value, fraction, color)) in bars.iter().enumerate() {
                    let x = PAD + 8 + i as u32 * (w + gap);
                    let v = text(ui, value, 11., 600, w, ink)?.keyed(key + 1);
                    let vw = v.size().0;
                    parts.push((
                        x,
                        y,
                        text(ui, label, 11., 400, w - vw - 4, muted)?.keyed(key),
                    ));
                    parts.push((x + w - vw, y, v));
                    parts.push((x, y + 19, rect(w, 4, look.track(), 2.)?.keyed(key + 2)));
                    parts.push((
                        x,
                        y + 19,
                        rect(w, 4, *color, 2.)?
                            .filled(fraction.clamp(0., 1.))?
                            .keyed(key + 3),
                    ));
                    key += 4;
                }
                y += 30;
            }
        }
    }
    let tree = look.sheet(inner + 2 * PAD, y + PAD, RADIUS, parts)?;
    Ok(Frame { tree, hits })
}

/// Window origin (physical px, shadow margin included) for a plate opened at
/// `cursor`, flipped and clamped so the plate stays inside `area` [l, t, r, b].
/// Also the scale pivot (0..1 of the window) nearest the cursor.
pub fn place(
    cursor: [i32; 2],
    plate: [i32; 2],
    margin: i32,
    area: [i32; 4],
) -> ([i32; 2], [f32; 2]) {
    let axis = |c: i32, size: i32, lo: i32, hi: i32| {
        let p = if c + size <= hi { c } else { c - size };
        p.clamp(lo, (hi - size).max(lo))
    };
    let x = axis(cursor[0], plate[0], area[0], area[2]);
    let y = axis(cursor[1], plate[1], area[1], area[3]);
    let pivot = |c: i32, p: i32, size: i32| {
        ((c - p + margin) as f32 / (size + 2 * margin) as f32).clamp(0., 1.)
    };
    (
        [x - margin, y - margin],
        [pivot(cursor[0], x, plate[0]), pivot(cursor[1], y, plate[1])],
    )
}

#[test]
fn opens_on_screen_near_every_edge() {
    let area = [0, 0, 1920, 1080];
    let plate = [256, 330];
    let m = 12;
    let points = [
        (0, 0),
        (960, 0),
        (1919, 0),
        (0, 540),
        (1919, 540),
        (0, 1079),
        (960, 1079),
        (1919, 1079),
        (960, 540),
        (1800, 900),
    ];
    for (x, y) in points {
        let ([wx, wy], pivot) = place([x, y], plate, m, area);
        let (px, py) = (wx + m, wy + m);
        assert!(
            px >= 0 && py >= 0 && px + plate[0] <= 1920 && py + plate[1] <= 1080,
            "{x},{y}"
        );
        // The plate touches the cursor's corner: no jump away from the click.
        assert!(px == x || px + plate[0] == x || px == 0 || px + plate[0] == 1920);
        assert!((0.0..=1.).contains(&pivot[0]) && (0.0..=1.).contains(&pivot[1]));
    }
    assert_eq!(place([10, 10], plate, m, area).0, [-2, -2]);
    assert_eq!(
        place([1919, 1079], plate, m, area).0,
        [1919 - 256 - m, 1079 - 330 - m]
    );
    // A work area offset by a top bar and a plate taller than the area.
    let ([_, y], _) = place([500, 40], [200, 2000], 0, [0, 32, 1920, 1080]);
    assert_eq!(y, 32);
}

#[test]
fn keyboard_never_starts_on_power() -> Result<()> {
    let ui = Ui::new()?;
    let look = Look::new(|_| None, 0xf0e8d8);
    for items in [
        logo(&crate::about::Specs::fixture(), ""),
        desktop(true, true),
    ] {
        let f = render(&ui, look, &items, LOGO_WIDTH, None)?;
        let keys = nav_order(&f);
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        let mut all = f.keys();
        all.sort_unstable();
        assert_eq!(sorted, all, "same targets");
        for end in [keys[0], keys[keys.len() - 1]] {
            assert!(
                f.act(end).is_none_or(|a| !needs_hold(a)),
                "{:?}",
                f.act(end)
            );
        }
    }
    Ok(())
}
#[test]
fn menu_rows_are_menu_items() -> Result<()> {
    fn roles(n: &Node, out: &mut Vec<Role>) {
        out.extend(n.accessibility().map(|a| a.1));
        n.children().iter().for_each(|c| roles(c, out));
    }
    let ui = Ui::new()?;
    let look = Look::new(|_| None, 0xf0e8d8);
    let specs = crate::about::Specs::fixture();
    for items in [
        logo(&specs, "1 download · call"),
        desktop(true, true),
        file(true),
    ] {
        let f = render(&ui, look, &items, LOGO_WIDTH, None)?;
        let mut found = vec![];
        roles(&f.tree, &mut found);
        assert_eq!(found.len(), f.keys().len());
        assert!(found.iter().all(|r| *r == Role::MenuItem), "{found:?}");
    }
    Ok(())
}
#[test]
fn the_power_rows_say_what_they_would_cut_off() -> Result<()> {
    let ui = Ui::new_proof()?;
    let look = Look::new(|_| None, 0x101014);
    let specs = crate::about::Specs::fixture();
    let frame = |running| render(&ui, look, &logo(&specs, running), LOGO_WIDTH, None);
    let (none, one) = (frame("")?, frame("1 download · call")?);
    let long = frame("12 downloads · call · 12 file copies · recording")?;
    let tall = |f: &Frame| f.tree.size().1;
    assert_eq!(tall(&one) - tall(&none), 22, "one line");
    assert_eq!(tall(&long) - tall(&none), 38, "a long one takes two");
    // Words, not a target, and they stand right above the power tiles.
    assert_eq!(one.hits.len(), none.hits.len());
    let top = |f: &Frame| {
        let hit = f.hits.iter().find(|h| h.2 == Act::ShutDown);
        hit.expect("shut down").1[1]
    };
    assert_eq!(top(&one) - top(&none), 22);
    Ok(())
}
#[test]
fn hold_to_confirm() {
    let mut h = Hold::default();
    assert!(!h.press(1, Act::Sleep, 0), "sleep needs no hold");
    assert!(h.press(2, Act::Restart, 0));
    assert_eq!(h.tick(599), None);
    assert!(h.release(), "early release cancels");
    assert_eq!(h.tick(700), None);
    assert!(h.press(2, Act::UpdateShutDown, 1000));
    assert_eq!(h.key(), Some(2));
    assert_eq!(h.tick(1600), Some(Act::UpdateShutDown));
    assert!(!h.release(), "already confirmed");
    for a in [Act::LogOut, Act::ShutDown, Act::UpdateRestart] {
        assert!(needs_hold(a))
    }
}

/// Right-click on a desktop pile (V1's Stacks rows).
pub fn pile(shortcuts: bool, icons: bool) -> Vec<Item> {
    let shortcuts = if shortcuts {
        "Hide Shortcuts"
    } else {
        "Show Shortcuts"
    };
    let icons = if icons {
        "Hide Desktop Icons"
    } else {
        "Show Desktop Icons"
    };
    vec![
        Item::Row('\u{e8b7}', "Open Desktop Folder", Act::OpenDesktop, false),
        Item::Row('\u{e71b}', shortcuts, Act::Shortcuts, false),
        Item::Line,
        Item::Row('\u{e890}', icons, Act::Icons, false),
    ]
}
#[test]
fn pile_menu_names_what_it_will_do() {
    let names = |s, i| -> Vec<&str> {
        pile(s, i)
            .iter()
            .filter_map(|x| match x {
                Item::Row(_, label, ..) => Some(*label),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        names(false, true),
        [
            "Open Desktop Folder",
            "Show Shortcuts",
            "Hide Desktop Icons"
        ]
    );
    assert_eq!(
        names(true, false),
        [
            "Open Desktop Folder",
            "Hide Shortcuts",
            "Show Desktop Icons"
        ]
    );
}
/// Over a picture of nothing it covers: no words, no "Also running" line, no button, inside the plate.
#[test]
fn the_little_laptop_stands_clear_above_shut_down() -> Result<()> {
    fn words(n: &Node, [x, y]: [u32; 2], out: &mut Vec<[u32; 4]>) {
        if matches!(n.paint(), Paint::Text { .. }) {
            out.push([x, y, n.size().0, n.size().1]);
        }
        for c in n.children() {
            words(c, [x + c.origin().0, y + c.origin().1], out);
        }
    }
    let ui = Ui::new_proof()?;
    let look = Look::new(|_| None, 0x101014);
    let plain = crate::about::Specs::fixture();
    let staged = crate::about::Specs {
        update_pending: true,
        ..plain.clone()
    };
    let long = "12 downloads · call · 12 file copies · recording";
    for (specs, running) in [(&plain, ""), (&plain, long), (&staged, long)] {
        let f = render(&ui, look, &logo(specs, running), LOGO_WIDTH, None)?;
        let ([x, y], [w, h]) = (lid_at(&f).expect("place"), lid::SIZE);
        let mut text = vec![];
        words(&f.tree, [0, 0], &mut text);
        assert!(text.len() > 10);
        for [l, t, a, b] in text {
            let apart = x + w <= l || l + a <= x || y + h <= t || t + b <= y;
            assert!(apart, "[{x}, {y}] covers words at [{l}, {t}, {a}, {b}]");
        }
        let shut = f.hits.iter().find(|a| shuts_down(a.2)).expect("tile").1;
        assert!(y + h <= shut[1] && x < shut[0] + shut[2] && shut[0] < x + w);
        assert!(x + w <= f.tree.size().0 - MARGIN);
        let (keys, size) = (f.keys(), f.tree.size());
        let with = with_lid(f, lid_picture(&Lid::default(), 0, 2.)?)?;
        assert_eq!(with.tree.rect_of(LID), Some([x, y, w, h]));
        assert_eq!((with.keys(), with.tree.size()), (keys, size));
    }
    let desk = render(&ui, look, &desktop(true, true), DESKTOP_WIDTH, None)?;
    assert_eq!(lid_at(&desk), None, "no Shut Down there");
    Ok(())
}
#[test]
fn the_lid_and_the_hold_end_together() {
    assert_eq!(lid::HOLD_MS, HOLD_MS);
    let mut h = Hold::default();
    h.press(1, Act::Restart, 0);
    assert!(!h.shutting(), "Restart keeps its ring");
    h.press(1, Act::UpdateShutDown, 0);
    assert!(h.shutting() && h.tick(HOLD_MS).is_some() && !h.shutting());
}
