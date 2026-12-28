mod cards;
mod flip;
mod player;
mod pop;
mod scene;
use super::*;
use glass_sys::widget_data::{self, Snapshot};
use grid::{Area, Tile};
pub const NAMES: [&str; 12] = [
    "Calendar",
    "Weather",
    "World clocks",
    "Batteries",
    "System",
    "Screen time",
    "Photos",
    "Recent files",
    "Reminders",
    "Next meeting",
    "Clock",
    "Now Playing",
];
pub const KEYS: [&str; 12] = [
    "calendar",
    "weather",
    "clocks",
    "devices",
    "system",
    "usage",
    "photo",
    "stacks",
    "reminders",
    "meeting",
    "clock",
    "music",
];
const ICONS: [char; 12] = [
    '\u{e787}', '\u{e706}', '\u{e823}', '\u{e83f}', '\u{e950}', '\u{e916}', '\u{eb9f}', '\u{e8b7}',
    '\u{e73a}', '\u{e714}', '\u{e823}', '\u{e8d6}',
];
pub const COLORS: [u32; 12] = [
    0xffff9a91, 0xffffcf72, 0xff99d5ff, 0xff8ee8b1, 0xffb9a6ff, 0xff8bcbff, 0xffffafca, 0xff94d7ff,
    0xffffc781, 0xff88dfd3, 0xff99d5ff, 0xffff90ac,
];
#[derive(Default)]
pub struct Data {
    pub snapshot: Snapshot,
    pub city: usize,
    pub(super) selected_day: Option<i64>,
    pub(super) hourly: bool,
    pub(super) weather_status: Option<&'static str>,
    pub(super) weather_stale: [bool; 2],
    pub(super) stack: Option<&'static str>,
    pub(super) file_offset: usize,
    pub(super) desktop_only: bool,
    pub(super) all_piles: Vec<(&'static str, usize)>,
    pub(super) scrub: Option<(usize, usize)>,
    /// Set only while a pulled Weather widget is drawn.
    pub(super) day: Option<scene::Shown>,
    pub sample: bool,
    /// The paused cover may shrink and dim (motion is on).
    pub(super) breathe: bool,
    pub(super) demo_time: i64,
    pub(super) history: VecDeque<[Option<u32>; 2]>,
    /// The day picked in the Calendar week (0 = Monday); None: today.
    pub(super) picked: Option<usize>,
    pub(super) done: HashSet<u64>,
    pub(super) retry: HashSet<u64>,
    pub(super) usage: cards::Usage,
    pub(super) twelve: bool,
    pub(super) details: bool,
    pub(super) event_index: usize,
    pub(super) snow: bool,
    pub(super) prior_cover: Option<u8>,
    pub(super) player: player::Player,
}
impl Data {
    pub fn fixture() -> Self {
        let rows = |s: &str| s.split('|').map(String::from).collect();
        Self {
            sample: true,
            city: 1,
            demo_time: 37440,
            history: (0..30)
                .map(|i| {
                    [
                        Some(10 + (i * i * 31 + i * 3) % 43),
                        Some(38 + (i * i * 13 % 7)),
                    ]
                })
                .collect(),
            player: player::Player::fixture(),
            snapshot: Snapshot {
                weather: [
                    rows("Seacliff|21°  Clear|H 24°   L 15°"),
                    rows("Pine Lake|16°  Rain|H 18°   L 11°"),
                ],
                clocks: rows("Harbor   08:24|Valley   13:24|Summit   16:24"),
                devices: rows("Laptop   84%|Earbuds   68%|Keyboard   95%"),
                system: rows("CPU   18%|Memory   42%|Battery power"),
                usage: rows("3 h 12 min|Creative   1 h 40 min|Reading   52 min"),
                stacks: vec![
                    ("Downloads", 2),
                    ("Images", 1),
                    ("Documents", 1),
                    ("Folders", 1),
                ],
                recent: {
                    let now = feed::now() / feed::SECOND - 11_644_473_600;
                    [
                        ("Trip photos.zip", 240, false),
                        ("Budget 2027.xlsx", 3 * 3600, false),
                        ("Screenshot (14).png", 26 * 3600, false),
                        (
                            "A very long project proposal name for the board.docx",
                            3 * 86400,
                            false,
                        ),
                        ("Design refs", 5 * 86400, true),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (name, ago, folder))| widget_data::Recent {
                        group: ["Downloads", "Downloads", "Images", "Documents", "Folders"][i],
                        path: format!("C:\\Users\\Sample\\Desktop\\{name}"),
                        name: name.into(),
                        at: now - ago,
                        folder,
                        icon: None,
                    })
                    .collect()
                },
                photo: None,
                music: rows("Daylight|West Bay|Playing"),
                cover: None,
                tint: Some(0xffda7056),
                ..Default::default()
            },
            ..Default::default()
        }
    }
    /// Today's column in the Calendar week (Monday first).
    pub(super) fn today_column(&self) -> usize {
        if self.sample {
            3
        } else {
            (preview::time().wDayOfWeek as usize + 6) % 7
        }
    }
    /// The picked day's place relative to today (0 today, 2 the day after tomorrow).
    pub(super) fn offset(&self) -> i32 {
        self.picked
            .map_or(0, |p| p as i32 - self.today_column() as i32)
    }
    /// Today: what is still to come. Another day: what is on it. Whole days (birthdays, holidays)
    /// come after that day's meetings.
    fn day_events<'a>(&self, a: &'a cue::Agenda) -> Vec<&'a glass_sys::agenda::Event> {
        let now = feed::now();
        let k = self.offset();
        let today = reminders::days(&reminders::Local::now());
        let mut events: Vec<_> = a
            .items
            .iter()
            .filter(|e| !e.reminder)
            .filter(|e| match k {
                0 => e.end > now,
                _ => {
                    !self.sample
                        && widget_data::local_date(e.start).is_some_and(|(y, m, d)| {
                            reminders::civil_days(y, m, d) - today == i64::from(k)
                        })
                }
            })
            .collect();
        events.sort_by_cached_key(|e| {
            (
                widget_data::local_date(e.start.max(now)),
                glass_sys::gcal_api::all_day(e),
            )
        });
        events
    }
    pub(super) fn event<'a>(&self, a: &'a cue::Agenda) -> Option<&'a glass_sys::agenda::Event> {
        let events = self.day_events(a);
        events.get(self.event_index % events.len().max(1)).copied()
    }
    fn scrub_at(&self, key: usize, x: f32, width: u32) -> Option<(usize, usize)> {
        let i = key.checked_sub(440)?;
        let (_, count) = *self.snapshot.stacks.get(i)?;
        let cols = if self.snapshot.stacks.len() > 9 { 4 } else { 3 };
        let cell = (width - 20) / cols;
        let pos = x - (10 + i as u32 % cols * cell) as f32;
        let n = count.min(widget_data::STACK_PREVIEWS);
        Some((
            i,
            ((pos * n as f32 / cell as f32) as usize).min(n.saturating_sub(1)),
        ))
    }
    fn files(&self) -> impl Iterator<Item = &widget_data::Recent> {
        self.snapshot
            .recent
            .iter()
            .filter(|file| Some(file.group) == self.stack)
            .skip(self.file_offset)
    }
    pub fn rows(&self, k: usize, a: &cue::Agenda) -> Vec<String> {
        let s = &self.snapshot;
        let t = preview::time();
        let at = feed::now();
        match k {
            0 => {
                let day = if self.sample {
                    "Thursday 17".into()
                } else {
                    format!(
                        "{} {}",
                        ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][t.wDayOfWeek as usize],
                        t.wDay
                    )
                };
                let time = if self.sample {
                    "10:24".into()
                } else {
                    format!("{:02}:{:02}", t.wHour, t.wMinute)
                };
                vec![
                    day,
                    time,
                    self.event(a)
                        .map_or("No meetings".into(), |v| v.title.clone()),
                ]
            }
            1 => {
                let mut rows = s.weather[self.city].clone();
                if rows.len() > 1 {
                    rows.swap(0, 1)
                }
                rows
            }
            2 => s.clocks.clone(),
            3 => s.devices.clone(),
            4 => s.system.clone(),
            5 => s.usage.clone(),
            6 => vec![],
            7 if self.stack.is_none() => s
                .stacks
                .iter()
                .map(|(name, n)| format!("{name} {n}"))
                .collect(),
            7 => self
                .files()
                .map(|r| format!("{}\t{}", r.name, since(r.at)))
                .collect(),
            8 => (a.items.iter())
                .filter(|v| v.reminder)
                .take(8)
                .map(|e| {
                    let late = e.start > 0 && e.start <= at;
                    format!("{}{}", if late { "!" } else { "" }, e.title)
                })
                .collect(),
            10 => vec![
                if self.sample {
                    "10:24".into()
                } else {
                    format!("{:02}:{:02}", t.wHour, t.wMinute)
                },
                "Local time".into(),
                if self.sample {
                    "Thursday, 17 December".into()
                } else {
                    format!("{:02} / {:02} / {}", t.wDay, t.wMonth, t.wYear)
                },
            ],
            11 => s.music.clone(),
            _ => a.meeting(at).map_or(vec![], |e| {
                let min = (e.start - at).max(0) as u64;
                vec![
                    if min == 0 {
                        "Now".into()
                    } else {
                        format!("In {} min", min.div_ceil(60 * feed::SECOND as u64))
                    },
                    e.title.clone(),
                    if e.join.is_some() {
                        "Join meeting ↗".into()
                    } else {
                        "Calendar".into()
                    },
                ]
            }),
        }
    }
}
/// What a click on a whole tile opens.
#[derive(Debug, PartialEq)]
enum TileClick {
    TaskManager,
    Calendar,
}
fn tile_click(kind: usize, events_today: usize) -> Option<TileClick> {
    match kind {
        4 => Some(TileClick::TaskManager),
        0 if events_today < 2 => Some(TileClick::Calendar),
        _ => None,
    }
}
#[test]
fn system_and_calendar_tiles_open_something() {
    assert_eq!(tile_click(4, 0), Some(TileClick::TaskManager));
    assert_eq!(tile_click(0, 0), Some(TileClick::Calendar));
    assert_eq!(tile_click(0, 1), Some(TileClick::Calendar));
    assert_eq!(tile_click(0, 2), None, "the click steps through the day");
    assert_eq!(tile_click(2, 0), None);
}
#[test]
fn a_board_behind_a_dark_screen_rests() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut b = Board::new(false, &Options::default())?;
    b.tick(&ui, &Options::default(), &cue::Agenda::default(), false)?;
    b.visibility_check = Instant::now();
    assert!(b.wait() < Duration::from_secs(1));
    b.rest(true);
    assert_eq!(b.wait(), Duration::from_secs(60));
    assert!(b.dirty, "redrawn with the loops off");
    b.dirty = false;
    b.rest(true);
    assert!(!b.dirty);
    b.rest(false);
    assert!(b.dirty && b.wait() < Duration::from_secs(1));
    Ok(())
}
/// "Just now", "5 min ago", "3 h ago", "Yesterday", "4 d ago" for Unix seconds.
fn since(at: i64) -> String {
    since_from(feed::now() / feed::SECOND - 11_644_473_600, at)
}
fn since_from(now: i64, at: i64) -> String {
    let s = (now - at).max(0);
    match s {
        0..60 => "Just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86400 => format!("{} h ago", s / 3600),
        86400..172800 => "Yesterday".into(),
        _ => format!("{} d ago", s / 86400),
    }
}
fn scenic(w: u32, h: u32) -> Result<Node> {
    raster(w, h, |u, v| {
        let sun = ((u - 0.69) * w as f32 / h as f32).hypot(v - 0.32);
        let ridge = 0.408 + 0.13 * ((u * 3.62).fract() - 0.5).abs() * 2. + 0.044 * (u * 14.).sin();
        let pine = (1. - ((u * 88.).fract() - 0.5).abs() * 2.)
            * (0.05 + 0.05 * ((u * 88.).floor() * 6.7).sin());
        if v > (0.57 + u * 0.96 - pine).min(0.68 + (1. - u) * 1.7 - pine) {
            return 0xff181838;
        }
        if v > 0.61 {
            let ripple = (((v * 220.).floor() * 4.31).sin() + 1.) * 0.06;
            return if (u - 0.69).abs() < ripple + (v - 0.61) * 0.14 {
                scene::mix(0xffe7977b, 0xfff9c291, ripple * 7.)
            } else {
                scene::mix(0xffc77975, 0xff363257, (v - 0.61) * 2.6)
            };
        }
        if v > 0.54 + 0.085 * (u * 8. - 0.94).sin() {
            0xff422749
        } else if v > ridge {
            0xff934967
        } else if sun < 0.129 {
            0xffffe7b2
        } else {
            scene::mix(0xff70549a, 0xffffb18b, v * 1.63)
        }
    })
}
pub(super) fn album(d: &Data, ui: &Ui, side: u32) -> Result<Node> {
    if let Some(img) = &d.snapshot.cover {
        return Ok(Node::leaf(
            side,
            side,
            Paint::Image {
                width: img.width,
                height: img.height,
                bgra: img.pixels.clone(),
            },
        )?);
    }
    if d.sample {
        let mut bgra = Vec::with_capacity(128 * 128 * 4);
        for y in 0..128 {
            for x in 0..128 {
                let r = (x as f32 - 64.).hypot(y as f32 - 79.);
                let color: u32 = if y > 84 && y % 6 < 2 {
                    0xff572650
                } else if r < 41. {
                    0xffffc078
                } else if y < 85 {
                    0xffb54556
                } else {
                    0xffed7660
                };
                bgra.extend(color.to_le_bytes())
            }
        }
        return Ok(Node::leaf(
            side,
            side,
            Paint::Image {
                width: 128,
                height: 128,
                bgra: bgra.into(),
            },
        )?);
    }
    let tint = d
        .snapshot
        .tint
        .unwrap_or_else(|| glass_sys::tint::hue(COLORS[11], 0xff6c7079));
    Ok(
        rect(side, side, 0xff000000 | tint, 10.)?.with_children(vec![(
            side / 2 - 12,
            side / 2 - 12,
            ui.symbol(ICONS[11], 24., 0xffffffff)?.keyed(860),
        )])?,
    )
}
/// A widget's own colour over its glass: it tells the widgets apart, so it thins to 35% on
/// clear glass, not away.
pub(super) fn backdrop(k: usize) -> u32 {
    let own = cards::backdrop(k);
    let a = (thin(own) >> 24).max((own >> 24).min(0x59));
    (own & 0xffffff) | a << 24
}
fn opacity(c: u32, v: f32) -> u32 {
    let a = (v.clamp(0., 1.) * 255.) as u32;
    let ch = |shift: u32| ((((c >> shift) & 255) * a + 127) / 255) << shift;
    (a << 24) | ch(16) | ch(8) | ch(0)
}
fn raster(w: u32, h: u32, sample: impl FnMut(f32, f32) -> u32) -> Result<Node> {
    let scale = if w <= 160 && h <= 190 { 2 } else { 1 };
    texture(w, h, w * scale, h * scale, sample)
}
fn texture(
    width: u32,
    height: u32,
    w: u32,
    h: u32,
    mut sample: impl FnMut(f32, f32) -> u32,
) -> Result<Node> {
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            bgra.extend(
                sample((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32).to_le_bytes(),
            )
        }
    }
    Ok(Node::leaf(
        width,
        height,
        Paint::Image {
            width: w,
            height: h,
            bgra: bgra.into(),
        },
    )?)
}
#[allow(clippy::too_many_arguments)]
fn label(
    ui: &Ui,
    p: &mut Parts,
    x: u32,
    y: u32,
    s: &str,
    size: f32,
    width: u32,
    c: u32,
    id: usize,
) -> Result<()> {
    if !s.is_empty() {
        p.push((
            x,
            y,
            ui.label(
                s,
                size,
                if size >= 14. { 600 } else { 450 },
                width,
                false,
                c,
            )?
            .keyed(id),
        ))
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn center(
    ui: &Ui,
    p: &mut Parts,
    x: u32,
    y: u32,
    w: u32,
    s: &str,
    size: f32,
    c: u32,
    id: usize,
) -> Result<()> {
    let n = ui.label(s, size, 500, w, false, c)?;
    p.push((x + (w - n.size().0) / 2, y, n.keyed(id)));
    Ok(())
}
/// The button of a widget with nothing to show.
const FIX: usize = 44;
/// This widget has nothing to show.
fn blank(k: usize, rows: &[String], d: &Data) -> bool {
    rows.is_empty() && k != 8 && !(k == 6 && (d.sample || d.snapshot.photo.is_some()))
}
/// An empty Files widget opens the folder it shows.
fn empty_pile(d: &Data) -> widget_data::WidgetLink {
    if d.desktop_only || d.stack.is_some_and(|s| s != "Downloads") {
        widget_data::WidgetLink::Desktop
    } else {
        widget_data::WidgetLink::Downloads
    }
}
/// What helps when a widget is empty, if anything does.
fn fix(k: usize, d: &Data) -> Option<&'static str> {
    Some(match k {
        1 => "Choose a city",
        3 => "Battery settings",
        6 => "Choose a photo",
        7 if matches!(empty_pile(d), widget_data::WidgetLink::Desktop) => "Open Desktop",
        7 => "Open Downloads",
        9 => "Open Calendar",
        _ => return None,
    })
}
/// A tile's click targets, besides the player's (those change with the song).
fn targets(k: usize, edit: bool, piled: bool, blank: bool) -> Vec<usize> {
    let mut keys = vec![1, 4, 40];
    if edit {
        return keys;
    }
    match k {
        0 => keys.extend(300..307),
        1 => keys.extend(240..244),
        5 => keys.extend(410..412),
        7 => keys.extend(430..450 + usize::from(piled)),
        8 => keys.extend((400..408).chain([420])),
        _ => {}
    }
    if blank {
        keys.push(FIX);
    }
    keys
}
/// Nothing to show: a picture over one kind line, `drop` below the top of the smallest tile's.
fn nothing(ui: &Ui, p: &mut Parts, k: usize, line: &str, w: u32, drop: u32) -> Result<()> {
    let glyph = if k == 8 { '\u{e73e}' } else { ICONS[k] };
    let icon = ui.symbol(glyph, 28., glass_sys::tint::hue(COLORS[k], MUTED))?;
    p.push((
        w.saturating_sub(icon.size().0) / 2,
        42 + drop,
        icon.keyed(45),
    ));
    center(ui, p, 14, 84 + drop, w - 28, line, 13., MUTED, 5)
}
pub fn tile(
    ui: &Ui,
    t: Tile,
    d: &Data,
    a: &cue::Agenda,
    edit: bool,
    interactive: bool,
) -> Result<Node> {
    // A widget brings its own colour and ink: the glass under it goes with those (the pale
    // Calendar light, all others dark), or white words would lie on light glass.
    let was = worn();
    wear(if t.kind == 0 { Tone::Light } else { Tone::Dark });
    let made = tile_parts(ui, t, d, a, edit, interactive);
    wear(was);
    made
}
fn tile_parts(
    ui: &Ui,
    t: Tile,
    d: &Data,
    a: &cue::Agenda,
    edit: bool,
    interactive: bool,
) -> Result<Node> {
    let [w, h] = t.extent().map(|i| i as u32);
    let k = t.kind;
    let mut parts = vec![(0, 0, rect(w, h, backdrop(k), 22.)?.keyed(2))];
    // Plain cards: only an album keeps its own tint with "Colourful icons" off.
    let tinted = glass_sys::tint::colourful() || k == 11 && d.snapshot.tint.is_some();
    if !matches!(k, 1 | 6) && tinted {
        let tint = if k == 11 {
            d.snapshot.tint.unwrap_or(0xff807ac9)
        } else {
            [
                0xfffffcfa, 0, 0xffba9df9, 0xff60dfba, 0xff8873c8, 0xff4888d7, 0, 0xff679ce6,
                0xffd78aab, 0xff67daee, 0xff6088c4, 0,
            ][k]
        };
        parts.push((
            0,
            0,
            texture(w, h, 48, 32, |x, y| {
                opacity(tint, 0.36 * (1. - (x - 0.86).hypot(y - 0.06)).max(0.))
            })?
            .keyed(6),
        ));
    }
    let rows = if k == 1 {
        d.snapshot.weather[d.city].clone()
    } else {
        d.rows(k, a)
    };
    if blank(k, &rows, d) {
        let hint = match k {
            1 => "No city yet",
            3 => "No devices yet",
            6 => "No photo yet",
            7 => "No recent files",
            9 => "No upcoming meetings",
            11 => "Nothing playing",
            _ => "No data available",
        };
        label(ui, &mut parts, 16, 16, NAMES[k], 15., w - 52, WHITE, 3)?;
        let button = fix(k, d).filter(|_| interactive && !edit);
        // Without its button the picture and its line sit in the middle.
        let drop = (h - 156) / 2 + if button.is_some() { 0 } else { 10 };
        // The weather's status plate takes their place.
        if k != 1 || d.weather_status.is_none() {
            nothing(ui, &mut parts, k, hint, w, drop)?;
        }
        if let Some(name) = button {
            let pill = chip(ui, name, 132, FIX, false)?.accessible(name, glass_ui::Role::Button);
            parts.push(((w - 132) / 2, 112 + drop, pill));
        }
    } else {
        cards::draw(ui, &mut parts, t, d, &rows, a)?;
    }
    if k == 1
        && let Some(status) = d.weather_status
    {
        parts.push((
            12,
            h / 2 - 15,
            rect(w - 24, 30, 0xee18233b, 12.)?.keyed(250),
        ));
        center(
            ui,
            &mut parts,
            14,
            h / 2 - 9,
            w - 28,
            status,
            12.,
            WHITE,
            251,
        )?;
    }
    if interactive {
        let glyph = ui.symbol('\u{e72c}', 13., if k == 0 { 0xff283142 } else { MUTED })?;
        let (gw, gh) = glyph.size();
        parts.push((
            w - 39,
            7,
            rect(28, 28, 0, 14.)?
                .keyed(4)
                .accessible("Refresh", glass_ui::Role::Button)
                .with_children(vec![(
                    28u32.saturating_sub(gw) / 2,
                    28u32.saturating_sub(gh) / 2,
                    glyph,
                )])?,
        ));
    }
    if edit {
        parts.push((
            3,
            3,
            rect(26, 26, 0xffe24452, 13.)?
                .keyed(40)
                .with_children(vec![(6, 1, text(ui, "−", 16., 16, WHITE)?.keyed(41))])?,
        ))
    }
    Ok(glass(w, h, 1)?.with_children(parts)?)
}
pub fn encode(tiles: &[Tile]) -> String {
    tiles
        .iter()
        .map(|t| format!("{},{},{},{}", t.kind, t.size, t.x, t.y))
        .collect::<Vec<_>>()
        .join("|")
}
fn decode(raw: &str) -> Option<Vec<Tile>> {
    if raw.is_empty() {
        return Some(vec![]);
    }
    raw.split('|')
        .take(128)
        .map(|s| {
            let mut p = s.split(',');
            let kind = p.next()?.parse().ok()?;
            let size = p.next()?.parse().ok()?;
            let x = p.next()?.parse().ok()?;
            let y = p.next()?.parse().ok()?;
            (p.next().is_none()
                && kind < NAMES.len()
                && size < 3
                && (0..=32000).contains(&x)
                && (0..=32000).contains(&y))
            .then_some(Tile { kind, size, x, y })
        })
        .collect()
}
#[test]
fn saved_grid() {
    let tiles = [Tile {
        kind: 3,
        size: 1,
        x: 72,
        y: 0,
    }];
    assert_eq!(decode(&encode(&tiles)).as_deref(), Some(tiles.as_slice()));
    assert_eq!(decode(""), Some(vec![]));
    for s in ["12,0,0,0", "0,3,0,0", "0,1,-1,0", "2,1,9"] {
        assert!(decode(s).is_none())
    }
}
/// A tile being dragged: the window follows the screen pointer, the layout is decided on release.
/// The agenda's meetings with these reminders (the store's rows), soonest first.
/// True when the list changed.
fn merge(a: &mut cue::Agenda, reminders: Vec<glass_sys::agenda::Event>) -> bool {
    let mut all: Vec<_> = a.items.iter().filter(|e| !e.reminder).cloned().collect();
    all.extend(reminders);
    all.sort_by_key(|e| e.start);
    let changed = all != a.items;
    if changed {
        a.update(all);
    }
    changed
}
// V1 drifted every ten minutes. Move the whole board one physical pixel at
// a time so the gutters, saved DIP coordinates and drag grid stay identical.
fn drift(elapsed: Duration) -> [i32; 2] {
    const STEPS: [[i32; 2]; 8] = [
        [0, 0],
        [1, 0],
        [1, 1],
        [0, 1],
        [-1, 1],
        [-1, 0],
        [-1, -1],
        [0, -1],
    ];
    STEPS[(elapsed.as_secs() / 600 % 8) as usize]
}

struct Protection {
    started: Instant,
    shift: [i32; 2],
    /// Dimmed: no input for three minutes (`glass_sys::rest`, worked out by the shell).
    dim: bool,
}

impl Protection {
    fn new(now: Instant) -> Self {
        Self {
            started: now,
            shift: [0; 2],
            dim: false,
        }
    }
}

#[test]
fn oled_drift_preserves_owner_grid() {
    let area = Area {
        origin: [0, 64],
        width: 1440,
        height: 768,
        percent: 200,
    };
    let tile = Tile {
        x: 24,
        y: 24,
        kind: 1,
        size: 0,
    };
    let mut last = [48, 112];
    for i in 1..=8 {
        let [x, y] = drift(Duration::from_secs(i * 600));
        let moved = Area {
            origin: [x, y + 64],
            ..area
        };
        let pt = moved.pixel(tile);
        assert_eq!(moved.logical(pt), [24, 24]);
        assert_eq!((pt[0] - last[0]).abs() + (pt[1] - last[1]).abs(), 1);
        last = pt;
    }
    assert_eq!(last, area.pixel(tile));
}

struct Drag {
    index: usize,
    /// Screen pixels of the window when it was picked up, and of the pointer then.
    origin: [i32; 2],
    start: [i32; 2],
    delta: [i32; 2],
}
struct ReminderSave {
    id: Option<u64>,
    reply: std::sync::mpsc::Receiver<std::io::Result<Vec<glass_sys::agenda::Event>>>,
}
pub struct Board<'a> {
    hovered: Option<usize>,
    file_lift: Option<(usize, usize)>,
    pub tiles: Vec<Tile>,
    pub saved: Vec<Tile>,
    indices: Vec<usize>,
    pub hosts: Vec<Surface<'a>>,
    pub data: Data,
    pub area: Area,
    pub dirty: bool,
    pub edit: bool,
    pub open_gallery: bool,
    feed: Option<widget_data::Feed>,
    media: Option<widget_data::Feed>,
    playing: Option<bool>,
    suspended: bool,
    resting: bool,
    /// A press outside closes a widget's menu: the Dock and other widgets take no focus.
    clicks: glass_sys::click_away::Watcher,
    covered: bool,
    gallery: bool,
    pub pending: Option<Snapshot>,
    cached: Vec<Vec<String>>,
    dimmed: bool,
    protection: Protection,
    /// Armed only while dimmed and on screen.
    redraw: [bool; NAMES.len()],
    last_minute: i64,
    day: i64,
    picker: Option<std::sync::mpsc::Receiver<Option<String>>>,
    drag: Option<Drag>,
    pull: Option<scene::Pull>,
    /// Its tile, until the still picture is back.
    pulled: Option<usize>,
    /// How the sky moves (`weather`), as last read.
    sky_motion: Option<Motion>,
    // Created only during a drag. Kept in the desktop band and excluded from capture.
    placement: Option<(Host<'a>, Tile)>,
    occupied: Vec<Tile>,
    last_cell: Option<Tile>,
    /// The shared settings folder reminders are stored in (None: kept in memory, pictures).
    pub store: Option<std::path::PathBuf>,
    pop: Option<pop::Popup<'a>>,
    /// A popup asked for by an event; opened by the next `tick`, which has the `Ui`.
    want: Option<(pop::Pop, [i32; 2])>,
    /// Widgets that lie on their back or are turning (`flip`).
    flips: Vec<flip::Flip>,
    city_lookup: Option<(usize, std::sync::mpsc::Receiver<Option<widget_data::City>>)>,
    draft: String,
    adds: Vec<(String, i64)>,
    saving: Option<ReminderSave>,
    /// Reminders ticked, and when they leave the list.
    ticking: Vec<(u64, Instant)>,
    popped: Vec<u64>,
    /// The desktop stack order is put back when this passes (after a window or Show Desktop change).
    restack: Option<Instant>,
    restacked: Instant,
    visibility_check: Instant,
    settle_stack: bool,
    /// The last render's motion, for hover fades between renders.
    motion: Option<Motion>,
    /// Each weather tile's last burst of moving clouds and rain, by window.
    bursts: std::collections::HashMap<isize, Option<scene::Burst>>,
    /// The widgets have been on screen once: they never stagger in again.
    appeared: bool,
    /// The wallpaper lies in their rims: for which look (`preferences_epoch`), and the rest
    /// after a drop before the moved one takes its new part.
    rimmed: Option<u64>,
    rim_at: Option<Instant>,
    /// Plugged in: only then does the clock's second hand go round.
    mains: bool,
    /// The power just changed: the hand glides to its rest or back to the time.
    hand_moves: bool,
    glide: Option<glass_ui::Done>,
}
/// Whether the second hand goes round: on mains, or with the rest-on-battery switch off.
fn goes_round(mains: bool, o: &Options) -> bool {
    mains || o.get("clock_rests_on_battery") == "0"
}
#[test]
fn the_rest_on_battery_is_on_until_switched_off() {
    let mut o = Options::default();
    assert!(goes_round(true, &o) && !goes_round(false, &o));
    o.values.insert("clock_rests_on_battery".into(), "0".into());
    assert!(goes_round(false, &o));
}
/// The clock's second hand. On battery it rests at 12 (the owner's pick) and the minute hand
/// still moves on the minute. `glide`: the power changed just now, so it goes there clockwise.
fn second_hand(
    host: &mut Host,
    mains: bool,
    glide: bool,
    motion: Motion,
) -> Result<Option<glass_ui::Done>> {
    const GLIDE: f32 = 600.;
    let moving = motion.live && !motion.fade && !motion.instant;
    let t = preview::time();
    let at = |later: f32| {
        std::f32::consts::TAU * (f32::from(t.wSecond) + f32::from(t.wMilliseconds) / 1000. + later)
            / 60.
    };
    if glide && !motion.fade && !motion.instant {
        // Set where it is drawn first: a running loop has no such value of its own.
        host.widget_turn(21, if mains { 0. } else { at(0.) }, 0.)?;
        let to = if mains {
            at(GLIDE / 1000. / motion.speed.max(0.1))
        } else {
            std::f32::consts::TAU
        };
        let done =
            host.batched(|h| h.ease(21, "RotationAngle", to, GLIDE, glass_ui::Curve::Out, motion))?;
        return Ok(Some(done));
    }
    let angle = if mains { at(0.) } else { 0. };
    host.widget_turn(21, angle, if moving && mains { 60. } else { 0. })?;
    Ok(None)
}
#[test]
fn the_second_hand_rests_on_battery() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (n, _) = controls(&ui, 10, &cue::Agenda::default(), &Data::fixture())?;
    let mut host = ui.host(Kind::Bar, &n, 100, false)?;
    let motion = Motion {
        live: true,
        fade: false,
        instant: false,
        ..Options::default().motion("widgets")
    };
    let runs = |h: &Host| {
        h.layer(21)
            .is_ok_and(|v| v.TryGetAnimationController(&"RotationAngle".into()).is_ok())
    };
    assert!(second_hand(&mut host, true, false, motion)?.is_none() && runs(&host));
    assert!(second_hand(&mut host, false, false, motion)?.is_none());
    assert!(!runs(&host), "nothing turns on battery");
    assert_eq!(host.layer(21)?.RotationAngle()?, 0.);
    // The power changes while it is seen: it glides, once, both ways.
    for mains in [true, false] {
        let done = second_hand(&mut host, mains, true, motion)?.expect("a glide");
        assert!(runs(&host));
        let end = Instant::now() + Duration::from_secs(3);
        while !done.finished() && Instant::now() < end {
            Input::pump(&mut [])?;
            Input::wait(&host, Duration::from_millis(5))?;
        }
        assert!(done.finished());
        second_hand(&mut host, mains, false, motion)?;
        assert_eq!(runs(&host), mains);
    }
    // Reduce motion: no glide.
    let calm = Motion {
        fade: true,
        ..motion
    };
    assert!(second_hand(&mut host, false, true, calm)?.is_none() && !runs(&host));
    Ok(())
}
#[test]
fn a_power_change_redraws_only_the_clock() -> Result<()> {
    let mut board = Board::new(false, &Options::default())?;
    assert!(board.mains);
    board.redraw.fill(false);
    board.powered(None);
    board.powered(Some(true));
    assert!(!board.hand_moves && !board.redraw.contains(&true));
    board.powered(Some(false));
    assert!(!board.mains && board.hand_moves && board.redraw[10]);
    assert_eq!(board.redraw.iter().filter(|r| **r).count(), 1);
    Ok(())
}
/// ms before a new widget window rises in, or None to just put it there. V1: at first
/// creation one after another, 80 ms apart; one added later rises alone; a rebuild of the
/// whole board (display change, Explorer restart) does not replay it.
fn entrance(appeared: bool, rebuild: bool, index: usize) -> Option<f32> {
    match (appeared, rebuild) {
        (false, _) => Some(index as f32 * 80.),
        (true, false) => Some(0.),
        (true, true) => None,
    }
}
/// A new widget window's entrance; on a dimmed board it ends up dimmed like the others.
fn first_show(host: &mut Host, dim: bool, delay: Option<f32>, motion: Motion) -> Result<()> {
    if dim {
        if delay.is_some() {
            host.arrive(1, [0., 18.], motion)?;
        }
        // Last: `arrive` leaves the layer fully opaque.
        host.widget_fade(1, 0.62, 0)?;
    } else if let Some(delay) = delay {
        let rise = glass_ui::Appear {
            ms: 260.,
            delay,
            offset: [0., 18.],
            scale: 1.,
            curve: glass_ui::Curve::Enter,
        };
        host.transition(1, rise, false, motion)?;
    }
    Ok(())
}
#[test]
fn a_new_widget_on_a_dimmed_board_stays_dimmed() -> Result<()> {
    let ui = Ui::new()?;
    let (n, _) = controls(&ui, 0, &cue::Agenda::default(), &Data::fixture())?;
    let mut host = ui.host(Kind::Bar, &n, 0, false)?;
    let motion = Options::default().motion("widgets_in");
    first_show(&mut host, true, Some(0.), motion)?;
    assert_eq!(host.layer(1)?.Opacity()?, 0.62);
    Ok(())
}
#[test]
fn widgets_stagger_only_when_first_created() {
    assert_eq!(entrance(false, false, 0), Some(0.));
    assert_eq!(entrance(false, false, 3), Some(240.));
    assert_eq!(entrance(true, false, 3), Some(0.));
    assert_eq!(entrance(true, true, 3), None);
}
impl<'a> Board<'a> {
    pub fn new(live: bool, o: &Options) -> Result<Self> {
        let area = Area::read()?;
        let tiles = if let Some(saved) = o.values.get("desktop_layout").and_then(|raw| decode(raw))
        {
            saved
        } else if live {
            let keys = [
                "calendar",
                "weather",
                "worldclock",
                "batteries",
                "system",
                "screentime",
                "photo",
                "stacks",
                "reminders",
                "meeting",
                "clock",
                "music",
            ];
            keys.iter()
                .enumerate()
                .filter_map(|(kind, k)| {
                    let enabled = match o.get(&format!("widget_{k}")) {
                        "1" | "on" | "true" => true,
                        "0" | "off" | "false" => false,
                        _ => matches!(kind, 0 | 1 | 3 | 7 | 8),
                    };
                    let pos = |axis| {
                        o.get(&format!("pos_{k}_{axis}"))
                            .parse::<f32>()
                            .ok()
                            .filter(|p| p.is_finite())
                            .map(|p| p.clamp(0., 32000.) as i32)
                    };
                    enabled.then(|| Tile {
                        kind,
                        size: o
                            .get(&format!("wsize_{k}"))
                            .parse::<usize>()
                            .unwrap_or(1)
                            .min(2),
                        x: pos("x").unwrap_or(24),
                        y: pos("y").unwrap_or(96),
                    })
                })
                .collect::<Vec<_>>()
        } else {
            area.arrange(
                &(0..6)
                    .map(|i| Tile {
                        kind: i,
                        x: 24 + 240 * (i / 3) as i32,
                        y: 96 + 168 * (i % 3) as i32,
                        size: 0,
                    })
                    .collect::<Vec<_>>(),
            )
        };
        let mut board = Self {
            hovered: None,
            file_lift: None,
            motion: None,
            bursts: Default::default(),
            rimmed: None,
            rim_at: None,
            mains: true,
            hand_moves: false,
            glide: None,
            appeared: false,
            saved: tiles,
            tiles: vec![],
            indices: vec![],
            hosts: vec![],
            data: if live {
                Data::default()
            } else {
                Data::fixture()
            },
            area,
            dirty: true,
            edit: false,
            open_gallery: false,
            feed: None,
            media: None,
            playing: None,
            suspended: false,
            resting: false,
            clicks: glass_sys::click_away::Watcher::new(preview::wake()),
            covered: false,
            gallery: false,
            pending: None,
            cached: Default::default(),
            dimmed: false,
            protection: Protection::new(Instant::now()),
            redraw: [false; NAMES.len()],
            last_minute: 0,
            day: 0,
            picker: None,
            drag: None,
            pull: None,
            pulled: None,
            sky_motion: None,
            placement: None,
            occupied: Vec::new(),
            last_cell: None,
            store: live.then(glass_core::settings_dir).flatten(),
            pop: None,
            want: None,
            flips: vec![],
            city_lookup: None,
            draft: String::new(),
            adds: vec![],
            saving: None,
            ticking: vec![],
            popped: vec![],
            restack: None,
            restacked: Instant::now(),
            visibility_check: Instant::now(),
            settle_stack: false,
        };
        if live {
            match o.get("files_source") {
                "desktop" => board.data.desktop_only = true,
                "downloads" => board.data.stack = Some("Downloads"),
                _ => {}
            }
        }
        board.reflow(area);
        board.subscribe();
        Ok(board)
    }
    fn reflow(&mut self, area: Area) {
        self.area = area;
        self.tiles.clear();
        self.indices.clear();
        for (i, &t) in self.saved.iter().enumerate() {
            if let Some(pos) = area.free(t, &self.tiles) {
                self.indices.push(i);
                self.tiles.push(pos)
            }
        }
    }
    pub fn add(&mut self, kind: usize, size: usize, [x, y]: [i32; 2]) {
        let mut next = self.tiles.clone();
        next.push(Tile { kind, size, x, y });
        let arranged = self.area.arrange(&next);
        if arranged.len() == next.len() {
            self.indices.push(self.saved.len());
            self.saved.push(*arranged.last().expect("added"));
            self.tiles = arranged;
            self.dirty = true;
            self.subscribe()
        }
    }
    /// The screen is off or the session locked (battery 1): no wakes and no loops until it
    /// is back. Data and art stay; the redraw on return starts the loops again.
    pub fn rest(&mut self, off: bool) {
        if self.resting != off {
            self.resting = off;
            self.dirty = true;
        }
    }
    pub fn gallery(&mut self, open: bool) {
        if self.gallery != open {
            self.gallery = open;
            if open {
                self.feed = None;
                self.media = None;
                self.data.player.suspend();
            } else {
                self.subscribe()
            }
        }
    }
    fn open_pile(&self) {
        let link = if self.data.stack == Some("Downloads") {
            widget_data::WidgetLink::Downloads
        } else {
            widget_data::WidgetLink::Desktop
        };
        link.open();
    }
    fn subscribe(&mut self) {
        if !self.suspended && !self.data.sample && !self.gallery {
            let keys: Vec<_> = self
                .tiles
                .iter()
                .filter(|t| t.kind != 11)
                .map(|t| KEYS[t.kind])
                .collect();
            // The gallery supplies every widget. A clock-only board never gets a
            // replacement packet, so drop unselected images on subscription.
            self.pending = None;
            self.cached.truncate(self.tiles.len());
            if !keys.contains(&"weather") {
                scene::release_landscape();
                self.data.prior_cover = None;
            }
            if !keys.contains(&"photo") {
                self.data.snapshot.photo = None;
            }
            if !keys.contains(&"stacks") {
                self.data.snapshot.recent = Vec::new();
                self.data.snapshot.stacks = Vec::new();
                self.data.all_piles = Vec::new();
            }
            if self.tiles.iter().any(|t| t.kind == 11) {
                self.media = Some(widget_data::start_selected(preview::wake(), &["music"]));
            } else {
                self.media = None;
                self.data.player.suspend();
                self.data.player = Default::default();
                self.data.snapshot.cover = None;
                self.data.snapshot.music = Vec::new();
                self.data.snapshot.song = Default::default();
                self.data.snapshot.tint = None;
            }
            self.feed = Some(widget_data::start_selected(preview::wake(), &keys));
        }
    }
    /// Windows' word on the power line (None: it does not know, taken as plugged in).
    fn powered(&mut self, ac: Option<bool>) {
        let mains = ac != Some(false);
        if self.mains != mains {
            self.mains = mains;
            self.hand_moves = true;
            self.redraw[10] = true;
        }
    }
    pub fn wait(&self) -> Duration {
        // Losing the last fullscreen/capture event must not leave the board
        // asleep until the next minute. Hidden hosts receive no input events.
        if self.suspended {
            return Duration::from_secs(10);
        }
        if self.resting && self.saving.is_none() && self.ticking.is_empty() {
            return Duration::from_secs(60);
        }
        let base = if self.saving.is_some() {
            Duration::from_millis(50)
        } else if !self.covered && !self.hosts.is_empty() && self.tiles.iter().any(|t| t.kind == 11)
        {
            self.data.player.wait()
        } else if self.covered {
            Duration::from_secs(5)
        } else {
            Duration::from_secs(60)
        };
        // A tick leaving the list, the stack order being put back, a popup losing focus.
        self.ticking
            .iter()
            .filter(|_| self.saving.is_none())
            .map(|t| t.1)
            .chain(self.restack)
            .chain(self.flip_left())
            .chain((self.pull.as_ref()).and_then(|p| Some(Instant::now() + p.wait()?)))
            .chain(self.glide.as_ref().map(|g| Instant::now() + g.left()))
            .chain(self.rim_at.filter(|_| self.drag.is_none()))
            .chain((!self.hosts.is_empty() && self.drag.is_none()).then_some(self.visibility_check))
            .min()
            .map_or(base, |t| {
                base.min(t.saturating_duration_since(Instant::now()))
            })
    }
    /// Every window the board owns, tiles first and then its popup (if one is open), in the
    /// order `event` indexes them.
    pub fn parts(&mut self) -> Vec<(&mut Input, &mut Host<'a>, &[usize])> {
        if self.suspended {
            return Vec::new();
        }
        self.hosts
            .iter_mut()
            .map(Surface::parts)
            .chain(self.pop.as_mut().map(|p| p.surface.parts()))
            .collect()
    }
    /// Windows came, went or minimised (Show Desktop): the widgets go back just above the desktop
    /// once things settle, so apps still cover them but Win+D does not.
    pub fn restack_soon(&mut self) {
        let at = (Instant::now() + Duration::from_millis(150))
            .max(self.restacked + Duration::from_millis(400));
        self.restack.get_or_insert(at);
        // A gesture can put the icon view back in front AFTER the foreground
        // event. Check once more after the Explorer animation has settled.
        self.visibility_check = self.visibility_check.min(at + Duration::from_millis(240));
    }
    pub fn restack_due(&self) -> bool {
        self.restack.is_some_and(|t| Instant::now() >= t)
    }
    pub fn visibility_due(&self) -> bool {
        !self.suspended
            && self.drag.is_none()
            && !self.hosts.is_empty()
            && Instant::now() >= self.visibility_check
    }
    fn missing_host(&self) -> bool {
        self.hosts.iter().any(|s| {
            !s.host.visible()
                || s.host.desktop_owner() == Some(false)
                || widget_data::behind_desktop(s.host.hwnd().0 as isize)
        })
    }
    fn resume(&mut self) {
        if std::mem::take(&mut self.suspended) {
            self.rimmed = None;
            // tick checks the display before re-anchoring hidden HWNDs. Keep
            // cached trees for unaffected tiles; only the player lost its feed.
            self.restack = None;
            self.visibility_check = Instant::now();
            if self.tiles.iter().any(|t| t.kind == 11) {
                self.redraw[11] = true;
            }
            // The clouds move again.
            self.redraw[1] |= self.tiles.iter().any(|t| t.kind == 1);
        }
    }
    fn drag_cell(&self, drag: &Drag) -> Tile {
        let original = self.tiles[drag.index];
        let mut t = original;
        t.x += drag.delta[0] * 100 / self.area.percent;
        t.y += drag.delta[1] * 100 / self.area.percent;
        self.area.snapped(t)
    }
    /// A widget lies on the desktop itself: its rim bends the wallpaper there. The one in the
    /// hand has none, a picture of where it was would travel along.
    fn rims(&mut self) -> Result<()> {
        if self.data.sample || cfg!(test) {
            return Ok(());
        }
        if let Some(drag) = &self.drag {
            self.rim_at = Some(Instant::now() + Duration::from_millis(300));
            if self.rimmed.take().is_some()
                && let Some(s) = self.hosts.get(drag.index)
            {
                s.host.backing(false)?;
            }
            return Ok(());
        }
        if self.rim_at.is_some_and(|at| Instant::now() < at) {
            return Ok(());
        }
        self.rim_at = None;
        let look = Some(glass_ui::preferences_epoch());
        if self.rimmed != look {
            let mut ready = true;
            for s in &self.hosts {
                ready &= s.host.backing(true)?;
            }
            // Still being read: the next wake asks again (one comes).
            self.rimmed = look.filter(|_| ready);
        }
        Ok(())
    }
    /// A sideways pull on the Weather widget slides through its hours; false: not one.
    fn pull_to(&mut self, index: usize, [x, y]: [i32; 2]) -> bool {
        let t = self.tiles[index];
        let held = (self.pull.as_ref()).is_some_and(|p| p.index == index && p.held);
        if t.kind != 1 || self.edit || self.drag.is_some() || !held && x.abs() <= y.abs() {
            return false;
        }
        let Some(s) = self.hosts.get(index) else {
            return false;
        };
        let dx = x as f32 / s.host.scale();
        if self.pull.as_ref().is_none_or(|p| p.index != index) {
            if self.flips.iter().any(|f| f.index == index) || self.data.weather_status.is_some() {
                return false;
            }
            let Some(motion) = self.sky_motion else {
                return false;
            };
            let size = t.extent().map(|v| v as u32);
            let new = scene::Pull::new(index, &self.data, size, motion, preview::wake());
            if new.is_none() {
                return false;
            }
            self.pull_over();
            self.pull = new;
        }
        if let Some(p) = &mut self.pull {
            p.drag(dx, !held);
        }
        true
    }
    /// The still picture comes back on the next tick.
    fn pull_over(&mut self) {
        if let Some(p) = self.pull.take() {
            self.pulled = Some(p.index);
            self.redraw[1] = true;
        }
    }
    fn slide(&mut self, ui: &'a Ui) -> Result<()> {
        let Some(p) = &mut self.pull else {
            return Ok(());
        };
        let i = p.index;
        let on = match (self.tiles.get(i), self.hosts.get_mut(i)) {
            (Some(&t), Some(s)) if t.kind == 1 && !self.edit && !self.dirty => {
                p.show(ui, &mut s.host, &mut self.data, t, self.hovered == Some(i))
            }
            _ => Ok(false),
        };
        if !matches!(on, Ok(true)) {
            self.pull_over();
        }
        on.map(|_| ())
    }
    pub(super) fn drag_preview(&mut self, ui: &'a Ui) {
        // (A failure has put the still picture back.)
        let _ = self.slide(ui);
        // Only looks: a failure keeps the plain rim.
        let _ = self.rims();
        if let Some(motion) = self.motion
            && self.preview_drop(ui, motion).is_err()
        {
            self.placement = None;
        }
    }
    fn preview_drop(&mut self, ui: &'a Ui, motion: Motion) -> Result<()> {
        let Some(drag) = &self.drag else {
            return Ok(());
        };
        if self.tiles.get(drag.index).is_none() {
            return Ok(());
        }
        let cell = self.drag_cell(drag);
        if self.last_cell == Some(cell) {
            return Ok(());
        }
        self.last_cell = Some(cell);
        let next = self
            .area
            .free(cell, &self.occupied)
            .unwrap_or(self.tiles[drag.index]);
        if let Some((host, at)) = self.placement.as_mut() {
            if *at != next {
                let [x, y] = self.area.pixel(next);
                widget_data::move_to(host.hwnd().0 as isize, x, y);
                let dx = (at.x - next.x).clamp(-12, 12) as f32;
                let dy = (at.y - next.y).clamp(-12, 12) as f32;
                host.arrive(1, [dx, dy], motion)?;
                *at = next;
            }
            return Ok(());
        }
        let [w, h] = next.extent();
        let outline = Node::leaf(
            w as u32,
            h as u32,
            Paint::Rect {
                argb: 0x244ca6ff,
                radius: 22.,
                border: Some(0xb0ffffff),
            },
        )?
        .continuous(true)
        .keyed(1);
        let mut host = ui.host(Kind::Bar, &outline, 0, false)?;
        host.place(self.area.pixel(next), 22., 0)?;
        host.transition(1, glass_ui::Appear::ENTER, false, motion)?;
        grid::show(&host, next, self.area, false)?;
        self.placement = Some((host, next));
        Ok(())
    }
    /// A day picked in the Calendar lasts until the date changes.
    fn new_day(&mut self, today: i64) {
        if std::mem::replace(&mut self.day, today) != today {
            self.data.picked = None;
        }
    }
    pub fn tick(&mut self, ui: &'a Ui, o: &Options, a: &cue::Agenda, hidden: bool) -> Result<()> {
        if let Some(result) = self.picker.as_ref().map(|r| r.try_recv())
            && !matches!(result, Err(std::sync::mpsc::TryRecvError::Empty))
        {
            self.picker = None;
            if let Ok(Some(path)) = result {
                Options::save("widget_photo", &path);
                self.feed = None;
            }
        }
        if self.hosts.iter().any(|s| !s.host.desktop_host_alive()) {
            // Explorer can restart while owning a desktop popup. Do not
            // attach new visuals to dead HWNDs or carry a stale drag across.
            self.drag = None;
            self.placement = None;
            self.hovered = None;
            self.front_now();
            self.hosts.clear();
            self.dirty = true;
        }
        if hidden {
            self.settle_stack = false;
            self.restack = None;
            if self.suspended {
                return Ok(());
            }
            self.suspended = true;
            self.front_now();
            if let Some(hovered) = self.hovered.take().and_then(|i| self.tiles.get(i)) {
                self.redraw[hovered.kind] = true;
            }
            self.file_hover(None);
            self.drag = None;
            self.placement = None;
            for s in &mut self.hosts {
                s.host.conceal();
                s.input = Input::default();
            }
            self.feed = None;
            self.pending = None;
            self.media = None;
            self.data.player.suspend();
            self.playing = None;
            self.data.prior_cover = None;
            self.bursts.clear();
            self.keep_draft();
            self.want = None;
            self.clicks.watch(None);
            return Ok(());
        }
        self.resume();
        if self.edit {
            self.front_now();
        }
        if self.drag.is_some() {
            self.rims()?;
            // The outline is optional. A failed allocation must not tear down the board.
            if self.preview_drop(ui, o.motion("widgets")).is_err() {
                self.placement = None;
            }
            // Keep the window under the pointer even across a feed or minute change.
            self.settle_stack = false;
            self.restack = None;
            return Ok(());
        }
        let mut area = Area::read()?;
        let motion = o.motion("widgets");
        let now = Instant::now();
        let enabled = !self.data.sample
            && !self.tiles.is_empty()
            && !matches!(o.get("oled_protection"), "0" | "false" | "off");
        let old_dim = self.protection.dim;
        self.protection.dim = enabled
            && !self.edit
            && (self.pop.is_none() || self.keys_held())
            && glass_sys::rest::level() == glass_sys::rest::Level::Idle;
        let shift = if enabled && motion.live && !motion.instant && !motion.fade {
            drift(now.duration_since(self.protection.started))
        } else {
            [0; 2]
        };
        let moved = self.protection.shift != shift;
        for (axis, offset) in shift.into_iter().enumerate() {
            self.area.origin[axis] += offset - self.protection.shift[axis];
            area.origin[axis] += offset;
        }
        self.protection.shift = shift;
        if area != self.area {
            self.front_now();
            self.reflow(area);
            self.keep_draft();
            self.want = None;
            self.feed = None;
            self.hosts.clear();
            self.dirty = true
        } else if moved {
            self.rimmed = None;
            self.snap();
        }
        if old_dim != self.protection.dim {
            let (alpha, ms) = if self.protection.dim {
                (0.62, 900)
            } else {
                (1., 180)
            };
            for surface in &self.hosts {
                surface
                    .host
                    .widget_fade(1, alpha, if motion.instant { 0 } else { ms })?;
            }
        }
        if let Some((slot, rx)) = &self.city_lookup
            && let Ok(value) = rx.try_recv()
        {
            let slot = *slot;
            self.city_lookup = None;
            match value {
                Some(city) => {
                    self.save_city(slot, Some(city));
                    if self
                        .pop
                        .as_ref()
                        .is_some_and(|p| matches!(p.kind, pop::Pop::City { .. }))
                        && self.data.weather_status.is_none()
                    {
                        self.pop = None;
                    }
                }
                None => {
                    self.data.weather_status = Some("Location unavailable. Enter a city.");
                    self.redraw[1] = true;
                    if let Some(p) = &mut self.pop
                        && let pop::Pop::City { failed, .. } = &mut p.kind
                    {
                        *failed = true;
                        p.stale = true;
                    }
                }
            }
        }
        if let Some((kind, at)) = self.want.take() {
            let (w, h) = match kind {
                pop::Pop::City { .. } | pop::Pop::Reminder { .. } => (pop::FIELD_W, pop::FIELD_H),
                pop::Pop::File { .. } => (pop::MENU_W, pop::height(pop::MENU_ROWS.len())),
                pop::Pop::Keys => (1, 1),
                pop::Pop::Widget { kind, extra, .. } => (
                    pop::MENU_W,
                    pop::height(pop::EDIT.len() + pop::links(kind).len() + extra.len()),
                ),
            };
            let px = |v: u32| (v as i32 * area.percent / 100).max(1);
            // Keep it on the work area.
            let x = at[0].clamp(
                area.origin[0],
                (area.origin[0] + area.width * area.percent / 100 - px(w)).max(area.origin[0]),
            );
            let y = at[1].clamp(
                area.origin[1],
                (area.origin[1] + (area.height + 100) * area.percent / 100 - px(h))
                    .max(area.origin[1]),
            );
            self.pop = pop::Popup::open(ui, kind, [x, y], motion).ok();
        }
        let sample = self.data.sample;
        self.clicks.watch(
            (self.pop.as_ref())
                .filter(|p| !sample && !matches!(p.kind, pop::Pop::Keys))
                .map(|p| p.surface.host.hwnd().0 as isize),
        );
        let outside = self.clicks.pressed();
        if let Some(p) = &mut self.pop {
            if p.focus.lost() || outside {
                self.keep_draft();
            } else if p.stale {
                p.refresh(ui, motion)?;
            }
        }
        // A visibility loss or Explorer rebinding its icon view can happen
        // without a foreground change. Recover before the cached-row fast path.
        let check = self.visibility_due();
        if check {
            self.visibility_check = Instant::now() + Duration::from_secs(3);
        }
        // During Win+D restore a tile can cover an app even though it is
        // visible. Re-anchor the whole group once after the animation, in
        // both directions. Never perpetuate this on periodic checks.
        let due = self.restack_due();
        let settle = check && self.settle_stack;
        if due || settle || (check && !self.dirty && self.missing_host()) {
            // A prior settle check can run before a new swipe is due.
            if due {
                self.restack = None;
            }
            self.restacked = Instant::now();
            self.settle_stack = due;
            if due {
                self.visibility_check = self
                    .visibility_check
                    .min(self.restacked + Duration::from_millis(240));
            }
            // Never while a tile is in the hand: it is not where the layout says.
            if self.drag.is_none() && self.hosts.len() == self.tiles.len() {
                for (s, t) in self.hosts.iter().zip(&self.tiles) {
                    grid::show(&s.host, *t, self.area, self.dimmed)?;
                }
            }
        }
        if (due || check) && self.hosts.iter().any(|s| s.host.desktop_owner().is_some()) {
            // A swipe back need not produce input on this thread. Release
            // the desktop binding promptly even if its foreground event was lost.
            self.visibility_check = self
                .visibility_check
                .min(Instant::now() + Duration::from_millis(240));
        }
        if self.feed.is_none() && !self.tiles.is_empty() {
            self.subscribe()
        }
        self.slide(ui)?;
        let dim = o.get("dim_widgets") == "1" && feed::dimmed(self.dimmed);
        if self.dimmed != dim {
            self.dimmed = dim;
            self.dirty = true
        }
        let minute = feed::now() / (60 * feed::SECOND);
        let mut refresh = self.last_minute != minute;
        let mut photo_changed = false;
        let mut sky_changed = refresh;
        // (Windows wakes this thread when the plug goes in or out.)
        if !self.data.sample && self.tiles.iter().any(|t| t.kind == 10) {
            self.powered(glass_sys::status::power().ok().and_then(|p| p.ac));
        }
        if self.glide.as_ref().is_some_and(glass_ui::Done::finished) {
            self.glide = None;
            self.redraw[10] = true;
        }
        refresh |= self.redraw.contains(&true);
        refresh |= self.flips_due();
        let mut history_changed = false;
        self.last_minute = minute;
        if refresh {
            self.new_day(feed::today());
        }
        if let Some(data) = self
            .pending
            .take()
            .or_else(|| self.feed.as_ref()?.try_recv().ok())
        {
            photo_changed = match (&self.data.snapshot.photo, &data.photo) {
                (None, None) => false,
                (Some(a), Some(b)) => !std::sync::Arc::ptr_eq(&a.pixels, &b.pixels),
                _ => true,
            };
            let mut data = data;
            // The first packet after a refresh contains local data only. It
            // must not clear either city while Open-Meteo is still pending.
            for city in 0..2 {
                let rows = &data.weather[city];
                let before = &self.data.snapshot.weather[city];
                let failed = rows.get(1).is_some_and(|r| r == "Weather unavailable");
                let retain = rows.is_empty() || (failed && rows.first() == before.first());
                if retain && before.len() > 1 {
                    data.weather[city] = before.clone();
                    data.forecast[city] = self.data.snapshot.forecast[city].clone();
                }
                if !data.weather[city].is_empty()
                    && (!retain || failed)
                    && self.data.weather_stale[city] != failed
                {
                    self.data.weather_stale[city] = failed;
                    sky_changed = true;
                }
            }
            sky_changed |= self.data.snapshot.forecast != data.forecast;
            if !data.system.is_empty() {
                let history = &mut self.data.history;
                if history.len() >= 40 {
                    history.pop_front();
                }
                history.push_back(cards::sample(&data.system));
                history_changed = true;
            }
            if self.media.is_some() {
                data.music = std::mem::take(&mut self.data.snapshot.music);
                data.cover = self.data.snapshot.cover.take();
                data.tint = self.data.snapshot.tint;
            }
            self.data.all_piles.clone_from(&data.stacks);
            if self.data.desktop_only {
                data.stacks.retain(|p| p.0 != "Downloads");
            }
            self.data.usage.observe(&data.usage);
            if self.media.is_none() && self.gallery && self.tiles.iter().any(|t| t.kind == 11) {
                self.data.player.accept(&data.song, o)?;
            }
            if self
                .data
                .stack
                .is_some_and(|g| !data.stacks.iter().any(|s| s.0 == g))
            {
                self.data.stack = None;
                self.data.file_offset = 0;
            }
            if let Some(group) = self.data.stack {
                let n = data.recent.iter().filter(|f| f.group == group).count();
                let room = self
                    .tiles
                    .iter()
                    .find(|t| t.kind == 7)
                    .map_or(1, |t| (t.extent()[1] as usize - 44) / cards::ROW_H as usize);
                self.data.file_offset = self.data.file_offset.min(n.saturating_sub(room));
            }
            if self.data.stack.is_some() || self.data.scrub.is_some() {
                self.redraw[7] |= self.data.snapshot.recent.len() != data.recent.len()
                    || self
                        .data
                        .snapshot
                        .recent
                        .iter()
                        .zip(&data.recent)
                        .any(|(a, b)| {
                            a.path != b.path || a.at != b.at || a.icon.is_some() != b.icon.is_some()
                        });
            }
            self.data.snapshot = data;
            refresh = true;
        }
        let music = self.tiles.iter().position(|t| t.kind == 11);
        let covered = !self.data.sample
            && music
                .and_then(|i| self.hosts.get(i))
                .is_some_and(|s| widget_data::covered(s.host.hwnd().0 as isize));
        if covered && !self.covered {
            self.data.player.flush();
        }
        if !covered && self.covered {
            refresh = true;
        }
        self.covered = covered;
        if let Some(media) = &self.media {
            let mut latest = None;
            while let Ok(snapshot) = media.try_recv() {
                latest = Some(snapshot)
            }
            if let Some(snapshot) = latest {
                self.data.player.accept(&snapshot.song, o)?;
                self.data.snapshot.music = snapshot.music;
                self.data.snapshot.cover = snapshot.cover;
                self.data.snapshot.tint = snapshot.tint;
            }
        }
        let player_only = !refresh && !self.dirty && self.hosts.len() == self.tiles.len();
        if music.is_some() && !covered && !self.resting {
            refresh |= self.data.player.tick();
        }
        self.hosts.truncate(self.tiles.len());
        if !refresh && !self.dirty && self.hosts.len() == self.tiles.len() {
            return self.rims();
        }
        if self.dirty || self.hosts.len() != self.tiles.len() {
            self.rimmed = None;
        }
        self.data.breathe = motion.live && !motion.fade && !motion.instant;
        self.motion = Some(motion);
        if self.dirty {
            self.pull_over();
        }
        let pulled = self.pull.as_ref().map(|p| p.index);
        let back = self.pulled.take();
        let rebuild = self.hosts.is_empty();
        for (i, t) in self.tiles.iter().copied().enumerate() {
            if player_only && t.kind != 11 || pulled == Some(i) {
                continue;
            }
            let mut rows = self.data.rows(t.kind, a);
            if t.kind == 11 {
                rows.push(self.data.player.key());
            }
            if !self.dirty
                && !self.redraw[t.kind]
                && !self.flip_due(i)
                && self.hosts.len() == self.tiles.len()
                && (t.kind != 6 || !photo_changed)
                && (t.kind != 1 || !sky_changed)
                && (t.kind != 4 || !history_changed)
                && self.cached.get(i) == Some(&rows)
            {
                continue;
            }
            self.cached.resize_with(self.tiles.len(), Vec::new);
            self.cached[i] = rows;
            let reset_eq = t.kind == 11
                && (self.dirty || self.hosts.get(i).is_none_or(|s| s.host.layer(90).is_err()));
            // The front and the back: both only while it turns (`flip`).
            let sides = self.sides(i);
            let n = if sides[1] {
                flip::sides(ui, t, &self.data, a, self.second(t.kind), sides)?
            } else {
                tile(ui, t, &self.data, a, self.edit, true)?
            };
            if let Some(s) = self.hosts.get_mut(i) {
                if back == Some(i) {
                    s.host.set_tree(n)?;
                } else {
                    s.host.animate_tree(n, motion)?;
                }
                if !self.dirty && sides[0] {
                    if t.kind != 11 && !self.redraw[t.kind] {
                        let refresh = o.motion("widget_refresh");
                        s.host.refresh_icon(4, refresh, self.hovered == Some(i))?;
                    } else {
                        s.host
                            .seed(4, 1., if self.hovered == Some(i) { 1. } else { 0. })?;
                    }
                }
            } else {
                let mut host = ui.host(Kind::Bar, &n, 0, false)?;
                host.place(self.area.pixel(t), 22., 0)?;
                let delay = entrance(self.appeared, rebuild, i);
                first_show(&mut host, self.protection.dim, delay, o.fresh("widgets_in"))?;
                self.hosts.push(Surface {
                    host,
                    input: Input::default(),
                    keys: vec![1, 4, 40],
                });
            }
            let over = self.flipped(i);
            let second = over && self.second(t.kind);
            let s = &mut self.hosts[i];
            s.input
                .report_moves(t.kind == 7 && !self.edit && self.data.stack.is_none());
            let empty = blank(t.kind, &self.cached[i], &self.data);
            s.keys = targets(t.kind, self.edit, self.data.stack.is_some(), empty);
            if over {
                s.keys = flip::targets(t.kind, &self.data, second);
            } else if t.kind == 11 && !self.edit {
                s.keys
                    .extend((500..=591).filter(|&id| s.host.layer(id).is_ok()))
            }
            if t.kind == 10 && sides[0] && (self.glide.is_none() || self.hand_moves || self.dirty) {
                let glide = self.hand_moves && !self.dirty && s.host.visible();
                let goes = goes_round(self.mains, o);
                self.glide = second_hand(&mut s.host, goes, glide, motion)?;
            }
            let host = &s.host;
            let moving = motion.live && !motion.fade && !motion.instant;
            let active = moving && !self.resting;
            if !scene::kept(t.kind, sides[0]) {
                self.bursts.remove(&(host.hwnd().0 as isize));
            }
            match t.kind {
                _ if !sides[0] => {}
                1 => {
                    let own = o.fresh("weather");
                    self.sky_motion = Some(own);
                    let motion = Motion {
                        live: own.live && active,
                        ..own
                    };
                    let seen = self.bursts.entry(host.hwnd().0 as isize).or_default();
                    scene::animate(host, &self.data, motion, self.data.prior_cover, seen)?
                }
                6 if host.layer(8).is_ok() && photo_changed => host.stagger(8, 0, false, motion)?,
                7 if self.data.stack.is_none() && !self.cached[i].is_empty() => {
                    // Native rotation about each back card's centre. No extra
                    // images, animation timers or per-frame rasterization.
                    for (i, (_, count)) in self.data.snapshot.stacks.iter().enumerate() {
                        for j in 1..(*count).min(3) {
                            host.widget_turn(
                                1000 + i * 8 + j,
                                if j == 1 { 0.11 } else { -0.16 },
                                0.,
                            )?;
                        }
                    }
                }
                7 if host.layer(62).is_ok() && self.dirty => host.arrive(62, [6., 2.], motion)?,
                3 => {
                    for id in 70..73 {
                        if host.layer(id).is_ok() {
                            host.repeat(id, glass_ui::Loop::Pulse, 0., 15, active)?
                        }
                    }
                }
                11 if host.layer(90).is_ok() => {
                    let playing = self.data.player.info.playing && active;
                    if reset_eq || self.playing != Some(playing) {
                        for j in 0..32 {
                            crate::animations::bar(host, 90 + j, j, 30, playing)?;
                        }
                    }
                }
                8 => {
                    // A tick pops in on the bouncy spring (the ring first, the tick a beat later).
                    let bounce = Motion {
                        preset: Preset::Bouncy,
                        ..motion
                    };
                    for &id in &self.popped {
                        for (slot, scale, delay) in [(0, 0.55, 0.), (3, 0.3, 60.)] {
                            let key = cards::rkey(id, slot);
                            if host.layer(key).is_ok() {
                                host.transition(
                                    key,
                                    glass_ui::Appear {
                                        scale,
                                        ms: 260.,
                                        delay,
                                        ..glass_ui::Appear::ENTER
                                    },
                                    false,
                                    bounce,
                                )?;
                            }
                        }
                    }
                }
                _ => {}
            }
            if self.dirty || !host.visible() {
                if sides[0] {
                    host.seed(4, 1., if self.hovered == Some(i) { 1. } else { 0. })?;
                }
                grid::show(host, t, self.area, self.dimmed)?;

                host.repeat(
                    1,
                    glass_ui::Loop::Wobble,
                    i as f32 * 0.17,
                    30,
                    self.edit && active,
                )?;
            }
        }
        if !self.flips.is_empty() {
            self.flips_drawn(o.fresh("widget_flip"))?;
        }
        self.appeared |= !self.hosts.is_empty();
        self.hand_moves = false;
        self.redraw.fill(false);
        self.popped.clear();
        if !player_only && self.tiles.iter().any(|t| t.kind == 1) {
            self.data.prior_cover = Some(scene::cover(&self.data));
        }
        self.playing = Some(
            self.data.player.info.playing
                && motion.live
                && !motion.instant
                && !motion.fade
                && !self.resting,
        );
        self.dirty = false;
        self.rims()
    }
    fn city_field(&mut self, tile: Tile, slot: usize) {
        self.city_lookup = None;
        self.data.weather_status = None;
        self.redraw[1] = true;
        self.want = Some((
            pop::Pop::City {
                slot,
                draft: String::new(),
                high: None,
                failed: false,
            },
            self.area.pixel(tile),
        ));
    }
    fn lookup(&mut self, slot: usize, query: Option<String>) {
        if !self.data.sample && self.city_lookup.is_none() {
            self.city_lookup = Some((slot, widget_data::lookup_city(query, preview::wake())));
            self.data.weather_status = Some("Looking up location…");
            self.redraw[1] = true;
        }
    }
    fn save_city(&mut self, slot: usize, city: Option<widget_data::City>) {
        self.city_lookup = None;
        self.redraw[1] = true;
        let keys = if slot == 0 {
            ["weather_city", "weather_lat", "weather_lon"]
        } else {
            ["weather_city2", "weather_lat2", "weather_lon2"]
        };
        let values = city.as_ref().map_or([""; 3], |c| {
            [c.name.as_str(), c.lat.as_str(), c.lon.as_str()]
        });
        if let Some(dir) = &self.store {
            if glass_core::Settings::open(dir, None)
                .and_then(|mut s| s.set_many(keys.into_iter().zip(values)))
                .is_err()
            {
                self.data.weather_status = Some("Could not save location.");
                return;
            }
        } else if !self.data.sample {
            self.data.weather_status = Some("Could not save location.");
            return;
        }
        self.data.city = if city.is_some() { slot } else { 0 };
        self.data.selected_day = None;
        self.data.weather_status = None;
        self.data.weather_stale[slot] = false;
        self.data.snapshot.forecast[slot] = Default::default();
        self.data.snapshot.weather[slot] = city.map_or_else(Vec::new, |c| vec![c.name]);
        self.pending = None;
        self.feed = None;
    }
    fn keep_draft(&mut self) {
        if let Some(p) = self.pop.take()
            && let pop::Pop::Reminder { draft, .. } = p.kind
        {
            self.draft = draft;
        }
    }
    fn new_reminder(&mut self, tile: Tile) {
        self.want = Some((
            pop::Pop::Reminder {
                draft: self.draft.clone(),
                high: None,
                failed: false,
            },
            self.area.pixel(tile),
        ));
    }
    /// Everything the popup (reminder field or file menu) was asked to do.
    fn pop_event(&mut self, e: Event) {
        enum Next {
            Keep,
            Close,
            Add(String),
            Find(usize, String),
            File(usize, String),
            Widget(usize, usize, Option<u64>, usize),
        }
        if self.keys_held() {
            if e == Event::Close {
                self.turn_back();
            }
            return;
        }
        let Some(p) = &mut self.pop else { return };
        if self.saving.as_ref().is_some_and(|w| w.id.is_none())
            && matches!(p.kind, pop::Pop::Reminder { .. })
            && !matches!(e, Event::Close)
        {
            return;
        }
        let next = match (&mut p.kind, e) {
            (_, Event::Close) => Next::Close,
            (
                pop::Pop::City { draft, slot, .. },
                Event::Character(13) | Event::Activate(pop::SAVE),
            ) if !draft.trim().is_empty() => Next::Find(*slot, draft.clone()),
            (pop::Pop::City { .. }, Event::Activate(pop::CLOSE)) => Next::Close,
            (
                pop::Pop::City {
                    draft,
                    high,
                    failed,
                    ..
                },
                Event::Character(c),
            ) => {
                if self.city_lookup.is_none() {
                    type_unit(draft, high, c);
                    *failed = false;
                    p.stale = true;
                }
                Next::Keep
            }
            (pop::Pop::Reminder { draft, .. }, Event::Character(13))
            | (pop::Pop::Reminder { draft, .. }, Event::Activate(pop::SAVE)) => {
                Next::Add(draft.clone())
            }
            (pop::Pop::Reminder { .. }, Event::Activate(pop::CLOSE)) => Next::Close,
            (
                pop::Pop::Reminder {
                    draft,
                    high,
                    failed,
                },
                Event::Character(c),
            ) => {
                *failed = false;
                type_unit(draft, high, c);
                p.stale = true;
                Next::Keep
            }
            (
                pop::Pop::Widget {
                    index,
                    reminder,
                    extra,
                    ..
                },
                Event::Activate(id),
            ) if id >= pop::ROW => Next::Widget(*index, id - pop::ROW, *reminder, extra.len()),
            (pop::Pop::Widget { hover, .. } | pop::Pop::File { hover, .. }, Event::Hover(id)) => {
                let row = id.and_then(|v| v.checked_sub(pop::ROW));
                if *hover != row {
                    *hover = row;
                    p.stale = true;
                }
                Next::Keep
            }
            (pop::Pop::File { path, .. }, Event::Activate(id)) if id >= pop::ROW => {
                Next::File(id - pop::ROW, path.clone())
            }
            _ => Next::Keep,
        };
        match next {
            Next::Keep => {}
            Next::Find(slot, query) => self.lookup(slot, Some(query)),
            Next::Close => {
                if matches!(p.kind, pop::Pop::City { .. }) {
                    self.city_lookup = None;
                    self.data.weather_status = None;
                    self.redraw[1] = true;
                } else {
                    self.draft.clear();
                }
                self.pop = None;
            }
            Next::Add(draft) => {
                if self.saving.as_ref().is_some_and(|w| w.id.is_none()) || !self.adds.is_empty() {
                    return;
                }
                let (title, due) = reminders::parse(&draft, reminders::Local::now());
                if !title.is_empty() {
                    self.adds.push((title, due));
                }
            }
            Next::Widget(index, row, reminder, extra) => {
                self.widget_row(index, row, reminder, extra);
            }
            Next::File(row, path) => {
                if !self.data.sample {
                    match row {
                        0 => {
                            widget_data::open_path(&path);
                        }
                        1 => {
                            glass_sys::search::reveal(Path::new(&path));
                        }
                        2 => {
                            glass_sys::app_actions::copy_text(&path);
                        }
                        3 => glass_sys::desktop::dock::recycle(vec![path.into()]),
                        _ => {}
                    }
                }
                self.pop = None;
            }
        }
    }
    /// A row of a widget's menu, counted over its links, its own `extra` rows and `pop::EDIT`.
    /// A widget's back (`flip`) picks from the same rows.
    fn widget_row(&mut self, index: usize, row: usize, reminder: Option<u64>, extra: usize) {
        // Windows requires the requesting UI to still be in front.
        if self.tiles.get(index).is_some_and(|t| t.kind == 1) && row == pop::links(1).len() {
            self.lookup(0, None);
            self.close_menu();
            // Only the front tells how it went.
            if self.flipped(index) {
                self.turn(index);
            }
            return;
        }
        self.close_menu();
        if index >= self.tiles.len() {
            return;
        }
        let links = pop::links(self.tiles[index].kind);
        if let Some((_, link)) = links.get(row) {
            if !self.data.sample {
                link.open();
            }
            return;
        }
        let tile = self.tiles[index];
        let row = row - links.len();

        if row < extra {
            if tile.kind == 1 {
                match row {
                    1 | 2 => self.city_field(tile, row - 1),
                    3 => {
                        self.data.hourly = !self.data.hourly;
                        self.data.selected_day = None;
                        self.redraw[1] = true;
                    }
                    4 => self.save_city(1, None),
                    _ => {}
                }
            } else if tile.kind == 7 {
                if row == 0 && !self.data.sample {
                    self.open_pile();
                } else if (2..=4).contains(&row) {
                    if !self.data.sample {
                        Options::save(
                            "files_source",
                            match row {
                                2 => "desktop",
                                3 => "downloads",
                                _ => "all",
                            },
                        );
                    }
                    self.data.desktop_only = row == 2;
                    self.data.stack = match row {
                        2 => None,
                        3 => Some("Downloads"),
                        _ => None,
                    };
                    self.data.snapshot.stacks = self.data.all_piles.clone();
                    if self.data.desktop_only {
                        self.data.snapshot.stacks.retain(|p| p.0 != "Downloads");
                    }
                    self.data.scrub = None;
                    self.data.file_offset = 0;
                    self.redraw[7] = true;
                } else if row == 1
                    && let Some(dir) = &self.store
                    && let Ok(mut s) = glass_core::Settings::open(dir, None)
                {
                    let on = matches!(s.get("stacks_shortcuts"), Some("1" | "on" | "true"));
                    if s.set_if_current("stacks_shortcuts", if on { "0" } else { "1" })
                        .is_ok()
                    {
                        self.pending = None;
                        self.feed = None;
                        self.redraw[7] = true;
                    }
                }
            } else if row == 0 {
                self.new_reminder(tile);
            } else if let Some(id) = reminder {
                self.ticking.retain(|t| t.0 != id);
                self.ticking.push((id, Instant::now()));
            }
            return;
        }
        let row = row - extra;
        match row {
            0..=2 => {
                self.area.resize(&mut self.tiles, index, row);
                if tile.kind == 7 {
                    let room =
                        (self.tiles[index].extent()[1] as usize - 44) / cards::ROW_H as usize;
                    let n = self
                        .data
                        .snapshot
                        .recent
                        .iter()
                        .filter(|f| Some(f.group) == self.data.stack)
                        .count();
                    self.data.file_offset = self.data.file_offset.min(n.saturating_sub(room));
                }
                for (t, i) in self.tiles.iter().zip(&self.indices) {
                    self.saved[*i] = *t;
                }
                self.dirty = true;
            }
            3 => self.turn(index),
            4 => self.open_gallery = true,
            5 if !self.data.sample => {
                let _ = preview::launch_surface("settings");
            }
            6 => self.remove(index),
            _ => {}
        }
    }
    /// The menu goes; the keyboard a turned widget holds for Escape stays.
    fn close_menu(&mut self) {
        if !self.keys_held() {
            self.pop = None;
        }
    }
    /// This widget's own rows in its menu.
    fn extra(&self, kind: usize, reminder: Option<u64>) -> &'static [&'static str] {
        pop::extra_rows(kind, reminder, self.second(kind))
    }
    fn choose_photo(&mut self, index: usize) {
        if !self.data.sample
            && self.picker.is_none()
            && let Some(surface) = self.hosts.get(index)
        {
            self.picker = Some(widget_data::choose_photo(surface.host.hwnd().0 as isize));
        }
    }
    /// Reminders the widget changed since the last pass: ticked ones that are due to leave and
    /// new ones, written to the store and merged into the agenda the island and the card share.
    pub fn apply(&mut self, a: &mut cue::Agenda) {
        // One writer at a time. Never wait for a file lock on the input thread.
        if let Some(w) = &self.saving {
            let result = match w.reply.try_recv() {
                Ok(v) => v,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => Err(std::io::ErrorKind::BrokenPipe.into()),
            };
            let id = w.id;
            self.saving = None;
            self.redraw[8] = true;
            if let Some(id) = id {
                self.data.done.remove(&id);
                if result.is_err() {
                    self.data.retry.insert(id);
                } else {
                    self.data.retry.remove(&id);
                }
            } else if result.is_ok() {
                self.draft.clear();
                if self
                    .pop
                    .as_ref()
                    .is_some_and(|p| matches!(p.kind, pop::Pop::Reminder { .. }))
                {
                    self.pop = None;
                }
            } else if let Some(p) = &mut self.pop
                && let pop::Pop::Reminder { failed, .. } = &mut p.kind
            {
                *failed = true;
                p.stale = true;
            }
            if let Ok(items) = result {
                merge(a, items);
            }
        }
        let now = Instant::now();
        while let Some(i) = self
            .ticking
            .iter()
            .position(|t| t.1 <= now)
            .or_else(|| (!self.adds.is_empty()).then_some(self.ticking.len()))
        {
            let id = (i < self.ticking.len()).then(|| self.ticking.remove(i).0);
            let add = id.is_none().then(|| self.adds.remove(0));
            if self.store.is_none() && self.data.sample {
                if let Some(id) = id {
                    self.data.done.remove(&id);
                    a.update(a.items.iter().filter(|e| e.id != id).cloned().collect());
                } else if let Some((title, _)) = add {
                    self.pop = None;
                    let mut items = a.items.clone();
                    items.push(glass_sys::agenda::Event {
                        id: 9000 + items.len() as u64,
                        title,
                        start: 0,
                        end: 0,
                        join: None,
                        reminder: true,
                    });
                    a.update(items);
                }
                self.redraw[8] = true;
                continue;
            }
            let dir = self.store.clone();
            let (tx, reply) = std::sync::mpsc::channel();
            let wake = glass_sys::preview::wake();
            let _ = std::thread::Builder::new()
                .name("reminder-save".into())
                .spawn(move || {
                    let result = match (dir, id, add) {
                        (Some(d), Some(key), _) => reminders::complete(&d, key),
                        (Some(d), _, Some((title, due))) => reminders::add(&d, &title, due),
                        _ => Err(std::io::ErrorKind::NotFound.into()),
                    };
                    let _ = tx.send(result);
                    wake();
                });
            self.saving = Some(ReminderSave { id, reply });
            break;
        }
    }
    /// A fresh agenda arrived from the feed: the reminders in the store are the truth.
    pub fn reload(&mut self, a: &mut cue::Agenda) {
        for kind in [0, 8, 9] {
            self.redraw[kind] = true;
        }
        self.sync_reminders(a);
    }
    /// The settings file changed: take in its reminders. Repaints only when they differ.
    pub fn sync_reminders(&mut self, a: &mut cue::Agenda) {
        if let Some(dir) = &self.store
            && let Ok(items) = reminders::list(dir)
        {
            self.data
                .retry
                .retain(|id| items.iter().any(|item| item.id == *id));
            if merge(a, items) {
                for kind in [0, 8, 9] {
                    self.redraw[kind] = true;
                }
            }
        }
    }
    fn remove(&mut self, index: usize) {
        self.front_now();
        let removed = self.indices.remove(index);
        self.saved.remove(removed);
        for id in &mut self.indices {
            if *id > removed {
                *id -= 1
            }
        }
        self.tiles.remove(index);
        if index < self.hosts.len() {
            self.hosts.remove(index);
        }
        self.dirty = true;
        self.subscribe();
    }
    fn snap(&self) {
        for (s, t) in self.hosts.iter().zip(&self.tiles) {
            let [x, y] = self.area.pixel(*t);
            widget_data::move_to(s.host.hwnd().0 as isize, x, y);
        }
    }
    fn file_hover(&mut self, next: Option<(usize, usize)>) {
        if next == self.file_lift {
            return;
        }
        let Some(m) = self.motion else {
            return;
        };
        let old = std::mem::replace(&mut self.file_lift, next);
        for (index, id) in [old, next].into_iter().flatten() {
            if let Some(surface) = self.hosts.get_mut(index) {
                let _ = surface.host.icon_depth(id, next == Some((index, id)), m);
            }
        }
    }
    pub fn event(&mut self, index: usize, e: Event, a: &cue::Agenda) {
        if self.pop.is_some() && index == self.hosts.len() {
            return self.pop_event(e);
        }
        if index >= self.tiles.len() {
            return;
        }
        if self.flipped(index) && self.back_event(index, &e) {
            return;
        }
        let tile = self.tiles[index];
        if tile.kind == 7
            && !self.edit
            && self.data.stack.is_none()
            && matches!(e, Event::Hover(_) | Event::Move(_))
        {
            let next = match e {
                Event::Hover(Some(id)) | Event::Move(id) => self.hosts.get(index).and_then(|s| {
                    self.data
                        .scrub_at(id, s.input.position()[0], tile.extent()[0] as u32)
                }),
                _ => None,
            };
            if next != self.data.scrub {
                self.data.scrub = next;
                self.redraw[7] = true;
            }
        }
        if let Event::Drag(_, x, y) = e
            && self.pull_to(index, [x, y])
        {
            return;
        }
        if matches!(e, Event::Release(_) | Event::Cancel)
            && let Some(p) = self.pull.as_mut().filter(|p| p.held)
        {
            return p.free();
        }
        let old = matches!(e, Event::Release(_) | Event::Activate(_)).then(|| self.tiles.clone());
        match e {
            Event::Focus(id) => {
                self.hovered = (id == 4).then_some(index);
                if let Some(s) = self.hosts.get(index) {
                    let _ = s.host.seed(4, 1., if id == 4 { 1. } else { 0. });
                }
            }
            Event::Hover(key) => {
                let artwork = key
                    .filter(|_| tile.kind == 7 && !self.edit)
                    .and_then(|id| cards::file_artwork(&self.data, id))
                    .map(|id| (index, id));
                self.file_hover(artwork);
                self.hovered = key.map(|_| index);
                if let Some(s) = self.hosts.get(index) {
                    // Hover fades in 100 ms and out 200 ms (spec), not a snap.
                    let _ = match self.motion {
                        Some(m) => s.host.ease(
                            4,
                            "Opacity",
                            if key.is_some() { 1. } else { 0. },
                            if key.is_some() { 100. } else { 200. },
                            glass_ui::Curve::Out,
                            m,
                        ),
                        None => s.host.seed(4, 1., if key.is_some() { 1. } else { 0. }),
                    };
                }
            }
            Event::Drag(id @ 430..=437, _, _) if tile.kind == 7 && !self.edit => {
                if !self.data.sample
                    && let Some(file) = self.data.files().nth(id - 430)
                    && let Some(s) = self.hosts.get(index)
                {
                    glass_sys::live::drag_out(s.host.hwnd(), Path::new(&file.path));
                }
            }
            // A waveform drag must never become a desktop tile drag. Submit
            // a single precise seek on release, even outside the track.
            Event::Drag(520..=551, _, _) if tile.kind == 11 && !self.edit => {
                if let Some(s) = self.hosts.get(index)
                    && let Ok(marker) = s.host.layer(49)
                    && let Ok(mut at) = marker.Offset()
                {
                    at.X = (s.input.position()[0] - 1.5).clamp(14., tile.extent()[0] as f32 - 17.)
                        * s.host.scale();
                    let _ = marker.SetOffset(at);
                }
            }
            Event::Release(520..=551) if tile.kind == 11 && !self.edit => {
                if let Some(s) = self.hosts.get(index) {
                    self.data
                        .player
                        .scrub(s.input.position()[0], tile.extent()[0] as u32);
                }
            }
            Event::Drag(_, x, y) => {
                // The window moves under the pointer, so client offsets stop meaning anything
                // after the first move: follow the screen pointer instead, one move per event.
                let now = widget_data::pointer().unwrap_or([x, y]);
                if self.drag.is_none() {
                    self.last_cell = None;
                    self.occupied.clear();
                    self.occupied.extend_from_slice(&self.tiles[..index]);
                    self.occupied.extend_from_slice(&self.tiles[index + 1..]);
                }
                let d = self.drag.get_or_insert(Drag {
                    index,
                    origin: self.area.pixel(tile),
                    start: [now[0] - x, now[1] - y],
                    delta: [0, 0],
                });
                if d.index == index {
                    d.delta = [now[0] - d.start[0], now[1] - d.start[1]];
                    if let Some(s) = self.hosts.get(index) {
                        widget_data::move_to(
                            s.host.hwnd().0 as isize,
                            d.origin[0] + d.delta[0],
                            d.origin[1] + d.delta[1],
                        );
                    }
                }
            }
            Event::Release(_) => {
                if let Some(drag) = self.drag.take() {
                    self.restack_soon();
                    self.placement = None;
                    let i = drag.index;
                    if i == index {
                        let next = self
                            .area
                            .free(self.drag_cell(&drag), &self.occupied)
                            .unwrap_or(self.tiles[i]);
                        self.tiles[i] = next;
                        if let Some(surface) = self.hosts.get(i) {
                            let [x, y] = self.area.pixel(next);
                            widget_data::move_to(surface.host.hwnd().0 as isize, x, y);
                            if let Some(m) = self.motion {
                                let dip = 100. / self.area.percent as f32;
                                let shift = |axis: usize, end: i32| {
                                    ((drag.origin[axis] + drag.delta[axis] - end) as f32 * dip)
                                        .clamp(-14., 14.)
                                };
                                let _ = surface.host.arrive(
                                    1,
                                    [shift(0, x), shift(1, y)],
                                    Motion {
                                        preset: Preset::Snappy,
                                        ..m
                                    },
                                );
                            }
                        }
                    } else {
                        self.snap();
                    }
                }
            }
            Event::Cancel => {
                if tile.kind == 11 {
                    self.redraw[11] = true;
                }
                self.placement = None;
                if self.drag.take().is_some() {
                    self.restack_soon();
                    self.snap();
                }
            }
            Event::Context(id) if !(tile.kind == 7 && !self.edit && (430..=437).contains(&id)) => {
                let reminder = if tile.kind == 8 && (400..=407).contains(&id) {
                    a.items
                        .iter()
                        .filter(|e| e.reminder)
                        .nth(id - 400)
                        .map(|e| e.id)
                } else {
                    None
                };
                self.want = Some((
                    pop::Pop::Widget {
                        kind: tile.kind,
                        reminder,
                        extra: self.extra(tile.kind, reminder),
                        index,
                        size: tile.size,
                        hover: None,
                    },
                    widget_data::pointer().unwrap_or(self.area.pixel(tile)),
                ));
            }
            Event::Activate(40) if self.edit => {
                self.remove(index);
            }
            Event::Activate(id @ 500..=591) if tile.kind == 11 && !self.edit => {
                self.data.player.action(id)
            }
            Event::Wheel(_, delta) if tile.kind == 11 && self.data.player.full => {
                self.data.player.action(if delta > 0 { 590 } else { 591 })
            }
            Event::Activate(id @ 400..=407) if tile.kind == 8 && !self.edit => {
                if let Some(e) = a.items.iter().filter(|e| e.reminder).take(8).nth(id - 400) {
                    // Ticking draws the tick and bounces; a moment later the reminder leaves for good
                    // (V1: 650 ms). Tapping again before then takes the tick back.
                    if self.saving.as_ref().is_some_and(|w| w.id == Some(e.id)) {
                        return;
                    }
                    self.data.retry.remove(&e.id);
                    if self.data.done.remove(&e.id) {
                        self.ticking.retain(|t| t.0 != e.id);
                    } else {
                        self.data.done.insert(e.id);
                        self.ticking
                            .push((e.id, Instant::now() + Duration::from_millis(650)));
                        self.popped.push(e.id);
                    }
                    self.redraw[tile.kind] = true;
                }
            }
            Event::Activate(420 | 1) if tile.kind == 8 && !self.edit => self.new_reminder(tile),
            Event::Activate(FIX) if matches!(tile.kind, 7 | 9) && !self.edit => {
                if !self.data.sample {
                    match tile.kind {
                        7 => empty_pile(&self.data).open(),
                        _ => widget_data::WidgetLink::Calendar.open(),
                    };
                }
            }
            Event::Activate(1 | FIX)
                if matches!(tile.kind, 3 | 10) && !self.edit && !self.data.sample =>
            {
                pop::links(tile.kind)[0].1.open();
            }
            Event::Activate(450) if tile.kind == 7 && !self.edit && !self.data.sample => {
                self.open_pile()
            }
            Event::Activate(id @ 440..=449) if tile.kind == 7 && !self.edit => {
                self.data.scrub = None;
                self.data.stack = self.data.snapshot.stacks.get(id - 440).map(|p| p.0);
                self.data.file_offset = 0;
                self.redraw[7] = true;
            }
            Event::Activate(1) if tile.kind == 7 && !self.edit => {
                if !self.data.sample && self.data.stack == Some("Downloads") {
                    Options::save("files_source", "all");
                }
                self.data.stack = None;
                self.data.file_offset = 0;
                self.redraw[7] = true;
            }
            Event::Wheel(_, delta) if tile.kind == 7 && self.data.stack.is_some() => {
                let count = self
                    .data
                    .snapshot
                    .recent
                    .iter()
                    .filter(|f| Some(f.group) == self.data.stack)
                    .count();
                let room = (tile.extent()[1] as usize - 44) / cards::ROW_H as usize;
                self.data.file_offset = self
                    .data
                    .file_offset
                    .saturating_add_signed(if delta > 0 { -1 } else { 1 })
                    .min(count.saturating_sub(room));
                self.redraw[7] = true;
            }
            Event::Activate(id @ 430..=437) if tile.kind == 7 && !self.edit => {
                if let Some(f) = self.data.files().nth(id - 430)
                    && !self.data.sample
                {
                    widget_data::open_path(&f.path);
                }
            }
            Event::Context(id @ 430..=437) if tile.kind == 7 && !self.edit => {
                if let Some(f) = self.data.files().nth(id - 430) {
                    self.want = Some((
                        pop::Pop::File {
                            path: f.path.clone(),
                            hover: None,
                        },
                        widget_data::pointer().unwrap_or(self.area.pixel(tile)),
                    ));
                }
            }
            Event::Activate(id @ 300..=306) if tile.kind == 0 && !self.edit => {
                self.data.picked = Some(id - 300);
                self.data.event_index = 0;
                self.redraw[tile.kind] = true;
            }
            Event::Activate(id @ 410..=411) if !self.edit && tile.kind == 5 => {
                self.data.usage.week = id == 411;
                self.redraw[tile.kind] = true;
            }
            Event::Activate(1)
                if !self.edit
                    && !self.data.sample
                    && tile_click(tile.kind, self.data.day_events(a).len()).is_some() =>
            {
                match tile_click(tile.kind, self.data.day_events(a).len()) {
                    Some(TileClick::Calendar) => pop::links(0)[0].1.open(),
                    _ => widget_data::open_path(&format!(
                        "{}\\System32\\Taskmgr.exe",
                        std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())
                    )),
                };
            }
            Event::Activate(1) if !self.edit && matches!(tile.kind, 0 | 2) => {
                match tile.kind {
                    0 => self.data.event_index = self.data.event_index.wrapping_add(1),
                    _ => self.data.twelve = !self.data.twelve,
                }
                self.redraw[tile.kind] = true;
            }
            Event::Activate(4) => {
                if let (Some(s), Some(m)) = (self.hosts.get(index), self.motion) {
                    let _ = s.host.refresh_icon(4, m, self.hovered == Some(index));
                }
                self.pending = None;
                self.subscribe();
                self.last_minute = 0;
            }
            Event::Activate(1 | FIX) if tile.kind == 6 && !self.edit && !self.data.sample => {
                self.choose_photo(index);
            }
            Event::Activate(id @ 240..=243) if tile.kind == 1 && !self.edit => {
                if let Some(&(date, ..)) = self.data.snapshot.forecast[self.data.city]
                    .outlook
                    .get(id - 240)
                {
                    self.data.selected_day = (self.data.selected_day != Some(date)).then_some(date);
                    self.redraw[1] = true;
                }
            }
            Event::Activate(1 | FIX) if tile.kind == 1 && !self.edit => {
                let on_city = self.hosts.get(index).is_none_or(|s| {
                    let [x, y] = s.input.position();
                    y <= 30. && x <= tile.extent()[0] as f32 - 90.
                });
                if self.data.snapshot.weather[self.data.city].is_empty()
                    || self.data.weather_status.is_some()
                {
                    self.city_field(tile, self.data.city);
                } else if on_city && self.data.snapshot.weather[1].is_empty() {
                    self.city_field(tile, 1);
                } else if on_city && !self.data.snapshot.weather[self.data.city ^ 1].is_empty() {
                    self.data.selected_day = None;
                    self.data.city ^= 1;
                    self.redraw[1] = true;
                } else if !self.data.sample {
                    widget_data::WidgetLink::Weather.open();
                }
            }
            Event::Activate(1) if tile.kind == 9 && !self.edit => {
                if let Some(meeting) = a.meeting(feed::now()) {
                    if meeting.join.is_none()
                        || a.upcoming(feed::now()).is_none_or(|v| v.id != meeting.id)
                    {
                        self.data.details = !self.data.details;
                        self.redraw[tile.kind] = true;
                    } else if !self.data.sample {
                        glass_sys::agenda::join(meeting);
                    }
                }
            }
            _ => {}
        }
        if let Some(old) = old
            && self.tiles.len() == old.len()
        {
            for ((t, prior), idx) in self.tiles.iter().zip(old).zip(&self.indices) {
                if *t != prior {
                    self.saved[*idx] = *t;
                }
            }
        }
    }
}
#[test]
fn closing_gallery_releases_images_even_without_a_replacement_feed() -> Result<()> {
    let mut board = Board::new(false, &Options::default())?;
    board.tiles.truncate(1);
    board.tiles[0].kind = 10;
    let image = glass_sys::pilot_data::Image {
        width: 256,
        height: 256,
        pixels: vec![0; 256 * 256 * 4].into(),
    };
    let pixels = std::sync::Arc::downgrade(&image.pixels);
    board.data.snapshot.photo = Some(image.clone());
    board.data.snapshot.cover = Some(image.clone());
    board.data.snapshot.recent[0].icon = Some(image);
    board.pending = Some(board.data.snapshot.clone());
    board.data.sample = false;
    board.gallery = true;
    board.gallery(false);
    assert!(pixels.upgrade().is_none());
    assert!(board.data.snapshot.recent.is_empty());
    assert!(board.pending.is_none());
    Ok(())
}

