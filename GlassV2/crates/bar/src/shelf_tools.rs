//! The shelf card's File tools: the job that runs or just ended, and the menu for the files.
use super::activity_draw::{CARD_W, Hit, SHELF_ROW};
use super::*;
use glass_sys::file_tools::{self, Pick, Tool, View};
use std::path::{Path, PathBuf};

/// Popup ids, clear of the shelf's and the clock's: the job row, "File tools", Back, one row per
/// tool, and each file's "...".
pub(crate) const JOB_BUTTON: usize = 1160;
pub(crate) const SHELF_TOOLS: usize = 1166;
pub(crate) const TOOL_BACK: usize = 1168;
pub(crate) const TOOL_ROW: usize = 1180;
const TOOL_ROWS: usize = 20;
pub(crate) const SHELF_MORE: usize = SHELF_ROW + 2;
const SHELF_DOTS: usize = SHELF_ROW + 6;
/// A file row's "Phone" button; its word is the next id.
pub(crate) const SHELF_PHONE: usize = SHELF_ROW + 7;

/// What the open shelf card knows of the tools. Read once per click, never while drawing.
#[derive(Clone, Default)]
pub struct ShelfTools {
    /// Settings > File tools, when the card opened.
    pub on: bool,
    pub page: Option<Page>,
    /// Settings > Send a file to your phone, when the card opened.
    pub phone: bool,
}
/// The menu for one file or the whole shelf.
#[derive(Clone)]
pub struct Page {
    pub files: Vec<PathBuf>,
    pub offered: Vec<Tool>,
    pub group: Option<&'static str>,
}
impl ShelfTools {
    /// shortcut: looks at every file on the bar's thread, so a sleeping network or USB drive
    /// stalls the bar on this click; read on a worker if that is ever seen.
    pub fn open(&mut self, files: Vec<PathBuf>) {
        let offered = file_tools::actions(&files);
        self.page = Some(Page {
            files,
            offered,
            group: None,
        });
    }
    pub fn back(&mut self) {
        if let Some(p) = &mut self.page
            && p.group.take().is_none()
        {
            self.page = None;
        }
    }
    /// A row of the menu: a heading opens; a tool comes back with its files, and the menu goes.
    pub fn press(&mut self, row: usize) -> Option<(Tool, Vec<PathBuf>)> {
        let page = self.page.as_mut()?;
        match *file_tools::menu(&page.offered, page.group).get(row)? {
            Pick::Group(name) => {
                page.group = Some(name);
                None
            }
            Pick::Tool(tool) => Some((tool, self.page.take()?.files)),
        }
    }
}
const LEFT_EDGE: u32 = 30;
const RIGHT_EDGE: u32 = 10 + CARD_W - 20;

