//! The Dock's right-click menus (V1 `Dock.Menu`) as data: which rows, what each one means, and
//! the glass card that shows them. popups.rs opens it, actions.rs does what was picked.
use super::*;
use glass_sys::desktop::dock::{AppMenu, Choice, Command, TrashChoice};
use glass_ui::Paint;

/// A row. `id` 0 is not pickable: a heading, a refused action (`off`), or a separator when the label is empty.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Row {
    pub id: usize,
    pub label: String,
    pub checked: bool,
    /// An action Windows would refuse: `id` 0 and drawn faint.
    pub off: bool,
    pub part: Part,
    /// A quiet word at the right end.
    pub hint: &'static str,
    /// A slider, 0 to 1: it moves in place and never closes the menu.
    pub level: Option<f32>,
}
/// The part of a menu a row belongs to, headings and separators included.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Part {
    Doc,
    Task,
    Window(usize),
    /// Never cut.
    Fixed,
}
/// A window as the menu needs it: title, minimised or in the tray, in the tray.
pub(super) type Target = (String, bool, bool);

const FIXED_NAMES: [&str; 6] = [
    "Apps",
    "Mission Control",
    "Games",
    "Downloads",
    "Control Center",
    "Trash",
];
fn item(id: usize, label: impl Into<String>) -> Row {
    Row {
        id,
        label: label.into(),
        checked: false,
        off: false,
        part: Part::Fixed,
        hint: "",
        level: None,
    }
}
fn line() -> Row {
    item(0, "")
}
/// Mark everything from row `from` on as one part.
fn mark(rows: &mut [Row], from: usize, part: Part) {
    for row in &mut rows[from..] {
        row.part = part;
    }
}
/// The Dock's own list: which fixed tiles show.
fn fixed_rows(shown: [bool; 6]) -> Vec<Row> {
    let mut out = vec![item(0, "Show in Dock")];
    out.extend(FIXED_NAMES.iter().enumerate().map(|(i, name)| Row {
        checked: shown[i],
        ..item(10 + i, *name)
    }));
    out
}
/// The app's own task for what the Dock's row 26 does already (PowerShell has one).
fn runs_as_admin(j: &glass_sys::desktop::dock::jump::JumpItem) -> bool {
    j.task && j.name.trim().eq_ignore_ascii_case(ADMIN)
}
const ADMIN: &str = "Run as administrator";
/// The same rows, ids and order as the Windows menu it replaces (`dock::context`); its
/// Options submenu is now part of the list.
pub(super) fn rows(app: Option<&AppMenu>, windows: &[Target], shown: [bool; 6]) -> Vec<Row> {
    let mut out = Vec::new();
    if let Some(app) = app {
        // Like the taskbar's jump list: recent documents, then the app's tasks.
        for task in [false, true] {
            let mut list = app
                .jump
                .iter()
                .enumerate()
                .filter(|(_, j)| j.task == task && !(app.admin && runs_as_admin(j)))
                .take(30)
                .peekable();
            if list.peek().is_none() {
                continue;
            }
            let from = out.len();
            if !task {
                out.push(item(0, "Recent"));
            }
            out.extend(list.map(|(i, j)| item(30 + i, j.name.clone())));
            out.push(line());
            mark(&mut out, from, if task { Part::Task } else { Part::Doc });
            // The app's own "New window" stands in for the Dock's row (actions.rs `menu`).
            if task && app.open.is_empty() {
                let new = |r: &Row| r.label.to_lowercase().contains("new window");
                if let Some(i) = out[from..].iter().position(new) {
                    out[from + i].part = Part::Fixed;
                    let end = out.len() - 1;
                    mark(&mut out, end, Part::Fixed);
                }
            }
        }
    }
    for (i, (title, down, tucked)) in windows.iter().enumerate() {
        let from = out.len();
        if windows.len() > 1 {
            out.push(item(0, format!("{}. {title}", i + 1)));
        }
        out.push(item(
            100 + i * 2,
            if *down { "Restore" } else { "Minimize" },
        ));
        if !tucked {
            let close = if windows.len() == 1 {
                "Quit"
            } else {
                "Close window"
            };
            out.push(item(101 + i * 2, close));
        }
        out.push(line());
        mark(&mut out, from, Part::Window(i));
    }
    let Some(app) = app else {
        out.extend(fixed_rows(shown));
        return out;
    };
    // Closed to the tray, Quit and New Window do nothing.
    let hidden = !windows.is_empty() && windows.iter().all(|w| w.2);
    if !app.open.is_empty() && !(hidden && app.open == "New Window") {
        out.push(item(20, app.open));
    }
    if app.admin {
        out.push(item(26, ADMIN));
    }
    if windows.len() > 1 {
        out.push(item(21, "Minimize all"));
        if !hidden {
            out.push(item(22, "Quit"));
        }
    }
    if app.keep.is_some() || app.reveal {
        out.push(line());
    }
    if let Some(pinned) = app.keep {
        out.push(Row {
            checked: pinned,
            ..item(23, "Keep in Dock")
        });
    }
    if app.reveal {
        out.push(item(24, "Show in Explorer"));
    }
    if !windows.is_empty() {
        out.push(line());
        out.push(item(25, "End task…"));
    }
    out
}
/// On top of a folder tile's menu.
pub(super) fn folder_rows() -> [Row; 2] {
    [item(LOOK, "Colour and symbol"), line()]
}
/// On top of the menu of an app that has sound.
pub(super) fn sound_rows(muted: bool, volume: f32, browser: bool) -> [Row; 3] {
    let mute = Row {
        checked: muted,
        hint: if browser { "whole browser" } else { "" },
        ..item(MUTE, "Mute")
    };
    let volume = Row {
        level: Some(volume.clamp(0., 1.)),
        ..item(VOLUME, "Volume")
    };
    [mute, volume, line()]
}
pub(super) fn trash_rows(shown: [bool; 6]) -> Vec<Row> {
    let mut out = vec![item(40, "Open"), item(41, "Empty Trash…"), line()];
    out.extend(fixed_rows(shown));
    out
}
/// What a row of an app's or the Dock's menu means.
pub(super) fn choice(id: usize, windows: &[Target]) -> Option<Choice> {
    Some(match id {
        10..=15 => Choice::Fixed(id - 10),
        20 => Choice::Open,
        21 => Choice::Hide,
        22 => Choice::Quit,
        23 => Choice::Keep,
        24 => Choice::Reveal,
        25 => Choice::ForceQuit,
        26 => Choice::Admin,
        30..=99 => Choice::Jump(id - 30),
        100.. => {
            let i = (id - 100) / 2;
            let down = windows.get(i)?.1;
            let command = if id % 2 == 1 {
                Command::Close
            } else if down {
                Command::Restore
            } else {
                Command::Minimize
            };
            Choice::Action(i, command)
        }
        _ => return None,
    })
}
pub(super) fn trash_choice(id: usize) -> Option<TrashChoice> {
    match id {
        40 => Some(TrashChoice::Open),
        41 => Some(TrashChoice::Empty),
        10..=15 => Some(TrashChoice::Fixed(id - 10)),
        _ => None,
    }
}
/// Row keys in the card (row index added).
pub(super) const KEY: usize = 200;
/// The row that opens the colours and symbols (folder.rs).
pub(super) const LOOK: usize = 27;
/// The rows of an app that has sound (sound.rs).
pub(super) const MUTE: usize = 28;
const VOLUME: usize = 29;
/// The volume's track in its row: x and width. Its fill and its number are layers of their own.
const TRACK: [u32; 2] = [84, 108];
pub(super) const LEVEL: usize = 1000;
pub(super) const PERCENT: usize = 1001;
/// The track answers a little past its ends, so 0 and 100 are easy to hit.
const REACH: u32 = 8;
/// The volume at `x` DIP in the card.
pub(super) fn level_at(x: f32) -> f32 {
    ((x - (8 + TRACK[0]) as f32) / TRACK[1] as f32).clamp(0., 1.)
}
pub(super) fn percent(ui: &Ui, level: f32) -> Result<Node> {
    let text = format!("{}%", (level * 100.).round());
    let label = ui.label(&text, 12., 500, 40, true, ink())?;
    Ok(label.fixed_width(40, glass_ui::Align::End)?.keyed(PERCENT))
}
/// The volume's own parts of its row; the part keyed `key` takes the pointer.
fn slider(ui: &Ui, level: f32, key: usize, lit: bool) -> Result<Vec<(u32, u32, Node)>> {
    let bar = |w, h, argb| {
        Node::leaf(
            w,
            h,
            Paint::Rect {
                argb,
                radius: h as f32 / 2.,
                border: None,
            },
        )
    };
    let tint = |alpha: u32| ink() & 0xffffff | alpha << 24;
    let at = (ROW - 6) / 2;
    let name = format!(
        "Volume {}%, plus and minus change it",
        (level * 100.).round()
    );
    let hit = bar(
        TRACK[1] + 2 * REACH,
        ROW - 4,
        tint(if lit { 0x1e } else { 0 }),
    )?
    .keyed(key)
    .accessible(&name, glass_ui::Role::Slider);
    let number = percent(ui, level)?;
    Ok(vec![
        (TRACK[0] - REACH, 2, hit),
        (TRACK[0], at, bar(TRACK[1], 6, tint(0x40))?),
        (
            TRACK[0],
            at,
            bar(TRACK[1], 6, ink())?.filled(level)?.keyed(LEVEL),
        ),
        (
            WIDTH - 16 - 8 - number.size().0,
            ROW.saturating_sub(number.size().1) / 2,
            number,
        ),
    ])
}
const WIDTH: u32 = 260;
fn heading() -> u32 {
    popups::pick(0xffdfe3ea, 0xff2b303b)
}
pub(super) fn ink() -> u32 {
    popups::pick(0xfff5f6fa, 0xff13151a)
}
/// A row that does nothing now: fainter, and still readable.
fn faint() -> u32 {
    ink() & 0xffffff | 0xa6000000
}
pub(super) const ROW: u32 = 28;
/// Empty glass over the first row and under the last: the plate's rim bends what lies behind over
/// 24.5 DIP (glass-ui's `bend.rs`), and words there are hard to read. With the row's own inset
/// (4 DIP) they start past it.
pub(super) const PAD_Y: u32 = 22;
fn height(row: &Row) -> u32 {
    match row.id {
        0 if row.label.is_empty() => 9,
        0 if !row.off => 24,
        _ => ROW,
    }
}
/// A menu taller than the screen's room loses its recent files first (the last one first), then
/// the app's tasks, then whole windows: never a heading over nothing or a name without actions.
// shortcut: no scrolling; add a scroll viewport if anyone ever misses a cut row.
pub(super) fn fit(rows: &mut Vec<Row>, room: u32) {
    let tall = |rows: &[Row]| rows.iter().map(height).sum::<u32>() + 2 * PAD_Y;
    while tall(rows) > room {
        let last = |part| rows.iter().rposition(|r| r.part == part && r.id != 0);
        if let Some(i) = last(Part::Doc).or_else(|| last(Part::Task)) {
            let part = rows.remove(i).part;
            if !rows.iter().any(|r| r.part == part && r.id != 0) {
                rows.retain(|r| r.part != part);
            }
        } else if let Some(window) = rows
            .iter()
            .rev()
            .map(|r| r.part)
            .find(|p| matches!(p, Part::Window(_)))
        {
            rows.retain(|r| r.part != window);
        } else {
            break;
        }
    }
}
/// The row to light after `event`: the pointer's or the keyboard's (`None`: no change).
pub(super) fn lit(event: Option<(usize, Event)>, hot: Option<usize>) -> Option<Option<usize>> {
    let next = match event {
        Some((4, Event::Hover(over))) => over,
        Some((4, Event::Focus(key))) => Some(key),
        _ => return None,
    };
    (next != hot).then_some(next)
}
/// The card, on the glass plate and hover colour of the stack's file menu.
pub(super) fn card(ui: &Ui, rows: &[Row], hot: Option<usize>) -> Result<Node> {
    let mut parts = Vec::new();
    let mut y = PAD_Y;
    for (i, row) in rows.iter().enumerate() {
        let h = height(row);
        if row.label.is_empty() {
            let rule = Node::leaf(
                WIDTH - 32,
                1,
                Paint::Rect {
                    argb: popups::pick(0x38ffffff, 0x2618203a),
                    radius: 0.,
                    border: None,
                },
            )?;
            parts.push((16, y + h / 2, rule));
        } else {
            let header = row.id == 0 && !row.off;
            let (size, colour) = if header {
                (12., heading())
            } else {
                (13., if row.off { faint() } else { ink() })
            };
            let label = ui.label(&row.label, size, 500, WIDTH - 56, false, colour)?;
            let at = h.saturating_sub(label.size().1) / 2;
            let mut inner = vec![(if header { 8 } else { 24 }, at, label)];
            if row.checked {
                let mark = ui.symbol('\u{e73e}', 11., ink())?;
                inner.push((7, h.saturating_sub(mark.size().1) / 2, mark));
            }
            if !row.hint.is_empty() {
                let hint = ui.label(row.hint, 11., 500, 120, false, faint())?;
                let (w, tall) = hint.size();
                inner.push((WIDTH - 16 - 8 - w, h.saturating_sub(tall) / 2, hint));
            }
            if let Some(level) = row.level {
                inner.extend(slider(ui, level, KEY + i, hot == Some(KEY + i))?);
                let row = Node::leaf(WIDTH - 16, h, Paint::Empty)?;
                parts.push((8, y, row.keyed(LEVEL + 2).with_children(inner)?));
                y += h;
                continue;
            }
            let mut node = Node::leaf(
                WIDTH - 16,
                h,
                Paint::Rect {
                    argb: if hot == Some(KEY + i) { 0x994677da } else { 0 },
                    radius: 9.,
                    border: None,
                },
            )?
            .keyed(KEY + i)
            .with_children(inner)?;
            if row.id != 0 {
                let name = match row.hint {
                    "" => row.label.clone(),
                    hint => format!("{}, {hint}", row.label),
                };
                node = node.accessible(&name, glass_ui::Role::MenuItem);
            }
            parts.push((8, y, node));
        }
        y += h;
    }
    Ok(Node::leaf(WIDTH, y + PAD_Y, Paint::Empty)?
        .transparent()
        .keyed(2)
        .with_children(vec![(
            0,
            0,
            popups::plate(WIDTH, y + PAD_Y)?.with_children(parts)?,
        )])?)
}

