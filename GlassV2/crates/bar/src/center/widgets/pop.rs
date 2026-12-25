//! The focusable reminder field and widget menus. Widgets themselves never take focus, so text and the
//! menu's keys need a popup of their own (the reply editor's pattern).
use super::*;

pub(super) const FIELD_W: u32 = 308;
pub(super) const FIELD_H: u32 = 132;
pub(super) const MENU_W: u32 = 196;
pub(super) const MENU_ROWS: [&str; 4] = ["Open", "Show in folder", "Copy path", "Move to Trash"];
pub(super) const EDIT: [&str; 7] = [
    "Small",
    "Medium",
    "Large",
    "Widget Options",
    "Edit All Widgets…",
    "Glass Settings…",
    "Remove Widget",
];
pub(super) fn extra_rows(kind: usize, id: Option<u64>, second: bool) -> &'static [&'static str] {
    match (kind, id) {
        (1, _) if !second => &[
            "Use My Location",
            "Change City…",
            "Add a Second City…",
            "Hourly / Daily Forecast",
        ],
        (1, _) => &[
            "Use My Location",
            "Change City…",
            "Change Second City…",
            "Hourly / Daily Forecast",
            "Remove Second City",
        ],
        (7, _) if second => &[
            "Show all in Explorer",
            "Hide shortcuts",
            "Desktop files",
            "Downloads",
            "All piles",
        ],
        (7, _) => &[
            "Show all in Explorer",
            "Show shortcuts",
            "Desktop files",
            "Downloads",
            "All piles",
        ],
        (8, Some(_)) => &["New Reminder…", "Delete Reminder"],
        (8, None) => &["New Reminder…"],
        _ => &[],
    }
}
pub(super) fn links(kind: usize) -> &'static [(&'static str, widget_data::WidgetLink)] {
    use widget_data::WidgetLink::*;
    match kind {
        0 => &[("Open Calendar", Calendar), ("Date & Time Settings", Date)],
        1 => &[("Open Weather", Weather)],
        2 | 10 => &[
            ("Open Clock", Clock),
            ("Open Weather", Weather),
            ("Date & Time Settings", Date),
        ],
        3 => &[
            ("Battery Settings", Battery),
            ("Bluetooth Settings", Bluetooth),
        ],
        _ => &[],
    }
}
pub(super) fn height(rows: usize) -> u32 {
    12 + 32 * rows as u32
}
pub(super) const SAVE: usize = 15;
pub(super) const CLOSE: usize = 11;
pub(super) const ROW: usize = 21;