/// A small round-ended button; its words are `id + 1`.
pub(super) fn chip(
    ui: &Ui,
    c: &mut Scene,
    hits: &mut Vec<Hit>,
    (id, r, text): (usize, Rect, &str),
    ink: u32,
) -> Result<()> {
    let mut g = Scene::new(r);
    let words = ui.label(text, 12., 500, r.w - 8, false, ink)?;
    g.centered(r, words.keyed(id + 1))?;
    let plate = shape(r, ink & 0xffffff | 26 << 24, r.h as f32 / 2., None)?;
    c.place(
        r.x,
        r.y,
        g.finish(plate.keyed(id).accessible(text, Role::Button))?,
    )?;
    hits.push((id, [r.x, r.y, r.w, r.h]));
    Ok(())
}
/// The job's line, its bar and one button: Cancel while it works, Show for what it made.
pub(super) fn job_row(
    ui: &Ui,
    c: &mut Scene,
    hits: &mut Vec<Hit>,
    job: &View,
    (y, ink, tone): (u32, u32, u32),
) -> Result<u32> {
    let button = match job.end {
        None if !job.stopping => Some("Cancel"),
        Some(_) if !job.made.is_empty() => Some("Show"),
        _ => None,
    };
    let mut width = RIGHT_EDGE - LEFT_EDGE;
    if let Some(text) = button {
        let r = rect(RIGHT_EDGE - 64, y, 64, 26);
        chip(ui, c, hits, (JOB_BUTTON, r, text), ink)?;
        width -= 72;
    }
    let line = ui.label(&job.line(), 13., 500, width, false, ink)?;
    c.centered(
        rect(LEFT_EDGE, y, line.size().0, 26),
        line.keyed(JOB_BUTTON + 2),
    )?;
    if job.end.is_some() {
        return Ok(y + 34);
    }
    let width = RIGHT_EDGE - LEFT_EDGE;
    let done = (job.fraction().unwrap_or(0.) * width as f32) as u32;
    let y = y + 32;
    c.add(
        rect(LEFT_EDGE, y, width, 4),
        JOB_BUTTON + 3,
        ink & 0xffffff | 40 << 24,
        2.,
    )?;
    if done > 0 {
        c.add(
            rect(LEFT_EDGE, y, done.clamp(4, width), 4),
            JOB_BUTTON + 4,
            tone,
            2.,
        )?;
    }
    Ok(y + 14)
}
/// The menu page instead of the file rows; the next free y.
pub(super) fn tools_page(
    ui: &Ui,
    c: &mut Scene,
    hits: &mut Vec<Hit>,
    page: &Page,
    (mut y, ink): (u32, u32),
) -> Result<u32> {
    let back = rect(LEFT_EDGE, y, 58, 24);
    chip(ui, c, hits, (TOOL_BACK, back, "Back"), ink)?;
    let title = match (page.group, &page.files[..]) {
        (Some(group), _) => group.to_owned(),
        (None, [one]) => name(one).into_owned(),
        (None, many) => format!("{} files", many.len()),
    };
    let title = ui.label(&title, 13., 600, RIGHT_EDGE - back.end() - 10, false, ink)?;
    c.centered(
        rect(back.end() + 10, y, title.size().0, 24),
        title.keyed(TOOL_BACK + 2),
    )?;
    y += 34;
    let rows = file_tools::menu(&page.offered, page.group);
    if rows.is_empty() {
        let none = ui.label("Nothing fits these files", 12., 400, 280, false, ink)?;
        c.place(LEFT_EDGE, y, none.keyed(TOOL_BACK + 3))?;
        return Ok(y + 24);
    }
    for (i, row) in rows.iter().take(TOOL_ROWS).enumerate() {
        let r = rect(18, y, CARD_W - 16, 32);
        let mut g = Scene::new(r);
        let text = ui.label(row.label(), 13., 500, 260, false, ink)?;
        g.centered(
            rect(LEFT_EDGE, y, text.size().0, 32),
            text.keyed(TOOL_ROW + TOOL_ROWS + i),
        )?;
        if matches!(row, Pick::Group(_)) {
            let more = glyph(ui, '\u{e76c}', 9., quiet(ink, 160))?;
            g.centered(
                rect(RIGHT_EDGE - 16, y, 16, 32),
                more.keyed(TOOL_ROW + 2 * TOOL_ROWS + i),
            )?;
        }
        let plate = shape(r, ink & 0xffffff | 14 << 24, 10., None)?;
        c.place(
            r.x,
            r.y,
            g.finish(
                plate
                    .keyed(TOOL_ROW + i)
                    .accessible(row.label(), Role::Button),
            )?,
        )?;
        hits.push((TOOL_ROW + i, [r.x, r.y, r.w, r.h]));
        y += 35;
    }
    Ok(y)
}
/// The "..." of one file row.
pub(super) fn more_button(
    ui: &Ui,
    g: &mut Scene,
    hits: &mut Vec<Hit>,
    (i, r): (usize, Rect),
    ink: u32,
) -> Result<()> {
    let mut b = Scene::new(r);
    let dots = glyph(ui, '\u{e712}', 10., quiet(ink, 190))?;
    b.centered(r, dots.keyed(SHELF_DOTS + i))?;
    let plate = shape(r, ink & 0xffffff | 20 << 24, 12., None)?.keyed(SHELF_MORE + i);
    g.place(
        r.x,
        r.y,
        b.finish(plate.accessible("File tools", Role::Button))?,
    )?;
    hits.push((SHELF_MORE + i, [r.x, r.y, r.w, r.h]));
    Ok(())
}
fn name(file: &Path) -> std::borrow::Cow<'_, str> {
    file.file_name()
        .map_or_else(|| file.to_string_lossy(), |n| n.to_string_lossy())
}