#[test]
fn hidden_hosts_survive_and_drop_does_not_repaint() -> Result<()> {
    let ui = Ui::new_proof()?;
    let o = Options::default();
    let a = cue::Agenda::default();
    let mut b = Board::new(false, &o)?;
    b.area = Area {
        origin: [0, 0],
        width: 1440,
        height: 800,
        percent: 200,
    };
    b.dirty = false;
    let t = b.tiles[0];
    b.drag = Some(Drag {
        index: 0,
        origin: b.area.pixel(t),
        start: [0, 0],
        delta: [96, 0],
    });
    b.event(0, Event::Release(1), &a);
    assert_eq!(b.tiles[0].x, t.x + 48);
    assert!(!b.dirty);
    let host = ui.host(
        Kind::Bar,
        &tile(&ui, t, &b.data, &a, false, true)?,
        200,
        false,
    )?;
    let hwnd = host.hwnd();
    b.hosts.push(Surface {
        host,
        input: Input::default(),
        keys: vec![1],
    });
    let counters = ui.counters();
    for _ in 0..10 {
        b.restack_soon();
        b.tick(&ui, &o, &a, true)?;
        assert_eq!(b.hosts[0].host.hwnd(), hwnd);
        assert!(b.parts().is_empty() && b.restack.is_none());
        assert_eq!(b.wait(), Duration::from_secs(10));
        assert!(!b.visibility_due());
        b.resume();
        assert!(b.missing_host() && !b.dirty);
        assert_eq!(ui.counters(), counters);
        assert!(b.visibility_due());
        let mut picker = super::Capture::default();
        picker.update(false, || false);
        picker.update(b.visibility_due(), || true);
        assert!(
            picker.active,
            "inactive picker must suppress a recovery restack"
        );
        assert_eq!(b.hosts[0].host.hwnd(), hwnd);
        b.tick(&ui, &o, &a, true)?;
    }
    b.restack_soon();
    b.resume();
    assert_eq!(b.parts().len(), 1);
    assert!(!b.dirty && b.restack.is_none());
    assert_eq!(b.hosts[0].host.hwnd(), hwnd);
    Ok(())
}
#[test]
fn context_menu_does_not_resize_until_selection() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut board = Board::new(false, &Options::default())?;
    let old = board.tiles.clone();
    board.event(0, Event::Context(1), &cue::Agenda::default());
    assert_eq!(board.tiles, old);
    let (menu, _) = board.want.take().expect("widget menu");
    let tree = pop::tree(&ui, &menu)?;
    let keys = pop::keys(&menu);
    for (i, id) in keys.iter().enumerate() {
        assert_eq!(tree.hit(22, 22 + 32 * i as i32, &keys), Some(*id));
    }
    ui.offscreen(&tree, 200)?;
    Ok(())
}
#[test]
fn tile_controls_and_duplicate_reminders() -> Result<()> {
    let mut board = Board::new(false, &Options::default())?;
    let mut a = cue::Agenda::default();
    a.update(
        (1..=2)
            .map(|id| glass_sys::agenda::Event {
                id,
                title: "Same".into(),
                start: 0,
                end: 0,
                join: None,
                reminder: true,
            })
            .collect(),
    );
    board.tiles = vec![Tile {
        kind: 0,
        size: 0,
        x: 0,
        y: 0,
    }];
    let mut activate = |kind, key| {
        board.tiles[0].kind = kind;
        board.event(0, Event::Activate(key), &a);
    };
    for (kind, key) in [(0, 1), (1, 1), (2, 1), (5, 411), (8, 400), (11, 504)] {
        activate(kind, key);
    }
    assert_eq!(
        (board.data.event_index, board.data.city, board.data.picked),
        (1, 0, None)
    );
    assert!(board.data.usage.week && board.data.twelve && board.data.player.full);
    assert_eq!(board.data.done.len(), 1);
    Ok(())
}
#[cfg(test)]
/// A tile's tree and the keys its window reports as targets (what `tick` gives the host).
fn controls(ui: &Ui, kind: usize, a: &cue::Agenda, d: &Data) -> Result<(Node, Vec<usize>)> {
    let t = Tile {
        kind,
        size: 0,
        x: 0,
        y: 0,
    };
    let empty = blank(kind, &d.rows(kind, a), d);
    let keys = targets(kind, false, d.stack.is_some(), empty);
    Ok((tile(ui, t, d, a, false, true)?, keys))
}
#[cfg(test)]
fn reminder_agenda(titles: &[&str]) -> cue::Agenda {
    let mut a = cue::Agenda::default();
    a.update(
        titles
            .iter()
            .enumerate()
            .map(|(i, title)| glass_sys::agenda::Event {
                id: i as u64 + 1,
                title: (*title).into(),
                start: 0,
                end: 0,
                join: None,
                reminder: true,
            })
            .collect(),
    );
    a
}
#[test]
fn an_empty_widget_shows_a_picture_and_a_button_that_works() -> Result<()> {
    let ui = Ui::new_proof()?;
    let blank_day = cue::Agenda::default();
    let mut d = Data::default();
    let find = |n: &Node, key| n.children().iter().any(|c| c.key() == Some(key));
    for kind in [1, 3, 4, 6, 7, 9, 11] {
        let helps = fix(kind, &d).is_some();
        for size in 0..3 {
            let t = Tile {
                kind,
                size,
                x: 0,
                y: 0,
            };
            let [w, h] = t.extent().map(|v| v as u32);
            let live = tile(&ui, t, &d, &blank_day, false, true)?;
            assert!(find(&live, 45), "{kind}: a picture");
            assert_eq!(find(&live, FIX), helps, "{kind}");
            // The click lands on the button itself, not on the card.
            if let Some([x, y, bw, bh]) = live.rect_of(FIX) {
                let keys = targets(kind, false, false, true);
                assert_eq!(
                    live.hit((x + bw / 2) as i32, (y + bh / 2) as i32, &keys),
                    Some(FIX)
                );
                assert!(y + bh + 12 <= h && x + bw < w, "{kind} {size}");
                assert!(!targets(kind, true, false, true).contains(&FIX));
            }
            for (edit, interactive) in [(true, true), (false, false)] {
                let still = tile(&ui, t, &d, &blank_day, edit, interactive)?;
                assert!(!find(&still, FIX), "{kind}: only where a click works");
            }
        }
    }
    // "Looking up location…" takes the picture's place.
    d.weather_status = Some("Looking up location…");
    let (looking, _) = controls(&ui, 1, &blank_day, &d)?;
    assert!(!find(&looking, 45) && find(&looking, 251));
    // The button names the folder the widget shows.
    assert_eq!(fix(7, &d), Some("Open Downloads"));
    d.desktop_only = true;
    assert_eq!(fix(7, &d), Some("Open Desktop"));
    (d.desktop_only, d.stack) = (false, Some("Images"));
    assert_eq!(fix(7, &d), Some("Open Desktop"));
    d.stack = Some("Downloads");
    assert_eq!(fix(7, &d), Some("Open Downloads"));
    Ok(())
}
#[test]
fn clicks_report_the_control_not_the_background() -> Result<()> {
    let ui = Ui::new_proof()?;
    let d = Data::fixture();
    let blank = cue::Agenda::default();
    let (cal, keys) = controls(&ui, 0, &blank, &d)?;
    // Day cells: 29 px wide from x = 11, 28 px tall from y = 66.
    for i in 0..7 {
        assert_eq!(cal.hit(11 + 29 * i + 14, 80, &keys), Some(300 + i as usize));
    }
    assert_eq!(cal.hit(3, 140, &keys), Some(1), "empty card: the card");
    let a = reminder_agenda(&["One", "Two", "Three"]);
    let (rem, keys) = controls(&ui, 8, &a, &d)?;
    assert_eq!(rem.hit(114, 51, &keys), Some(400));
    assert_eq!(rem.hit(114, 77, &keys), Some(401));
    assert_eq!(rem.hit(58, 138, &keys), Some(420), "+ New");
    assert_eq!(rem.hit(223, 151, &keys), Some(1));
    assert_eq!(d.scrub_at(440, 10., 228), Some((0, 0)));
    assert_eq!(d.scrub_at(440, 78., 228), Some((0, 1)));
    let (piles, keys) = controls(&ui, 7, &blank, &d)?;
    assert_eq!(piles.hit(45, 54, &keys), Some(440));
    let mut d = d;
    d.snapshot.stacks[0].1 = 120;
    assert_eq!(d.scrub_at(440, 78., 228), Some((0, 11)));
    d.stack = Some("Downloads");
    let (files, keys) = controls(&ui, 7, &blank, &d)?;
    assert_eq!(files.hit(114, 54, &keys), Some(430));
    assert_eq!(files.hit(114, 88, &keys), Some(431));
    assert_eq!(files.hit(223, 151, &keys), Some(1));
    Ok(())
}
#[test]
fn a_picked_calendar_day_is_forgotten_at_midnight() -> Result<()> {
    let mut board = Board::new(false, &Options::default())?;
    board.new_day(100);
    board.data.picked = Some(2);
    board.new_day(100);
    assert_eq!(board.data.picked, Some(2));
    board.new_day(101);
    assert_eq!(board.data.picked, None);
    Ok(())
}
#[test]
fn calendar_date_pick_selects_and_moves_the_highlight() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut board = Board::new(false, &Options::default())?;
    board.tiles = vec![Tile {
        kind: 0,
        size: 0,
        x: 0,
        y: 0,
    }];
    let a = cue::Agenda::default();
    let highlighted = |d: &Data| -> Result<Vec<usize>> {
        let (n, _) = controls(&ui, 0, &a, d)?;
        Ok((0..7)
            .filter(|i| n.hit(11 + 29 * *i as i32 + 14, 80, &[50]) == Some(50))
            .collect())
    };
    assert_eq!(board.data.picked, None);
    assert_eq!(
        highlighted(&board.data)?,
        vec![3],
        "fixture today is Thursday"
    );
    board.dirty = false;
    board.event(0, Event::Activate(305), &a);
    assert_eq!(board.data.picked, Some(5));
    assert_eq!(board.data.offset(), 2);
    assert!(board.redraw[0] && !board.dirty && !board.redraw[1]);
    assert_eq!(
        highlighted(&board.data)?,
        vec![5],
        "the highlight is on the picked day"
    );
    board.event(0, Event::Activate(300), &a);
    assert_eq!(highlighted(&board.data)?, vec![0]);
    assert_eq!(board.data.offset(), -3);
    Ok(())
}
#[test]
fn weather_days_and_city_settings_in_isolation() -> Result<()> {
    let ui = Ui::new_proof()?;
    let dir = std::env::temp_dir().join(format!(
        "glass-weather-{}-{}",
        std::process::id(),
        feed::now()
    ));
    let mut b = Board::new(false, &Options::default())?;
    let agenda = cue::Agenda::default();
    b.store = Some(dir.clone());
    let city = |name: &str| widget_data::City {
        name: name.to_owned(),
        lat: "5.25".into(),
        lon: "-10.35".into(),
    };
    b.save_city(0, Some(city("Hill")));
    b.save_city(1, Some(city("Coast")));
    let read = || glass_core::Settings::open(&dir, None);
    assert_eq!(read()?.get("weather_city2"), Some("Coast"));
    assert_eq!(b.data.city, 1);
    b.save_city(1, None);
    for key in ["weather_city2", "weather_lon2", "weather_lat2"] {
        assert_eq!(read()?.get(key).unwrap_or(""), "");
    }
    assert_eq!(read()?.get("weather_city"), Some("Hill"));
    assert_eq!(b.data.city, 0);
    b.data = Data::fixture();
    b.data.snapshot.forecast[1].outlook = vec![
        (1, 27, 13, 0),
        (2, 31, 16, 3),
        (3, 21, 13, 61),
        (4, 22, 12, 2),
    ];
    let tile_info = Tile {
        kind: 1,
        size: 1,
        x: 0,
        y: 0,
    };
    b.tiles = vec![tile_info];
    b.event(0, Event::Activate(242), &agenda);
    assert_eq!(b.data.selected_day, Some(3));
    let tree = tile(&ui, tile_info, &b.data, &agenda, false, true)?;
    assert_eq!(tree.hit(167, 151, &[1, 240, 241, 242, 243]), Some(242));
    let menu = pop::Pop::Widget {
        kind: 1,
        extra: pop::extra_rows(1, None, true),
        reminder: None,
        index: 0,
        size: 1,
        hover: Some(1),
    };
    let menu_tree = pop::tree(&ui, &menu)?;
    let keys = pop::keys(&menu);
    fn roles(n: &Node, out: &mut Vec<glass_ui::Role>) {
        out.extend(n.accessibility().map(|a| a.1));
        n.children().iter().for_each(|c| roles(c, out));
    }
    let mut found = vec![];
    roles(&menu_tree, &mut found);
    assert_eq!(found, vec![glass_ui::Role::MenuItem; keys.len()]);
    for (i, id) in keys.iter().enumerate() {
        assert_eq!(menu_tree.hit(22, 22 + 32 * i as i32, &keys), Some(*id));
    }
    b.city_field(tile_info, 1);
    let editor = pop::tree(&ui, &b.want.take().expect("city editor").0)?;
    let scene = rect(880, 460, 0xff283342, 0.)?.with_children(vec![
        (16, 16, tree),
        (310, 16, menu_tree),
        (526, 16, editor),
    ])?;
    let pixels = ui.offscreen(&scene, 200)?;
    if let Some(folder) = std::env::var_os("GLASS_LIVE_F_PICTURES") {
        glass_ui::diagnostics::png(
            &Path::new(&folder).join("weather-200.png"),
            1760,
            920,
            pixels,
        )?;
    }
    b.event(0, Event::Activate(242), &agenda);
    assert_eq!(b.data.selected_day, None);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
#[test]
fn reminders_add_and_tick_through_the_store() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-widget-reminders-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut board = Board::new(false, &Options::default())?;
    board.store = Some(dir.clone());
    board.tiles = vec![Tile {
        kind: 8,
        size: 0,
        x: 0,
        y: 0,
    }];
    let mut a = cue::Agenda::default();
    board.adds.push(("Pay rent".into(), 0));
    board.adds.push(("Call mom".into(), 0));
    let drain = |board: &mut Board<'_>, a: &mut cue::Agenda| {
        let deadline = Instant::now() + Duration::from_secs(3);
        board.apply(a);
        while board.saving.is_some() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
            board.apply(a);
        }
    };
    drain(&mut board, &mut a);
    let titles = |a: &cue::Agenda| {
        a.items
            .iter()
            .filter(|e| e.reminder)
            .map(|e| e.title.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(&a), ["Pay rent", "Call mom"]);
    assert_eq!(reminders::list(&dir)?.len(), 2, "written to the store");
    // Tick the first: ringed at once, gone from the list and the store after 650 ms.
    board.event(0, Event::Activate(400), &a);
    assert_eq!(board.data.done.len(), 1);
    assert_eq!(board.popped.len(), 1);
    drain(&mut board, &mut a);
    assert_eq!(titles(&a).len(), 2, "still shown while ticked");
    board.ticking[0].1 = Instant::now();
    drain(&mut board, &mut a);
    assert_eq!(titles(&a), ["Call mom"]);
    assert_eq!(reminders::list(&dir)?.len(), 1);
    assert!(board.data.done.is_empty());
    let real = board.store.take();
    board.data.sample = false;
    let id = a.items[0].id;
    board.event(0, Event::Activate(400), &a);
    board.ticking[0].1 = Instant::now();
    drain(&mut board, &mut a);
    assert!(board.data.retry.contains(&id) && a.items.len() == 1);
    board.store = real;
    // Tapping twice takes the tick back.
    board.event(0, Event::Activate(400), &a);
    board.event(0, Event::Activate(400), &a);
    assert!(board.ticking.is_empty() && board.data.done.is_empty());
    // The reminder menu targets a stable id, even if a feed reorders rows under it.
    board.event(0, Event::Context(400), &a);
    let Some((pop::Pop::Widget { reminder, .. }, _)) = board.want.take() else {
        panic!("reminder menu");
    };
    assert_eq!(reminder, Some(a.items[0].id));
    assert_eq!(pop::extra_rows(8, reminder, false).len(), 2);
    board.event(0, Event::Activate(1), &a);
    assert!(matches!(board.want, Some((pop::Pop::Reminder { .. }, _))));
    // "+ New" asks for the field.
    board.event(0, Event::Activate(420), &a);
    assert!(matches!(board.want, Some((pop::Pop::Reminder { .. }, _))));
    // A feed refresh with the old list does not bring a ticked one back.
    a.update(vec![]);
    board.reload(&mut a);
    assert_eq!(titles(&a), ["Call mom"]);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
#[test]
fn a_saved_reminder_arrives_without_repainting_on_other_saves() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-nc-sync-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut board = Board::new(false, &Options::default())?;
    board.store = Some(dir.clone());
    let mut a = cue::Agenda::default();
    board.redraw.fill(false);
    reminders::add(&dir, "Call mom", 0)?;
    board.sync_reminders(&mut a);
    assert_eq!(a.items.len(), 1);
    assert!(board.redraw[0] && board.redraw[8] && board.redraw[9]);
    // Any other setting saved: the same reminders, so no widget is redrawn.
    board.redraw.fill(false);
    board.sync_reminders(&mut a);
    assert!(!board.redraw.iter().any(|r| *r));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
#[test]
fn restack_waits_for_the_burst_and_wakes_the_loop() -> Result<()> {
    let mut board = Board::new(false, &Options::default())?;
    assert!(board.restack.is_none());
    board.restack_soon();
    let first = board.restack.expect("scheduled");
    board.restack_soon();
    assert_eq!(board.restack, Some(first), "a burst schedules once");
    assert!(board.wait() <= Duration::from_millis(400));
    Ok(())
}
#[test]
fn since_reads_like_a_person() {
    assert_eq!(since_from(1000, 990), "Just now");
    assert_eq!(since_from(1000, 1000 - 300), "5 min ago");
    assert_eq!(since_from(100_000, 100_000 - 3 * 3600), "3 h ago");
    assert_eq!(since_from(1_000_000, 1_000_000 - 86_400 - 5), "Yesterday");
    assert_eq!(since_from(1_000_000, 1_000_000 - 4 * 86_400), "4 d ago");
}
/// Pictures of the three widgets in both tones; set GLASS_LIVE_F_PICTURES to a folder to keep them.
#[test]
fn live_f_widget_pictures() -> Result<()> {
    let ui = Ui::new_proof()?;
    let folder = std::env::var_os("GLASS_LIVE_F_PICTURES");
    let a = {
        let mut a = reminder_agenda(&[
            "Collect prints",
            "Pack sketchbook",
            "Book studio",
            "Pay rent",
        ]);
        let mut items = a.items.clone();
        items[3].start = feed::now() + 3600 * feed::SECOND;
        a.update(items);
        a
    };
    let mut picked = Data::fixture();
    picked.picked = Some(5);
    let mut ticked = Data::fixture();
    ticked.done.insert(1);
    for (tone, bg, name) in [
        (0xfff2f4f8, 0xff9db4d8, "light"),
        (0xff1a2030, 0xff202a44, "dark"),
    ] {
        super::FINISH.set((glass_core::glass_color("graphite"), false, tone));
        let mut parts = vec![];
        for (i, (kind, size, d)) in [
            (0, 0, &Data::fixture()),
            (0, 1, &picked),
            (8, 1, &Data::fixture()),
            (8, 1, &ticked),
            (7, 0, &Data::fixture()),
            (7, 2, &Data::fixture()),
        ]
        .into_iter()
        .enumerate()
        {
            let t = Tile {
                kind,
                size,
                x: 0,
                y: 0,
            };
            let n = tile(&ui, t, d, &a, false, true)?;
            parts.push((16 + (i as u32 % 3) * 372, 16 + (i as u32 / 3) * 260, n));
        }
        let scene = rect(1140, 540, bg, 0.)?.with_children(parts)?;
        let (w, h) = scene.size();
        let pixels = ui.offscreen(&scene, 200)?;
        if let Some(folder) = &folder {
            glass_ui::diagnostics::png(
                &Path::new(folder).join(format!("widgets-{name}.png")),
                w * 2,
                h * 2,
                pixels,
            )?;
        }
    }
    Ok(())
}
#[test]
fn shrink_recover() -> Result<()> {
    let mut b = Board::new(false, &Options::default())?;
    let large = Area {
        width: 1400,
        height: 900,
        ..b.area
    };
    let n = b.saved.len();
    b.reflow(Area {
        width: 300,
        height: 240,
        ..large
    });
    assert_eq!(b.tiles.len(), 1);
    b.event(0, Event::Drag(1, 24, 24), &cue::Agenda::default());
    b.event(0, Event::Release(1), &cue::Agenda::default());
    b.reflow(large);
    assert_eq!(b.tiles.len(), n);
    Ok(())
}
pub fn pictures(ui: &Ui) -> Result<()> {
    let mut agenda = cue::Agenda::default();
    let mut events = cue::sample(feed::now());
    for (id, title) in [
        (3, "Collect prints"),
        (4, "Pack sketchbook"),
        (5, "Book studio"),
    ] {
        events.push(glass_sys::agenda::Event {
            id,
            title: title.into(),
            start: 0,
            end: 0,
            join: None,
            reminder: true,
        });
    }
    agenda.update(events);
    // Verify the retained host can cross empty, compact, expanded and edit
    // states without duplicate layer IDs or an out-of-bounds hit target.
    let mut d = Data::fixture();
    let empty = Data::default();
    let blank = cue::Agenda::default();
    for kind in 0..NAMES.len() {
        let mut t = Tile {
            kind,
            size: 0,
            x: 0,
            y: 0,
        };
        let mut host = ui.host(
            Kind::Bar,
            &tile(ui, t, &empty, &blank, false, true)?,
            150,
            false,
        )?;
        for size in [0, 1, 2, 1, 0] {
            t.size = size;
            host.set_tree(tile(ui, t, &d, &agenda, size == 1, true)?)?;
            if kind == 11 {
                d.player.full = true;
                host.set_tree(tile(ui, t, &d, &agenda, false, true)?)?;
                d.player.full = false;
            }
        }
        host.set_tree(tile(ui, t, &empty, &blank, false, true)?)?;
    }
    d.usage.observe(&d.snapshot.usage);
    for size in 0..3 {
        let mut parts = vec![];
        for kind in 0..NAMES.len() {
            let t = Tile {
                kind,
                size,
                x: 0,
                y: 0,
            };
            let n = tile(ui, t, &d, &agenda, false, false)?;
            let (w, h) = n.size();
            capture(ui, &n, &format!("tile-{kind}-{size}"))?;
            if kind == 1 {
                let host = ui.host(Kind::Bar, &n, 200, false)?;
                for enabled in [true, false, true, false] {
                    let m = Motion::resolve(
                        Preset::Default,
                        "widgets",
                        |_| None,
                        enabled,
                        false,
                        false,
                    );
                    scene::animate(&host, &d, m, Some(0), &mut None)?;
                }
            }
            if kind == 11 {
                assert_eq!(n.hit(w as i32 - 64, 30, &[1, 501]), Some(501));
                assert_eq!(n.hit(105, h as i32 - 18, &[1, 504]), Some(504));
                d.player.full = true;
                capture(
                    ui,
                    &tile(ui, t, &d, &agenda, false, false)?,
                    &format!("lyrics-{size}"),
                )?;
                d.player.full = false;
                let host = ui.host(Kind::Bar, &n, 150, false)?;
                for enabled in [true, false, true, false] {
                    for j in 0..32 {
                        crate::animations::bar(&host, 90 + j, j, 30, enabled)?;
                    }
                }
            }
            if size == 1 {
                parts.push((
                    16 + (kind % 3) as u32 * (w + 12),
                    16 + (kind / 3) as u32 * (h + 12),
                    n,
                ))
            }
        }
        if size == 1 {
            let tree = rect(884, 788, 0xff344360, 0.)?.with_children(parts)?;
            picture(ui, "widgets", &tree)?;
        }
    }

    let t = Tile {
        kind: 1,
        size: 2,
        x: 0,
        y: 0,
    };
    let motion = Motion::resolve(Preset::Default, "widgets", |_| None, true, false, false);
    let mut host = ui.host(
        Kind::Bar,
        &tile(ui, t, &d, &agenda, false, false)?,
        200,
        false,
    )?;
    for city in [0, 1, 0, 1] {
        d.prior_cover = Some(scene::cover(&d));
        d.city = city;
        host.set_tree(tile(ui, t, &d, &agenda, false, false)?)?;
        scene::animate(&host, &d, motion, d.prior_cover, &mut None)?;
    }
    d.prior_cover = None;
    scene::animate(&host, &d, motion, None, &mut None)?;
    let mut observer = glass_ui::diagnostics::Observer::proof(&host)?;
    for frame in 0..40 {
        Input::wait(&host, Duration::from_millis(76))?;
        snapshot(&host, &mut observer, &format!("rain-{frame}"))?;
    }
    for ms in [84000, 84500, 85200, 86000, 86500, 87000, 88000] {
        d.player.position = ms;
        capture(
            ui,
            &tile(ui, Tile { kind: 11, ..t }, &d, &agenda, false, false)?,
            &format!("word-{ms}"),
        )?;
    }
    d.snow = true;
    d.snapshot.weather[1][1] = "−2°  Snow".into();
    d.snapshot.weather[1][2] = "H 1°   L −6°".into();
    capture(ui, &tile(ui, t, &d, &agenda, false, false)?, "snow")?;
    d.snow = false;
    d.usage.week = true;
    capture(
        ui,
        &tile(ui, Tile { kind: 5, ..t }, &d, &agenda, false, false)?,
        "week",
    )?;
    d.city = 0;
    for minute in [
        360, 420, 600, 720, 900, 990, 1020, 1050, 1070, 1080, 1090, 1110, 1140, 1200, 1320,
    ] {
        d.demo_time = minute * 60;
        let t = Tile {
            kind: 1,
            size: 2,
            x: 0,
            y: 0,
        };
        capture(
            ui,
            &tile(ui, t, &d, &agenda, false, false)?,
            &format!("sky-{minute}"),
        )?;
    }
    Ok(())
}
// Hidden Composition visual only. Never capture the desktop or live data.
fn capture(ui: &Ui, n: &Node, name: &str) -> Result<()> {
    let host = ui.host(Kind::Bar, n, 200, false)?;
    let mut observer = glass_ui::diagnostics::Observer::proof(&host)?;
    snapshot(&host, &mut observer, name)
}
fn snapshot(host: &Host, observer: &mut glass_ui::diagnostics::Observer, name: &str) -> Result<()> {
    let path = format!("{name}.png");
    for _ in 0..70 {
        Input::pump(&mut [])?;
        Input::wait(host, Duration::from_millis(12))?;
        if observer.save_fixture(std::path::Path::new(&path))? {
            return Ok(());
        }
    }
    Err("widget capture stalled".into())
}

#[test]
#[ignore = "five real minutes of hidden compositor playback"]
fn rain_five_minutes() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut d = Data::fixture();
    let tile_node = |data: &Data| {
        tile(
            &ui,
            Tile {
                kind: 1,
                size: 2,
                x: 0,
                y: 0,
            },
            data,
            &cue::Agenda::default(),
            false,
            false,
        )
    };
    let mut host = ui.host(Kind::Bar, &tile_node(&d)?, 150, false)?;
    let motion = Motion::resolve(Preset::Default, "widgets", |_| None, true, false, false);
    let start = Instant::now();
    let mut first = None;
    for minute in 1..=5 {
        host.set_tree(tile_node(&d)?)?;
        scene::animate(&host, &d, motion, None, &mut None)?;
        while start.elapsed() < Duration::from_secs(minute * 60) {
            Input::pump(&mut [])?;
            Input::wait(&host, Duration::from_millis(250))?;
        }
        scene::animate(
            &host,
            &d,
            Motion {
                instant: true,
                ..motion
            },
            None,
            &mut None,
        )?;
        let mut origins = Vec::new();
        for i in 206..=212 {
            let pos = host.layer(i)?.Offset()?;
            origins.push((pos.X, pos.Y));
        }
        if minute == 1 || minute == 5 {
            println!("minute {minute} {origins:?}");
        }
        assert_eq!(&origins[..2], &[(0., 0.); 2]);
        assert_eq!(first.get_or_insert_with(|| origins.clone()), &origins);
        d.demo_time += 60;
    }
    Ok(())
}
#[test]
fn a_widget_keeps_its_own_ink_whatever_was_drawn_before() -> Result<()> {
    fn colours(n: &Node, all: &mut Vec<u32>) {
        match n.paint() {
            Paint::Text { argb, .. } | Paint::Rect { argb, .. } => all.push(*argb),
            _ => {}
        }
        n.children().iter().for_each(|c| colours(c, all));
    }
    let ui = Ui::new_proof()?;
    let was = worn();
    for kind in 0..COLORS.len() {
        let t = Tile {
            kind,
            size: 1,
            x: 0,
            y: 0,
        };
        let mut seen = vec![];
        for tone in [Tone::Dark, Tone::Light] {
            wear(tone);
            let n = tile(
                &ui,
                t,
                &Data::fixture(),
                &cue::Agenda::default(),
                false,
                false,
            )?;
            assert_eq!(worn(), tone, "it puts back what it found");
            let mut all = vec![];
            colours(&n, &mut all);
            seen.push(all);
        }
        assert_eq!(seen[0], seen[1], "widget {}", t.kind);
    }
    wear(was);
    Ok(())
}