/// The colours and symbols, on the menu's own plate.
pub(super) fn looks(ui: &Ui, look: Worn, usual: char, hot: Option<usize>) -> Result<Node> {
    let hot = hot.map(|k| k - KEY);
    let parts = folder::picker(ui, look, usual, ink(), hot, KEY)?;
    let parts = parts.into_iter().map(|(x, y, n)| (x + 16, y + PAD_Y, n));
    let [w, h] = folder::PICKER;
    let (w, h) = (w + 32, h + 2 * PAD_Y);
    Ok(Node::leaf(w, h, Paint::Empty)?
        .transparent()
        .keyed(2)
        .with_children(vec![(
            0,
            0,
            popups::plate(w, h)?.with_children(parts.collect())?,
        )])?)
}

/// Every word lies past the bent rim, top and bottom, in both of the Dock's menus.
#[test]
fn no_row_lies_in_the_bent_rim() -> Result<()> {
    fn words(n: &Node, y: u32, out: &mut Vec<[u32; 2]>) {
        if matches!(n.paint(), Paint::Text { .. }) {
            out.push([y, y + n.size().1]);
        }
        for c in n.children() {
            words(c, y + c.origin().1, out);
        }
    }
    let ui = Ui::new_proof()?;
    let long = long_menu(3, &["One", "Two"], 2);
    for card in [
        card(&ui, &long, None)?,
        card(&ui, &trash_rows([true; 6]), None)?,
        popups::switches(&ui, [true; 6])?,
        looks(&ui, Worn::default(), '\u{e8b7}', None)?,
        card(
            &ui,
            &[&sound_rows(true, 1., true)[..], &long].concat(),
            None,
        )?,
    ] {
        let (w, h) = card.size();
        let rim = 0.875 * (10. + 0.07 * w.min(h) as f32).min(28.);
        let mut all = vec![];
        words(&card, 0, &mut all);
        assert!(all.len() > 6);
        for [top, bottom] in all {
            assert!(
                top as f32 >= rim && (h - bottom) as f32 >= rim,
                "{top} {bottom} of {h}"
            );
        }
    }
    Ok(())
}
#[cfg(test)]
fn labels(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.label.as_str()).collect()
}
#[test]
fn an_app_menu_keeps_every_action_of_the_old_one() {
    let jump = [glass_sys::desktop::dock::jump::JumpItem {
        name: "report.txt".into(),
        target: String::new(),
        args: String::new(),
        with: None,
        task: false,
    }];
    let app = AppMenu {
        jump: &jump,
        open: "New Window",
        keep: Some(true),
        reveal: true,
        admin: true,
    };
    let two = [("One".into(), false, false), ("Two".into(), true, false)];
    let list = rows(Some(&app), &two, [true; 6]);
    assert_eq!(
        labels(&list),
        [
            "Recent",
            "report.txt",
            "",
            "1. One",
            "Minimize",
            "Close window",
            "",
            "2. Two",
            "Restore",
            "Close window",
            "",
            "New Window",
            "Run as administrator",
            "Minimize all",
            "Quit",
            "",
            "Keep in Dock",
            "Show in Explorer",
            "",
            "End task…"
        ]
    );
    assert!(list.iter().any(|r| r.label == "Keep in Dock" && r.checked));
    let pick = |label: &str| {
        choice(
            list.iter().find(|r| r.label == label).map_or(0, |r| r.id),
            &two,
        )
    };
    assert!(matches!(pick("Minimize"), Some(Choice::Action(0, c)) if c == Command::Minimize));
    assert!(matches!(pick("Restore"), Some(Choice::Action(1, c)) if c == Command::Restore));
    assert!(matches!(pick("Close window"), Some(Choice::Action(0, c)) if c == Command::Close));
    assert!(matches!(pick("report.txt"), Some(Choice::Jump(0))));
    assert!(matches!(pick("New Window"), Some(Choice::Open)));
    assert!(matches!(pick("Run as administrator"), Some(Choice::Admin)));
    assert!(matches!(pick("Minimize all"), Some(Choice::Hide)));
    assert!(matches!(pick("Quit"), Some(Choice::Quit)));
    assert!(matches!(pick("Keep in Dock"), Some(Choice::Keep)));
    assert!(matches!(pick("Show in Explorer"), Some(Choice::Reveal)));
    assert!(matches!(pick("End task…"), Some(Choice::ForceQuit)));
    assert!(pick("Recent").is_none() && pick("").is_none());
    // Closed to the tray: nothing that does nothing there.
    let tray = [("Tray".into(), true, true)];
    assert_eq!(
        labels(&rows(Some(&app), &tray, [true; 6]))[3..6],
        ["Restore", "", "Run as administrator"]
    );
}
#[test]
fn running_as_administrator_is_offered_once() {
    let task = |name: &str| glass_sys::desktop::dock::jump::JumpItem {
        name: name.into(),
        target: String::new(),
        args: String::new(),
        with: None,
        task: true,
    };
    let jump = [
        task("Run as Administrator"),
        task("Run ISE as Administrator"),
    ];
    let list = |admin| {
        let app = AppMenu {
            jump: &jump,
            open: "New Window",
            keep: None,
            reveal: false,
            admin,
        };
        rows(Some(&app), &[], [true; 6])
    };
    let both = list(true);
    assert_eq!(
        labels(&both),
        ["Run ISE as Administrator", "", "New Window", ADMIN]
    );
    // The task that stays still starts itself.
    assert!(matches!(choice(both[0].id, &[]), Some(Choice::Jump(1))));
    // Where the Dock has no row of its own, the app's stays.
    assert_eq!(labels(&list(false))[0], "Run as Administrator");
}
#[test]
fn the_dock_and_trash_lists() {
    let shown = [true, false, true, true, true, true];
    let list = rows(None, &[], shown);
    assert_eq!(
        labels(&list),
        [
            "Show in Dock",
            "Apps",
            "Mission Control",
            "Games",
            "Downloads",
            "Control Center",
            "Trash"
        ]
    );
    assert!(list[1].checked && !list[2].checked);
    assert!(matches!(choice(list[2].id, &[]), Some(Choice::Fixed(1))));
    let trash = trash_rows(shown);
    assert_eq!(labels(&trash)[..3], ["Open", "Empty Trash…", ""]);
    assert_eq!(trash_choice(trash[0].id), Some(TrashChoice::Open));
    assert_eq!(trash_choice(trash[1].id), Some(TrashChoice::Empty));
    assert_eq!(trash_choice(trash[4].id), Some(TrashChoice::Fixed(0)));
    assert_eq!(trash_choice(0), None);
}
#[test]
fn a_long_menu_loses_recent_files_first() {
    let mut list = long_menu(3, &[], 1);
    let room = tall(&list) - 2 * ROW;
    fit(&mut list, room);
    assert_eq!(
        labels(&list)[..5],
        ["Recent", "doc 0", "", "Minimize", "Quit"]
    );
}
#[test]
fn the_menu_is_a_glass_card_of_pickable_rows() -> Result<()> {
    let ui = Ui::new_proof()?;
    let list = trash_rows([true; 6]);
    let card = card(&ui, &list, Some(KEY))?;
    assert_eq!(card.size().0, WIDTH);
    let tall = list.iter().map(height).sum::<u32>() + 2 * PAD_Y;
    assert_eq!(card.size().1, tall);
    let host = ui.host(glass_ui::Kind::Popup, &card, 200, false)?;
    assert!(host.layer(1).is_ok() && host.layer(KEY).is_ok());
    assert!(!host.visible());
    Ok(())
}
#[cfg(test)]
fn long_menu(docs: usize, tasks: &[&str], windows: usize) -> Vec<Row> {
    let item = |name: String, task| glass_sys::desktop::dock::jump::JumpItem {
        name,
        target: String::new(),
        args: String::new(),
        with: None,
        task,
    };
    let mut jump: Vec<_> = (0..docs).map(|i| item(format!("doc {i}"), false)).collect();
    jump.extend(tasks.iter().map(|t| item((*t).into(), true)));
    let own_new = tasks.contains(&"New window");
    let app = AppMenu {
        jump: &jump,
        open: if own_new { "" } else { "New Window" },
        keep: Some(true),
        reveal: true,
        admin: false,
    };
    let windows: Vec<Target> = (0..windows)
        .map(|i| (format!("w{i}"), false, false))
        .collect();
    rows(Some(&app), &windows, [true; 6])
}
#[cfg(test)]
fn tall(rows: &[Row]) -> u32 {
    rows.iter().map(height).sum::<u32>() + 2 * PAD_Y
}
#[test]
fn a_long_menu_keeps_new_window_and_drops_documents_first() {
    let mut list = long_menu(6, &["New window", "New Incognito window"], 3);
    let room = tall(&list) - 3 * ROW;
    fit(&mut list, room);
    let seen = labels(&list);
    assert!(seen.contains(&"doc 2") && !seen.contains(&"doc 3"));
    assert!(seen.contains(&"New window") && seen.contains(&"New Incognito window"));
    // Less room still: no "Recent" heading over nothing, then the other task, never this one.
    let mut list = long_menu(6, &["New window", "New Incognito window"], 3);
    fit(&mut list, 420);
    let seen = labels(&list);
    assert!(!seen.contains(&"Recent") && !seen.contains(&"New Incognito window"));
    assert!(seen.contains(&"New window") && !seen[0].is_empty());
}
#[test]
fn a_long_menu_drops_whole_windows_and_always_fits() {
    for blocked in [false, true] {
        let mut list = long_menu(2, &[], 14);
        grey(&mut list, &[blocked; 14]);
        fit(&mut list, 600);
        assert!(tall(&list) <= 600, "{}", tall(&list));
        let count = |s: &str| list.iter().filter(|r| r.label == s).count();
        let titles = list.iter().filter(|r| r.label.contains(". w")).count();
        assert!(titles > 0 && titles < 14, "{titles}");
        assert_eq!(
            (count("Minimize"), count("Close window")),
            (titles, titles),
            "no name without its actions"
        );
        assert_eq!(count("End task…"), 1);
    }
}
#[test]
fn an_elevated_app_cannot_be_quit_or_minimised_at_once() {
    let ids = |blocked: &[bool]| {
        let mut list = long_menu(0, &[], 2);
        grey(&mut list, blocked);
        ["Minimize all", "Quit"].map(|s| list.iter().find(|r| r.label == s).map(|r| r.id))
    };
    assert_eq!(ids(&[true, true]), [Some(0), Some(0)]);
    assert_eq!(ids(&[true, false]), [Some(21), Some(22)], "one still can");
}
#[test]
fn the_keyboard_lights_the_row_enter_would_run() {
    let at = |e| lit(Some((4, e)), Some(KEY));
    assert_eq!(at(Event::Focus(KEY + 2)), Some(Some(KEY + 2)));
    assert_eq!(at(Event::Hover(None)), Some(None));
    assert_eq!(at(Event::Hover(Some(KEY))), None, "no change");
    assert_eq!(
        lit(Some((0, Event::Focus(KEY + 2))), None),
        None,
        "the Dock"
    );
    let source = include_str!("popups.rs");
    assert!(source.contains("menu::lit(event, m.hot)"));
    assert!(source.contains("m.input.set_navigation_focus(hot)"));
}
/// Greys the window rows Windows would refuse: `blocked[i]` is window `i`. With every window
/// blocked, "Minimize all" and "Quit" would do nothing either.
pub(super) fn grey(rows: &mut [Row], blocked: &[bool]) {
    for row in rows.iter_mut().filter(|r| r.id >= 100) {
        if blocked.get((row.id - 100) / 2) == Some(&true) {
            (row.id, row.off) = (0, true);
        }
    }
    if !blocked.is_empty() && blocked.iter().all(|b| *b) {
        for row in rows.iter_mut().filter(|r| matches!(r.id, 21 | 22)) {
            (row.id, row.off) = (0, true);
        }
    }
}
#[test]
fn an_elevated_windows_rows_are_grey() {
    let windows = [
        ("A".to_string(), false, false),
        ("B".to_string(), true, false),
    ];
    let mut list = rows(None, &windows, [true; 6]);
    grey(&mut list, &[false, true]);
    let ids: Vec<usize> = list.iter().map(|r| r.id).filter(|i| *i >= 100).collect();
    assert_eq!(ids, [100, 101]);
    let off = list.iter().position(|r| r.label == "Restore" && r.id == 0);
    let off = off.expect("a blocked row");
    // Drawn as the row it is, only fainter: not as a heading.
    fn find(n: &Node, key: usize) -> Option<&Node> {
        (n.key() == Some(key))
            .then_some(n)
            .or_else(|| n.children().iter().find_map(|c| find(c, key)))
    }
    let ui = Ui::new_proof().expect("ui");
    let card = card(&ui, &list, None).expect("card");
    let look = |i: usize| {
        let row = find(&card, KEY + i).expect("row");
        let label = &row.children()[0];
        let Paint::Text { argb, .. } = label.paint() else {
            panic!("no label")
        };
        (label.origin().0, row.size().1, argb >> 24)
    };
    let on = (list.iter()).position(|r| r.id == 100).expect("a live row");
    assert_eq!((look(off).0, look(off).1), (look(on).0, look(on).1));
    assert!(look(off).2 <= 0xb0 && look(on).2 == 0xff);
}
/// Words on the plate of either look, over a white and a black window, at the clearest glass;
/// the plate is 35% strong at least (`colour_fill`).
#[test]
fn the_words_read_on_clear_glass() -> Result<()> {
    use glass_ui::{Tone, over};
    fn fills(n: &Node, all: &mut Vec<u32>) {
        if let Paint::Rect { argb, .. } = n.paint() {
            all.push(*argb & 0xffffff);
        }
        n.children().iter().for_each(|c| fills(c, all));
    }
    let ui = Ui::new_proof()?;
    let light = |c| glass_core::luminance(c) + 0.05;
    let halo = u32::from(glass_ui::halo_shade()) << 24;
    for (tone, plate, shade) in [
        (Tone::Dark, 0x25282c, 0),
        (Tone::Light, popups::LIGHT_PLATE, 0xffffff),
    ] {
        popups::wear(tone);
        let mut all = vec![];
        fills(&card(&ui, &trash_rows([true; 6]), None)?, &mut all);
        assert!(all.contains(&plate), "the plate goes with {tone:?}");
        let fill = plate | u32::from(glass_ui::plate_alpha(100, false).max(89)) << 24;
        for (ink, least) in [(heading(), 4.5), (ink(), 4.5), (faint(), 3.)] {
            for window in [0xff000000, 0xffffffff] {
                // The halo glass-ui bakes round words on glass.
                let back = over(halo | shade, over(fill, window));
                let (a, b) = (light(over(ink, back)), light(back));
                let ratio = a.max(b) / a.min(b);
                assert!(ratio >= least, "{tone:?} {ink:x} {window:x}: {ratio}");
            }
        }
    }
    popups::wear(Tone::Dark);
    Ok(())
}