#[cfg(test)]
pub(crate) fn tools_sample(file: PathBuf) -> Page {
    Page {
        files: vec![file],
        offered: vec![Tool::Under2Mb, Tool::Png, Tool::TurnLeft, Tool::TurnRight],
        group: None,
    }
}
#[cfg(test)]
pub(crate) fn job(id: u32, end: Option<std::result::Result<(), file_tools::Why>>) -> View {
    View {
        id,
        tool: Tool::Under2Mb,
        files: 5,
        done: 2,
        total: 5,
        made: Vec::new(),
        skipped: Vec::new(),
        notes: Vec::new(),
        sizes: None,
        copied: 0,
        at: 0,
        stopping: false,
        end,
    }
}
#[test]
fn the_card_shows_the_job_and_the_tools_inside_its_edge() -> Result<()> {
    let ui = Ui::new_proof()?;
    let s = Settings::default();
    let file = Path::new(r"C:\x\a-very-long-picture-name-that-needs-an-ellipsis-somewhere.jpg");
    let files = [(file, false, 0), (Path::new(r"C:\x\b.jpg"), false, 1)];
    let mut tools = ShelfTools {
        on: true,
        page: None,
        phone: true,
    };
    let ids = |job: Option<&View>, tools: &ShelfTools| -> Result<Vec<usize>> {
        let (card, hits) = super::shelf_card(&ui, &s, &files, job, tools)?;
        let (cw, ch) = card.size();
        for (i, (_, [x, y, w, h])) in hits.iter().enumerate() {
            assert!(*x >= 18 && x + w <= cw - 18 && *y >= 18 && y + h <= ch - 18);
            // No two buttons share a point.
            for (_, [ox, oy, ow, oh]) in &hits[i + 1..] {
                assert!(x + w <= *ox || ox + ow <= *x || y + h <= *oy || oy + oh <= *y);
            }
        }
        // The last row stays off the bent rim (28 DIP at its deepest; 10 are the card's shadow).
        if job.is_none() {
            let last = hits.iter().map(|(_, r)| r[1] + r[3]).max();
            assert!(
                last.is_some_and(|end| end + 28 <= ch - 10),
                "{last:?} of {ch}"
            );
        }
        ui.host(glass_ui::Kind::Popup, &card, 100, false)?;
        Ok(hits.into_iter().map(|h| h.0).collect())
    };
    let rested = ids(None, &tools)?;
    assert!(rested.contains(&SHELF_TOOLS) && rested.contains(&(SHELF_MORE + SHELF_STEP)));
    // Phone on each file row, also while the tools work (the loop above: nothing overlaps).
    assert!(rested.contains(&SHELF_PHONE) && rested.contains(&(SHELF_PHONE + SHELF_STEP)));
    // While a job works its Cancel is there, and no other tool can be picked.
    let mut work = job(1, None);
    let working = ids(Some(&work), &tools)?;
    assert!(working.contains(&JOB_BUTTON) && !working.contains(&SHELF_TOOLS));
    work.stopping = true;
    assert!(!ids(Some(&work), &tools)?.contains(&JOB_BUTTON));
    // The menu: headings open, Back goes one step.
    tools.page = Some(Page {
        files: vec![file.into()],
        offered: vec![Tool::Under2Mb, Tool::Png, Tool::TurnLeft, Tool::TurnRight],
        group: None,
    });
    assert_eq!(
        ids(None, &tools)?,
        [TOOL_BACK, TOOL_ROW, TOOL_ROW + 1, TOOL_ROW + 2]
    );
    assert!(tools.press(2).is_none() && ids(None, &tools)?.len() == 3);
    tools.back();
    assert!(tools.page.as_ref().is_some_and(|p| p.group.is_none()));
    assert_eq!(tools.press(1), Some((Tool::Png, vec![file.into()])));
    assert!(tools.page.is_none());
    Ok(())
}