pub(super) enum Pop {
    /// The reminder being typed.
    Reminder {
        draft: String,
        high: Option<u16>,
        failed: bool,
    },
    City {
        draft: String,
        high: Option<u16>,
        slot: usize,
        failed: bool,
    },
    Widget {
        kind: usize,
        reminder: Option<u64>,
        extra: &'static [&'static str],
        index: usize,
        size: usize,
        hover: Option<usize>,
    },
    /// Nothing to see: it holds the keyboard for a widget on its back (`flip`), for Escape.
    Keys,
    /// A file's menu; `hover` is the row under the pointer.
    File { path: String, hover: Option<usize> },
}
pub(super) struct Popup<'a> {
    // MenuFocus must restore the prior foreground before the window is destroyed: first field.
    pub focus: glass_ui::MenuFocus,
    pub surface: Surface<'a>,
    pub kind: Pop,
    tone: Tone,
    /// The tree no longer shows `kind`.
    pub stale: bool,
}
pub(super) fn field_tree(ui: &Ui, draft: &str, failed: bool, city: Option<usize>) -> Result<Node> {
    let line = if draft.is_empty() {
        if city.is_some() {
            "City name"
        } else {
            "Call mom at 5pm"
        }
        .to_string()
    } else {
        let start = draft.char_indices().rev().nth(28).map_or(0, |v| v.0);
        format!("{}│", &draft[start..])
    };
    Ok(glass(FIELD_W, FIELD_H, 1)?.with_children(vec![
        (
            18,
            14,
            text(
                ui,
                if let Some(slot) = city {
                    if failed {
                        "City not found. Try again."
                    } else if slot == 0 {
                        "Weather city"
                    } else {
                        "Second city"
                    }
                } else if failed {
                    "Save failed. Retry Add."
                } else {
                    "New reminder"
                },
                14.,
                220,
                WHITE,
            )?
            .keyed(16),
        ),
        (
            18,
            38,
            text(
                ui,
                if city.is_some() {
                    "Enter looks up this city with Open-Meteo. Esc cancels."
                } else {
                    "Enter saves, Esc cancels. Add a time: at 5pm, in 20 min, tomorrow 9am"
                },
                11.,
                FIELD_W - 36,
                MUTED,
            )?
            .keyed(20),
        ),
        (FIELD_W - 42, 8, chip(ui, "×", 28, CLOSE, false)?),
        (
            14,
            82,
            rect(FIELD_W - 28 - 64, 38, thin(0x27ffffff), 16.)?
                .keyed(18)
                .with_children(vec![(
                    11,
                    9,
                    text(
                        ui,
                        &line,
                        13.,
                        FIELD_W - 28 - 64 - 22,
                        if draft.is_empty() { MUTED } else { WHITE },
                    )?
                    .keyed(19),
                )])?,
        ),
        (
            FIELD_W - 14 - 56,
            87,
            chip(
                ui,
                if city.is_some() { "Find" } else { "Add" },
                56,
                SAVE,
                !draft.trim().is_empty(),
            )?,
        ),
    ])?)
}
pub(super) fn menu_tree(
    ui: &Ui,
    rows: &[&str],
    hover: Option<usize>,
    checked: Option<usize>,
) -> Result<Node> {
    let mut parts: Parts = vec![];
    if let Some(i) = hover {
        parts.push((
            6,
            6 + 32 * i as u32,
            rect(MENU_W - 12, 32, thin(0x30ffffff), 10.)?.keyed(80),
        ));
    }
    for (i, name) in rows.iter().enumerate() {
        let y = 6 + 32 * i as u32;
        if checked == Some(i) {
            parts.push((MENU_W - 32, y + 7, text(ui, "✓", 13., 18, WHITE)?.keyed(60)));
        }
        parts.push((
            18,
            y + 7,
            text(ui, name, 13., MENU_W - 36, WHITE)?.keyed(40 + i),
        ));
        parts.push((
            6,
            y,
            rect(MENU_W - 12, 32, 0, 0.)?
                .keyed(ROW + i)
                .accessible(name, glass_ui::Role::MenuItem),
        ));
    }
    Ok(glass(MENU_W, height(rows.len()), 1)?.with_children(parts)?)
}
pub(super) fn tree(ui: &Ui, kind: &Pop) -> Result<Node> {
    match kind {
        Pop::Reminder { draft, failed, .. } => field_tree(ui, draft, *failed, None),
        Pop::City {
            draft,
            failed,
            slot,
            ..
        } => field_tree(ui, draft, *failed, Some(*slot)),
        Pop::Widget {
            kind,
            size,
            hover,
            extra,
            ..
        } => {
            let links = links(*kind);
            let rows: Vec<_> = links
                .iter()
                .map(|r| r.0)
                .chain(extra.iter().copied())
                .chain(EDIT)
                .collect();
            menu_tree(ui, &rows, *hover, Some(rows.len() - EDIT.len() + *size))
        }
        Pop::File { hover, .. } => menu_tree(ui, &MENU_ROWS, *hover, None),
        Pop::Keys => Ok(Node::leaf(1, 1, Paint::Empty)?.keyed(1).transparent()),
    }
}
pub(super) fn keys(kind: &Pop) -> Vec<usize> {
    match kind {
        Pop::Reminder { .. } | Pop::City { .. } => vec![CLOSE, SAVE],
        Pop::Widget { kind, extra, .. } => {
            (ROW..ROW + EDIT.len() + links(*kind).len() + extra.len()).collect()
        }
        Pop::File { .. } => (ROW..ROW + MENU_ROWS.len()).collect(),
        Pop::Keys => vec![],
    }
}
impl<'a> Popup<'a> {
    pub fn open(ui: &'a Ui, kind: Pop, origin: [i32; 2], motion: Motion) -> Result<Self> {
        let mut node = tree(ui, &kind)?;
        let tone = look(origin, node.size());
        if tone != worn() {
            wear(tone);
            node = tree(ui, &kind)?;
        }
        let mut host = ui.host(Kind::Popup, &node, 0, false)?;
        host.place(origin, 22., 0)?;
        host.seed(1, 0.96, 0.)?;
        let focus = host.show_menu()?;
        host.transition(1, glass_ui::Appear::ENTER, false, motion)?;
        let mut input = Input::default();
        input.separate_space();
        let keys = keys(&kind);
        Ok(Self {
            focus,
            surface: Surface { host, input, keys },
            kind,
            tone,
            stale: false,
        })
    }
    /// Show the current `kind` (typed text, hovered row) in place.
    pub fn refresh(&mut self, ui: &Ui, motion: Motion) -> Result<()> {
        self.stale = false;
        wear(self.tone);
        let tree = tree(ui, &self.kind)?;
        match self.kind {
            Pop::Reminder { .. } | Pop::City { .. } => {
                self.surface.host.set_tree(tree)?;
            }
            Pop::Widget { .. } | Pop::File { .. } | Pop::Keys => {
                self.surface.host.animate_tree(tree, motion)?;
            }
        }
        Ok(())
    }
}
