//! Spotlight. Only synthetic rows enter the capture path.
use crate::Result;
use bar::center::reminders;
use games_window::ui::Theme;
use glass_sys::{
    catalog::{Index, Launch},
    desktop::dock::Command,
    file_tools::{self, Pick, Tool, names},
    mission::Open,
    phone_qr, preview, search as shell,
};
use glass_ui::{
    Align, Appear, Curve, Event, Input, Kind, Material, Motion, Node, Paint, Preset, Tone, Ui,
    diagnostics::Observer,
};
use spotlight::{
    cards,
    globe::{Canvas, Globe},
    picks,
};
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
mod carry;
mod clips;
mod control;
mod convert;
mod laptop;
mod quick;
mod walk;
use clips::{CLEAR, COPY_CLIP, PASTE, REMOVE, SURE};
use convert::{CONV, SWAP_UNITS};
use laptop::LAPTOP;
use quick::LIFT;
use walk::{Slide, Walk, Way};
const W: u32 = 824;
const H: u32 = 532;
const CHIPS: [&str; 6] = ["All", "Apps", "Files", "Folders", "Settings", "Web"];
const HEAD: usize = 1;
/// The address of a Glass Settings page's row; Windows pages have their own.
const GLASS_PAGE: &str = "glass:";
/// The list note's width on a reminder row (file ages need 72).
const NOTE_REMINDER: u32 = 120;
/// And on a row of Glass Settings: the longest page name.
const NOTE_PAGE: u32 = 150;
const ESC: usize = 9;
const TOP: usize = 100;
// Keys for parts that appear with the grown glass, so the engine fades them in and out.
const LINE: usize = 2;
const SPLIT: usize = 5;
const EMPTY: usize = 7;
const HOVER: usize = 8;
/// The QR card, and its two sides.
const CARD: usize = 26;
/// The folder walked into, in the field; the count of its items; "Reading…" until they come.
const CRUMB: usize = 18;
const ITEMS: usize = 1018;
const READING: usize = 19;
/// The number of a date's answer in the row and in the preview, and the words beside it.
const NUMBER: usize = 20;
const BIG: usize = 22;
/// The dim inside the glass, under everything.
const SHADE: usize = 23;
/// Marks the bar's lower edge on the bar's own spring: the bar's layer has the height of the next
/// row at once, what is drawn of it grows. Cut by the layer, a square strip stood under the bar.
const FOOT: usize = 24;
/// The number counts up so long.
const COUNTS: f32 = 400.;
const SIDES: [usize; 2] = [27, 28];
/// The small Earth beside "time in Tokyo", its side, and where the words under it start.
const EARTH: usize = 29;
const EARTH_SIDE: u32 = 208;
const EARTH_WORDS: u32 = 338;
const EARTH_ACTION: u32 = 410;
/// The kept colours' chips.
const COLOURS: std::ops::Range<usize> = 40..40 + cards::KEPT;
/// So long a code stays on screen.
const CARD_LIFE: Duration = Duration::from_secs(60);
/// What a file tool is about to do, in the chips' place.
const TASK: usize = 6;
const NOTE: usize = 1 << 38;
const GROUP: usize = 1 << 44;
const ICON: usize = 1 << 40;
const PANE: usize = 1 << 41;
/// The selected row's preview; its texts are keyed from here.
const ROW_PANE: usize = PANE + 1024;
const PICTURE: usize = 1 << 42;
const CARET: usize = 1 << 43;
/// The selection's own picture of the rows, white on the accent, cut to the gliding bar.
const RIDE: usize = 1 << 45;
/// The bar, its foot and its white names. They get other keys when the pick jumps between the
/// list and the rows at its end by itself: the bar then fades over instead of flying.
const BARS: usize = 1 << 51;
const TURNS: usize = 32;
fn bar_keys(turn: usize) -> [usize; 3] {
    match turn % TURNS {
        0 => [4, FOOT, RIDE],
        n => [BARS + n * 3, BARS + n * 3 + 1, BARS + n * 3 + 2],
    }
}
/// So long a click after a late result still means the row that stood there: nobody has seen
/// the new one yet.
const LATE: Duration = Duration::from_millis(300);
/// What leaves while the rest of the list moves up over its place: gone first.
const QUICK: Appear = Appear {
    ms: 80.,
    scale: 1.,
    curve: Curve::Out,
    ..Appear::EXIT
};
/// The rows of a list that another one replaces sideways are gone in so many ms.
const GOING: f32 = 100.;
/// A row changes as one thing: the old picture and words leave together (`QUICK`), and the new
/// ones come together once those are gone (`animate_tree` holds what lands on a leaving layer).
const SWAP: Appear = Appear {
    ms: 120.,
    delay: 0.,
    offset: [0., 0.],
    scale: 1.,
    curve: Curve::Out,
};
/// The sign under a logo that has loaded: it stays until the logo covers it.
const UNDER: Appear = Appear {
    ms: 40.,
    delay: 80.,
    ..SWAP
};
/// Steps closer together than this are a held arrow key.
const HELD: std::time::Duration = std::time::Duration::from_millis(100);
/// Text that echoes the typing changes in place at once, as the field's does.
fn echo(n: Node, key: usize) -> Node {
    n.keyed(key).entering(Appear::NONE).leaving(Appear::NONE)
}
/// The layers of one row, all keyed by what the row is (`State::who`) and its place: another row
/// there has layers of its own, and a row that moved never passes for the one that came.
const ROWS: usize = 1 << 39;
#[derive(Clone, Copy)]
enum Part {
    Row,
    Body,
    Face,
    Icon,
    Words,
    Age,
}
fn part(row: usize, p: Part) -> usize {
    row | (p as usize) << 34
}
/// The first action row beside a result, and the way to the next: five end 30 above the rim.
const ACTIONS: u32 = 337;
const ACTION: u32 = 33;
/// The favourite action's key hint (V1 Ctrl+Shift+P).
const PIN: &str = "Ctrl + Shift + P";
const AS_QR: &str = "Show as QR";
const SHOW_CODE: &str = "Show code";
const AT_FOLDER: &str = "Ctrl + Enter";
const AS_ADMIN: &str = "Ctrl + Shift + Enter";
const REVEAL_FILE: &str = "Show in folder";
const REVEAL_APP: &str = "Open file location";
const NO_ADMIN: &str = "Admin unavailable";
const ADMIN: &str = "Run as administrator";
const COPY: &str = "Copy path";
const LOOK: &str = "Quick Look";
const INSIDE: &str = "Look inside";
const OPEN_WITH: &str = "Open with";
const COPY_FILE: &str = "Copy file";
const FILE_TOOLS: &str = "File tools";
const PROPERTIES: &str = "Properties";
const SHORTCUT: &str = "Create Desktop shortcut";
const APP_SETTINGS: &str = "App settings";
const UNINSTALL: &str = "Uninstall…";
const KEEP: &str = "Keep in Dock";
/// In the right-click menu only: the preview pane has room for five actions.
const MENU_ONLY: [&str; 6] = [
    COPY_FILE,
    PROPERTIES,
    KEEP,
    SHORTCUT,
    APP_SETTINGS,
    UNINSTALL,
];
/// Rows stop above this edge of the plate; the rest is scrolled to. Seven rows under five
/// headings fit exactly.
const BOTTOM: u32 = H - 10;
/// A row and the gap under it, and a heading.
const ROW: u32 = 41;
const HEADING: u32 = 23;
/// The rows kept at the end stand at the bottom under keys of their own (`State::slot`).
const PINNED: usize = 90;
/// The right-click menu's rows (keys MENU + row; its sheet MENU - 1, hover fill MENU - 2).
const MENU: usize = 50;
/// What the right-click menu offers, in this order, where the row has it (V1 right-click).
const MENU_ROWS: [&str; 24] = [
    PASTE,
    COPY_CLIP,
    clips::COPY_RGB,
    clips::COPY_HSL,
    clips::OPEN_LINK,
    clips::WRITE_EMAIL,
    REMOVE,
    CLEAR,
    SURE,
    EDIT_SCRIPT,
    "Open",
    ADMIN,
    NO_ADMIN,
    REVEAL_APP,
    REVEAL_FILE,
    OPEN_WITH,
    COPY,
    COPY_FILE,
    FILE_TOOLS,
    KEEP,
    SHORTCUT,
    PROPERTIES,
    APP_SETTINGS,
    UNINSTALL,
];
/// V1's commands that V2 can run (Actions.cs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cmd {
    Lock,
    Sleep,
    EmptyTrash,
    Restart,
    ShutDown,
    Mission,
    Games,
    Clipboard,
    Grab,
    /// Grab again: a click on a code in its frozen picture reads it.
    Qr,
    /// The keyboard off and the screen black, to wipe them (`crate::cleaning`).
    Clean,
    Mirror,
    Prompter,
    Pin,
    Lens,
    ScrollShot,
}
const EDIT_SCRIPT: &str = "Edit script";
const COMMANDS: [(Cmd, &str, char); 16] = [
    (Cmd::Mirror, "Camera Mirror", '\u{e722}'),
    (Cmd::Prompter, "Teleprompter", '\u{e8bd}'),
    (Cmd::Pin, "Pin a Piece of a Window", '\u{e718}'),
    (Cmd::Lens, "Text Lens", '\u{e8b3}'),
    (Cmd::ScrollShot, "Scrolling Screenshot", '\u{e7c8}'),
    (Cmd::Lock, "Lock Screen", '\u{e72e}'),
    (Cmd::Sleep, "Sleep", '\u{e708}'),
    (Cmd::EmptyTrash, "Empty Trash", '\u{e74d}'),
    (Cmd::Restart, "Restart", '\u{e72c}'),
    (Cmd::ShutDown, "Shut Down", '\u{e7e8}'),
    (Cmd::Mission, "Mission Control", '\u{e7c4}'),
    (Cmd::Games, "Games", '\u{e7fc}'),
    (Cmd::Clipboard, "Clipboard History", '\u{e77f}'),
    (Cmd::Grab, "Grab", '\u{e7a8}'),
    (Cmd::Qr, "Read a QR code on screen", '\u{ed14}'),
    (Cmd::Clean, "Cleaning Mode", '\u{e75c}'),
];
/// What finds the QR row, from "qr" on: its title's other words ("read", "screen") do not.
fn asks_qr(term: &str) -> bool {
    let term = term.replace(" a ", " ");
    term.contains("qr")
        && [
            "qr code on screen",
            "qrcode",
            "scan qr code",
            "read qr code",
            "read qr code on screen",
        ]
        .iter()
        .any(|w| w.starts_with(&term))
}
/// Opens one of Glass's own windows once Spotlight is out of the picture.
fn surface_later(name: &'static str) {
    once_closed(move || {
        let _ = preview::launch_surface(name);
    });
}
impl Cmd {
    /// The words that find a command known by more names than its title.
    fn asked_by(self, q: &str) -> Option<bool> {
        let tool = match self {
            Cmd::Pin => return Some(cards::asks_pin(q)),
            Cmd::Mirror => cards::Tool::Mirror,
            Cmd::Prompter => cards::Tool::Prompter,
            Cmd::Lens => cards::Tool::Lens,
            Cmd::ScrollShot => cards::Tool::ScrollShot,
            _ => return None,
        };
        Some(cards::asks_tool(q, tool))
    }
    /// Never on one Enter or one click (V1 asked first).
    fn asks(self) -> bool {
        matches!(self, Cmd::Restart | Cmd::ShutDown)
    }
    /// Runs the command; false when it could not start.
    fn run(self) -> bool {
        use glass_sys::controls::{Command, Power, Worker};
        let power = match self {
            Cmd::Lock => Power::Lock,
            Cmd::Sleep => Power::Sleep,
            Cmd::Restart => Power::Restart,
            Cmd::ShutDown => Power::ShutDown,
            Cmd::EmptyTrash => {
                // Windows asks to confirm.
                glass_sys::desktop::dock::empty_trash();
                return true;
            }
            Cmd::Mission => return preview::launch_surface("mission").is_ok(),
            Cmd::Games => return preview::launch_surface("games").is_ok(),
            Cmd::Clipboard => {
                // Win+V goes to the app before Spotlight.
                once_closed(|| {
                    glass_sys::island_actions::open_clipboard_history();
                });
                return true;
            }
            Cmd::Grab | Cmd::Qr => {
                once_closed(glass_sys::companion::open);
                return true;
            }
            // The run loop starts them (`State::clean`, `lens`, `pin`).
            Cmd::Clean | Cmd::Lens | Cmd::Pin => return false,
            Cmd::Mirror => {
                // The bar's card takes the keyboard, so it comes after Spotlight gave it back.
                once_closed(|| {
                    let _ = preview::ask("mirror");
                });
                return true;
            }
            Cmd::Prompter => {
                surface_later("prompter");
                return true;
            }
            Cmd::ScrollShot => {
                surface_later("scroll-shot");
                return true;
            }
        };
        std::thread::spawn(move || {
            // V1 waited before sleeping: the Enter key coming up must not wake the screen.
            std::thread::sleep(Duration::from_millis(300));
            if let Ok(worker) = Worker::new(true, || {})
                && worker.submit(Command::Power(power))
            {
                // Dropping the worker closes its gate: give the command time to run.
                std::thread::sleep(Duration::from_secs(5));
            }
        });
        true
    }
}
/// Once Spotlight has closed and the app before it has the front.
fn once_closed(act: impl FnOnce() + Send + 'static) {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(300));
        act()
    });
}
/// Windows' "Open with" dialog, as V1 asked for it.
fn open_with_line(path: &std::path::Path) -> String {
    format!("shell32.dll,OpenAs_RunDLL {}", path.display())
}
fn open_with(path: &std::path::Path) -> bool {
    use std::os::windows::process::CommandExt;
    let Some(root) = std::env::var_os("SystemRoot") else {
        return false;
    };
    // rundll32 takes the rest of the line as the path: quoting it would break it.
    std::process::Command::new(std::path::Path::new(&root).join(r"System32\rundll32.exe"))
        .raw_arg(open_with_line(path))
        .spawn()
        .is_ok()
}
/// A result's right-click menu: the row it was opened on, where, and its actions' names.
struct Menu {
    target: Target,
    xy: [u32; 2],
    names: Vec<&'static str>,
    hover: Option<usize>,
    /// The File tools menu in its place.
    tools: Option<ToolMenu>,
}
struct ToolMenu {
    files: Vec<PathBuf>,
    offered: Vec<Tool>,
    rows: Vec<Pick>,
}
/// A file tool that needs a word or a yes first: Spotlight asks nothing else meanwhile.
struct Task {
    tool: Tool,
    files: Vec<PathBuf>,
    /// The copies' bytes together, for a batch of names.
    size: u64,
    /// The two ends of a trim, and the revision they came for.
    stills: Option<(u64, file_tools::Stills)>,
}
/// "0:47", "0:47.5", "1:02:03".
fn clock(ms: u32) -> String {
    let (s, tenth) = (ms / 1000, ms % 1000 / 100);
    let mut text = match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    };
    if tenth > 0 {
        text += &format!(".{tenth}");
    }
    text
}
impl Task {
    fn rows(&self, typed: &str) -> Vec<Row> {
        let row = |target, title: String, note: String| Row {
            target,
            title,
            note,
            stale: false,
        };
        let say = |i, title: String| row(Target::Say(i), title, String::new());
        if let Some(asks) = self.tool.asks().filter(|_| typed.is_empty()) {
            return vec![say(0, asks.into())];
        }
        if let Err(why) = self.tool.understands(typed) {
            return vec![say(0, why.line().into())];
        }
        if self.tool != Tool::Names {
            let note = "Originals stay".into();
            return vec![row(Target::Make, self.tool.label().into(), note)];
        }
        let names = names::plan(&self.files, typed).unwrap_or_default();
        let mb = self.size.div_ceil(1_000_000);
        let mut rows = vec![row(
            Target::Make,
            format!("Make {} named copies", names.len()),
            format!("{mb} MB · Originals stay"),
        )];
        rows.extend(names.iter().take(5).enumerate().map(|(i, n)| {
            let from = n.from.file_name().unwrap_or_default().to_string_lossy();
            say(i, format!("{from} → {}", n.name().to_string_lossy()))
        }));
        if names.len() > 5 {
            rows.push(say(5, format!("+{} more", names.len() - 5)));
        }
        rows
    }
}
/// A key that changes with `what`, so new content crossfades over the old.
/// `slot` (< 1024) keeps two equal contents in one frame apart.
fn content_key(base: usize, slot: usize, what: &str) -> usize {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    let h = BuildHasherDefault::<DefaultHasher>::default().hash_one(what) as usize;
    base | (h & 0x3f_ffff) << 10 | slot.min(1023)
}
/// How `name` holds the typed `term` (lower case): at its start, at the start of a later word,
/// or only inside one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Holds {
    No,
    Inside,
    Word,
    Start,
}
fn holds(name: &str, term: &str) -> Holds {
    let name = name.to_lowercase();
    if name.starts_with(term) {
        return Holds::Start;
    }
    let mut found = Holds::No;
    for (at, _) in name.match_indices(term) {
        if (name[..at].chars().next_back()).is_none_or(|c| !c.is_alphanumeric()) {
            return Holds::Word;
        }
        found = Holds::Inside;
    }
    found
}
/// The apps for `query`, best first, however often each is used: a name (or the program's file)
/// that starts so, then the rest, then one that only has the letters inside a word. (By its file
/// alone, SETLANG.EXE, a language tool stood above Settings for "set".) Windows' and Glass's own
/// lead where the match is the same.
pub(crate) fn ranked(index: &Index, query: &str, usage: &[u32]) -> Vec<usize> {
    let term = query.trim().to_lowercase();
    let mut found = index.ranked(query, usage);
    if !term.is_empty() {
        found.sort_by_key(|&i| {
            let app = &index.apps()[i];
            let file = app.identity().0;
            let program = file.rsplit('\\').next().unwrap_or(file);
            let whole = || program == format!("{term}.exe");
            let level = match holds(&app.name, &term) {
                Holds::Start => 0,
                // "ch": Google Chrome, whose program starts so, is not behind Character Map.
                Holds::Word if program.starts_with(&term) => 0,
                Holds::Inside => 2,
                _ if whole() => 0,
                _ => 1,
            };
            let own = file.starts_with("windows.immersivecontrolpanel")
                || file.ends_with(r"\glassv2.exe");
            (level, !own)
        });
    }
    found
}
/// How many rows of the list (`prior`) and of those kept at its end (`tail`) were on screen
/// already: none of another filter's. No app or page fitting leaves the end rows alone there,
/// and they still stand still.
fn stayed(prior: usize, tail: usize, same_chip: bool) -> (usize, usize) {
    if same_chip { (prior, tail) } else { (0, 0) }
}
#[test]
fn the_two_last_rows_alone_are_not_new_again() {
    assert_eq!(stayed(0, 2, true), (0, 2));
    assert_eq!(stayed(3, 2, false), (0, 0));
}
/// The menu lies on icons and rows of its own window, where no blur can hide them: it is
/// a solid sheet.
fn solid(argb: u32) -> u32 {
    argb | 0xff00_0000
}
/// The context menu's look (Apps, Spotlight): 36-DIP rows keyed `key + row` on a sheet keyed
/// `key - 1`; `hover` lights one row with a fill keyed `key - 2`. A row that `opens` another
/// menu wears an arrow.
pub(crate) fn sheet(
    ui: &Ui,
    t: Theme,
    labels: &[&str],
    key: usize,
    hover: Option<usize>,
    opens: impl Fn(usize) -> bool,
) -> Result<Node> {
    let mut parts = vec![];
    if let Some(i) = hover.filter(|i| *i < labels.len()) {
        let fill = rect(194, 36, 10., t.control)?.keyed(key - 2);
        parts.push((4, 4 + i as u32 * 36, hover_fill(fill)))
    }
    for (i, text) in labels.iter().enumerate() {
        let label = ui.label(text, 14., 500, 171, false, t.ink)?;
        let mut body = vec![(12, (36 - label.size().1) / 2, label)];
        if opens(i) {
            let more = ui.symbol('\u{e76c}', 9., t.muted)?;
            body.push((174, (36 - more.size().1) / 2, more));
        }
        let row = Node::leaf(194, 36, Paint::Empty)?
            .keyed(key + i)
            .accessible(text, glass_ui::Role::Button)
            .with_children(body)?;
        parts.push((4, 4 + i as u32 * 36, row))
    }
    // Menu: in from 0.92 with a 150 ms fade, out 120 ms to 0.96 (spec).
    Ok(
        rect(202, labels.len() as u32 * 36 + 8, 16., solid(t.sheet))?
            .keyed(key - 1)
            .entering(Appear {
                scale: 0.92,
                ..Appear::ENTER
            })
            .leaving(Appear {
                scale: 0.96,
                ..Appear::EXIT
            })
            .with_children(parts)?,
    )
}
/// Where a menu of `rows` rows opens for `[x, y]`: inside the glass, clear of its rim.
fn menu_place([x, y]: [u32; 2], rows: usize) -> [u32; 2] {
    const ROOM: u32 = 20;
    let tall = rows as u32 * 36 + 8;
    [
        x.clamp(ROOM, W - 202 - ROOM),
        y.clamp(ROOM, H.saturating_sub(tall + ROOM).max(ROOM)),
    ]
}
/// The bar and the white names on it come and go as one.
const BAR: Appear = Appear {
    scale: 1.,
    ..Appear::ENTER
};
/// Where the list starts, and the bar's rounded ends, which the white names leave free.
const LIST: u32 = 120;
const CAP: f32 = 9.;
/// Cuts the white names to the selection bar, wherever its spring has it.
fn follow_bar(host: &glass_ui::Host) -> Result<()> {
    // Only the set in the tree has layers: one that leaves is no longer asked for by its key.
    let Some([bar, foot, names]) = (0..TURNS).map(bar_keys).find(|k| host.layer(k[0]).is_ok())
    else {
        return Ok(());
    };
    let (Ok(names), Ok(bar), Ok(foot)) = (host.layer(names), host.layer(bar), host.layer(foot))
    else {
        return Ok(());
    };
    let c = names.Compositor()?;
    let clip = c.CreateInsetClip()?;
    clip.SetLeftInset(CAP * host.scale())?;
    clip.SetRightInset(CAP * host.scale())?;
    for (inset, follow) in [
        ("TopInset", "bar.Offset.Y - names.Offset.Y"),
        (
            "BottomInset",
            "names.Offset.Y + names.Size.Y - foot.Offset.Y",
        ),
    ] {
        let e = c.CreateExpressionAnimationWithExpression(&follow.into())?;
        e.SetReferenceParameter(&"bar".into(), bar)?;
        e.SetReferenceParameter(&"foot".into(), foot)?;
        e.SetReferenceParameter(&"names".into(), names)?;
        clip.StartAnimation(&inset.into(), &e)?;
    }
    Ok(names.SetClip(&clip)?)
}
/// A row's icon and the same icon on the bar.
fn faces(face: usize) -> impl Iterator<Item = usize> {
    [face, RIDE + face].into_iter()
}
/// Row `row` comes in as the `n`th of the new ones: it rises and fades.
fn come_in(host: &glass_ui::Host, row: usize, n: usize, m: Motion) -> Result<()> {
    for on in [0, RIDE] {
        host.arrive(on + part(row, Part::Body), [0., 7.], m)?;
        host.stagger(on + part(row, Part::Row), n, false, m)?;
    }
    Ok(())
}
fn lift(host: &mut glass_ui::Host, face: usize, on: bool, m: Motion) -> Result<()> {
    for id in faces(face) {
        host.icon_depth(id, on, m)?;
    }
    Ok(())
}
/// Hover fill: in 100 ms, out 200 ms (spec "Hover highlight").
fn hover_fill(n: Node) -> Node {
    n.entering(Appear {
        ms: 100.,
        scale: 1.,
        ..Appear::ENTER
    })
    .leaving(Appear {
        ms: 200.,
        curve: Curve::Out,
        ..Appear::EXIT
    })
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
#[derive(Clone, PartialEq, Eq)]
enum Target {
    Local(shell::Hit),
    App(usize),
    Answer,
    /// A dictionary meaning of this word.
    Define(String),
    /// Open this web address.
    Url(String),
    Web,
    /// Hand the query to FRIDAY.
    Friday,
    /// Start a countdown of this many seconds in the menu bar (V1 Actions).
    Timer(u32),
    /// Notifications quiet and a countdown of this many seconds.
    Focus(u32),
    /// Add this line to Quick Notes.
    Note(String),
    /// Start a stopwatch in the menu bar.
    Stopwatch,
    /// Switch to an open window (`State::windows`).
    Window(usize),
    /// Save a reminder: its text and the due time that was shown.
    Reminder(String, i64),
    Command(Cmd),
    /// Start the file tool that asked (`State::task`).
    Make,
    /// A line to read, with nothing to run.
    Say(usize),
    /// This text as a QR code for the phone.
    Qr(String),
    /// The code that joins this laptop's own Mobile hotspot.
    Hotspot,
    /// Start the screen colour picker.
    Colour,
    /// A date question's answer (`State::dated`).
    Day,
    /// One of the laptop's own switches or sliders, in its row.
    Laptop(spotlight::laptop::Ask),
    /// An option of Glass Settings: its key, its page's name and that page's glyph.
    Setting(&'static str, &'static str, char),
    /// An item of the clipboard history (`State::held`).
    Clip(u64),
}
impl Target {
    /// Rows kept at the end of the list, below late file hits.
    fn tail(&self) -> bool {
        matches!(self, Target::Web | Target::Friday)
    }
    /// Glass Settings' empty glass comes while Spotlight still fades.
    fn opens_glass_settings(&self) -> bool {
        matches!(
            self,
            Target::Local(shell::Hit::Page(_, GLASS_PAGE)) | Target::Setting(..)
        )
    }
    /// Its words are made from the typed text, so they change with every key.
    fn echoes(&self) -> bool {
        !matches!(
            self,
            Target::Local(_)
                | Target::App(_)
                | Target::Window(_)
                | Target::Command(_)
                | Target::Make
                | Target::Say(_)
                | Target::Hotspot
                | Target::Colour
                | Target::Laptop(_)
                | Target::Setting(..)
                | Target::Clip(_)
        )
    }
}
struct Row {
    target: Target,
    title: String,
    note: String,
    stale: bool,
}
impl Row {
    /// A file, folder or settings page as the list shows it.
    fn found(hit: shell::Hit) -> Self {
        let title = match (&hit, hit.name()) {
            // A drive has no name of its own.
            (shell::Hit::Item { path, .. }, name) if name.is_empty() => {
                path.to_string_lossy().into_owned()
            }
            (_, name) => name,
        };
        let note = match &hit {
            shell::Hit::Page(_, GLASS_PAGE) => "Glass Settings".into(),
            shell::Hit::Page(..) => "Windows Settings".into(),
            shell::Hit::Item { folder: true, .. } => "Folder".into(),
            shell::Hit::Item { modified, .. } if *modified > 0 => {
                match (now() - *modified).max(0) / 86400 {
                    0 => "Today".into(),
                    1 => "Yesterday".into(),
                    n => format!("{n}d ago"),
                }
            }
            _ => "File".into(),
        };
        Self {
            title,
            note,
            target: Target::Local(hit),
            stale: false,
        }
    }
    /// How high it stands in the list.
    fn high(&self) -> u32 {
        match self.target {
            Target::Day => 64,
            _ => ROW - 1,
        }
    }
    fn group(&self) -> &'static str {
        match self.target {
            Target::Local(shell::Hit::Page(..)) => "Settings",
            Target::Local(_) => "Files",
            Target::App(_) => "Apps",
            Target::Answer
            | Target::Define(_)
            | Target::Timer(_)
            | Target::Focus(_)
            | Target::Note(_)
            | Target::Stopwatch
            | Target::Qr(_)
            | Target::Hotspot
            | Target::Colour
            | Target::Day
            | Target::Reminder(..) => "Answer",
            Target::Window(_) => "Open windows",
            Target::Url(_) | Target::Web | Target::Friday => "More",
            Target::Command(_) => "Commands",
            Target::Make | Target::Say(_) => FILE_TOOLS,
            Target::Laptop(_) => "Laptop",
            Target::Setting(..) => "Glass settings",
            Target::Clip(_) => "Clipboard",
        }
    }
    fn icon(&self) -> char {
        match self.target {
            Target::Laptop(ask) => laptop::sign(ask),
            Target::Setting(.., icon) => icon,
            Target::Clip(_) => '\u{e77f}',
            Target::Local(shell::Hit::Page(_, "devmgmt.msc")) => '\u{e772}',
            Target::Local(shell::Hit::Page(_, "diskmgmt.msc")) => '\u{eda2}',
            Target::Local(shell::Hit::Page(..)) => '\u{e713}',
            Target::Local(shell::Hit::Item { folder: true, .. }) => '\u{e8b7}',
            Target::Local(_) => '\u{e8a5}',
            Target::App(_) => '\u{e71d}',
            Target::Answer => '\u{e8ef}',
            Target::Define(_) => '\u{e82d}',
            Target::Url(_) => '\u{e71b}',
            Target::Web => '\u{e774}',
            Target::Friday => '\u{e99a}',
            Target::Timer(_) => '\u{e823}',
            Target::Focus(_) => '\u{e708}',
            Target::Note(_) => '\u{e70b}',
            Target::Stopwatch => '\u{e916}',
            Target::Window(_) => '\u{e71d}',
            Target::Reminder(..) => '\u{ea8f}',
            Target::Make => '\u{e8b9}',
            Target::Say(_) => '\u{e946}',
            Target::Qr(_) | Target::Hotspot => '\u{ed14}',
            Target::Colour => '\u{ef3c}',
            Target::Day => '\u{e787}',
            Target::Command(c) => COMMANDS
                .iter()
                .find(|x| x.0 == c)
                .map_or('\u{e756}', |x| x.2),
        }
    }
}
/// The number of a date's answer on its way up; it starts from the one that stood there.
struct Count {
    from: i64,
    to: i64,
    shown: i64,
    /// Its first frame; None before that.
    at: Option<std::time::Instant>,
}
impl Count {
    /// Up to `to`, from the number on screen; the same one counts on.
    fn new(to: i64, was: Option<Self>, still: bool) -> Self {
        match was {
            Some(was) if was.to == to => was,
            was => {
                let from = was.map_or(0, |c| c.shown);
                Self {
                    from,
                    to,
                    shown: if still { to } else { from },
                    at: None,
                }
            }
        }
    }
    /// The number for now. True: another one than on screen.
    fn step(&mut self, still: bool) -> bool {
        let now = std::time::Instant::now();
        let gone = (now - *self.at.get_or_insert(now)).as_secs_f32() * 1000.;
        let n = match still || gone >= COUNTS {
            true => self.to,
            false => {
                let way = (self.to - self.from) as f32 * Curve::Out.at(gone / COUNTS);
                self.from + way.round() as i64
            }
        };
        std::mem::replace(&mut self.shown, n) != n
    }
}
/// The card that turned over: whose code it shows, until when.
struct Card {
    target: Target,
    code: Node,
    until: std::time::Instant,
    /// Its turn has been set off.
    turned: bool,
    /// On its way back to its front: closed, but still drawn until that turn has ended.
    closing: bool,
    back: Option<glass_ui::Done>,
}
impl Card {
    fn new(target: Target, code: &phone_qr::Code) -> Result<Self> {
        // Two pixels per DIP: sharp at this screen's 200 %.
        let px = CODE * 2;
        let code = Node::leaf(
            CODE,
            CODE,
            Paint::Image {
                width: px,
                height: px,
                bgra: code.picture(px).into(),
            },
        )?;
        Ok(Self {
            target,
            code,
            until: std::time::Instant::now() + CARD_LIFE,
            turned: false,
            closing: false,
            back: None,
        })
    }
}
/// The small Earth of the answer in view, and its picture as it stands now.
struct Earth {
    globe: Globe,
    canvas: Canvas,
    still: Arc<[u8]>,
    side: u32,
    /// The last frame of a turn; None at rest.
    at: Option<std::time::Instant>,
}
impl Earth {
    fn new(globe: Globe, scale: f32) -> Self {
        let side = (EARTH_SIDE as f32 * scale).round() as u32;
        let canvas = Canvas::new(side);
        let still = canvas.paint(&globe).into();
        Self {
            globe,
            canvas,
            still,
            side,
            at: None,
        }
    }
    /// One frame of `dt` seconds; false at rest.
    fn turn(&mut self, dt: f32) -> bool {
        let turned = self.globe.step(dt);
        if turned {
            self.still = self.canvas.paint(&self.globe).into();
        }
        turned
    }
    fn picture(&self) -> Result<Node> {
        let picture = Paint::Image {
            width: self.side,
            height: self.side,
            bgra: self.still.clone(),
        };
        Ok(Node::leaf(EARTH_SIDE, EARTH_SIDE, picture)?
            .keyed(EARTH)
            .accessible("Globe, drag to turn", glass_ui::Role::Button)
            .entering(Appear {
                ms: 240.,
                scale: 0.86,
                ..Appear::ENTER
            })
            .leaving(QUICK))
    }
}
/// The hotspot's worker: whether it runs, or its finished code.
enum Reply {
    On(bool),
    Code(Option<phone_qr::Code>),
}
/// Asks on a thread of its own (the file worker drops what a newer question overtakes).
fn ask_hotspot(code: bool) -> mpsc::Receiver<Reply> {
    let (tx, rx) = mpsc::channel();
    let wake = preview::wake();
    std::thread::spawn(move || {
        let com = glass_sys::status::Worker::new();
        let _ = tx.send(match code {
            true => Reply::Code(com.ok().and_then(|_com| phone_qr::hotspot_code())),
            false => Reply::On(com.is_ok_and(|_com| phone_qr::hotspot_on())),
        });
        wake();
    });
    rx
}
/// Text, size bits, weight, max width, colour.
type LabelKey = (String, u32, i32, u32, u32);
#[derive(Default)]
struct State {
    index: Arc<Index>,
    rates: spotlight::Rates,
    usage: Vec<u32>,
    query: String,
    caret: usize,
    marked: String,
    selected: bool,
    chip: usize,
    pick: usize,
    /// The chip (10 + n) or action row (30 + n) under the pointer: its hover fill.
    hover: Option<usize>,
    /// Where the pointer was last seen on the glass (`moved`).
    pointer: Option<[f32; 2]>,
    rows: Vec<Row>,
    web: bool,
    /// The "Ask FRIDAY" row (setting `spotlight_friday`, FRIDAY installed).
    friday: bool,
    /// "Open windows" rows (setting `spotlight_windows`).
    windows_on: bool,
    /// The "remind …" row (setting `spotlight_reminders`).
    reminders_on: bool,
    /// The "note …" row (setting `spotlight_note`).
    note_on: bool,
    /// Grab is installed.
    grab: bool,
    /// Windows and Glass Settings pages (setting `spotlight_winsettings`).
    pages_on: bool,
    /// File tools (setting `file_tools`).
    tools_on: bool,
    task: Option<Task>,
    /// Where the last menu stood: the tools open in the same place.
    menu_at: Option<[u32; 2]>,
    /// The open windows, read once per opening and dropped on park. Titles are private.
    windows: Vec<Open>,
    /// Pinned apps by `token`, newest first, at most 3 (V1 `spotlight_favorites`).
    favorites: Vec<u64>,
    /// Looked-up meanings by word; None: the dictionary had none (or was offline).
    defined: std::collections::HashMap<String, Option<(String, String)>>,
    look: bool,
    picture: Option<glass_sys::pilot_data::Image>,
    navigated: bool,
    /// When an arrow key last moved the pick, and whether that step came right after another.
    stepped: Option<std::time::Instant>,
    rapid: bool,
    /// That step's own picture is still to come (`pace`).
    jump: bool,
    bytes: Option<u64>,
    indexing: bool,
    paused: bool,
    currency: String,
    hour24: bool,
    revision: u64,
    /// The revision whose file search came back; Enter on the web row waits for it (V1 L122).
    settled: u64,
    /// App logos by `token`, kept across openings; None = asked for, or the app has none.
    icons: std::collections::HashMap<u64, Option<glass_sys::pilot_data::Image>>,
    /// Row texts already laid out: a keystroke re-lays out only the field and new rows,
    /// even after the Ui's shared label cache was cleared.
    labels: std::cell::RefCell<std::collections::HashMap<LabelKey, Node>>,
    menu: Option<Menu>,
    /// The first row in view (the list scrolls a row at a time).
    top: usize,
    /// The rows as they stood when a late result last moved them, and when that was.
    late: Option<(std::time::Instant, Vec<Target>)>,
    /// Wheel movement not yet a whole notch (touchpads send small steps).
    roll: i32,
    card: Option<Card>,
    /// Whether the Mobile hotspot runs (None: not known yet), and what its worker still owes.
    hotspot: Option<bool>,
    asked: Option<mpsc::Receiver<Reply>>,
    /// The last colours picked, newest first (setting `spotlight_colors`).
    colours: Vec<u32>,
    /// Once Spotlight has closed, the colour picker starts.
    picker: bool,
    /// Once Spotlight has closed, the cleaning mode starts.
    clean: bool,
    /// No other window lay under the glass when it opened.
    plain: bool,
    /// Kept while Spotlight is open, so the next city turns on from the last one.
    earth: Option<Earth>,
    /// The window's pixels per DIP, and whether things stand still (Reduce motion, no animations).
    scale: f32,
    still: bool,
    /// The answer to the date question in the field, and its number while it counts up.
    dated: Option<glass_sys::dates::Dated>,
    count: Option<Count>,
    /// Windows' region writes the month first.
    month_first: bool,
    /// The folders walked into, the open one last, and its content still to come.
    walk: Vec<Walk>,
    reading: Option<mpsc::Receiver<walk::Listing>>,
    /// Where the last key goes, for the loop to slide there, and that slide.
    way: Option<Way>,
    slide: Option<Slide>,
    /// When the rows before that slide were let go.
    left: Option<std::time::Instant>,
    /// The tree that lets them go: none of the new ones yet.
    bare: bool,
    /// When an arrow or Backspace last came (a held key goes nowhere).
    keyed: Option<std::time::Instant>,
    /// A real opening: it may start workers, write settings and read the clipboard history.
    live: bool,
    /// Laptop rows (setting `spotlight_laptop`) and the worker behind them.
    laptop_on: bool,
    desk: laptop::Desk,
    /// The Answer row's two units, for the card with the slider; and a drag on it.
    conversion: Option<spotlight::Conversion>,
    sliding: bool,
    /// A laptop slider is under the hand: nothing eases behind it.
    dragging: bool,
    /// The laptop switch that just flipped, whose knob stretches once.
    flipped: Option<usize>,
    /// Options of Glass Settings are looked for (setting `spotlight_winsettings`).
    options: bool,
    /// Clipboard history (setting `spotlight_clips`): whether "clip" rows show, their items,
    /// "Clear all" asked once, the worker's put, and the paste that follows the close.
    clips_on: bool,
    clipping: bool,
    held: Vec<clips::Item>,
    armed: bool,
    pasting: Option<(mpsc::Receiver<bool>, bool)>,
    paste: bool,
    /// The window in front when Spotlight opened: a paste goes there and nowhere else.
    front: isize,
    /// Quick Look's text, and what is lifted out of its picture.
    reader: Option<dock::text::Reader>,
    lift: dock::lift::Lift,
    /// Which keys the bar has (`bar_keys`).
    bar: usize,
    /// Whether the pick was on a row at the end, and whether only such rows were there.
    stood: (bool, bool),
    /// Once Spotlight has closed, the text lens starts.
    lens: bool,
    /// As Spotlight closes, the picker for a pinned piece starts.
    pin: bool,
}
impl State {
    /// Only the Web row, because a game holds back the app list.
    fn paused(&self) -> bool {
        self.paused
            && !self.inside()
            && self.chip <= 1
            && self.rows.iter().all(|r| r.target == Target::Web)
    }
    /// The rows on screen learn which way they leave and go; the next tree brings the others.
    fn turn_page(
        &mut self,
        way: Way,
        ui: &Ui,
        host: &mut glass_ui::Host,
        t: &Theme,
        m: Motion,
    ) -> Result<()> {
        self.slide = Some(Slide::Leave(way));
        host.animate_tree(draw(ui, self, t)?.tree, m)?;
        // (or the whole column of white names shows while it fades)
        follow_bar(host)?;
        self.walk_on(way);
        self.slide = Some(Slide::Come(way));
        self.bare = true;
        let tree = draw(ui, self, t);
        self.bare = false;
        host.animate_tree(tree?.tree, m)?;
        self.left = Some(std::time::Instant::now());
        follow_bar(host)
    }
    /// How rows leave: into a folder or back they slide away, but fade as fast as any row that
    /// another one replaces.
    fn goes(&self) -> Appear {
        let a = Slide::leaving(self.slide);
        match self.slide {
            Some(Slide::Leave(_)) => Appear {
                ms: GOING,
                curve: Curve::Out,
                ..a
            },
            _ => a,
        }
    }
    /// The picked row slides only a little: the bar stands still under it, and its dark copy is
    /// not cut to the bar.
    fn comes_at(&self, i: usize) -> Appear {
        let mut a = self.comes();
        if i == self.pick && matches!(self.slide, Some(Slide::Come(_))) {
            a.offset[0] = a.offset[0].clamp(-10., 10.);
        }
        a
    }
    /// How rows come: once the ones before are gone. They come in a later tree (a folder has to
    /// be read first), so the engine does not hold them back by itself.
    fn comes(&self) -> Appear {
        let since = |at: std::time::Instant| at.elapsed().as_secs_f32() * 1000.;
        Appear {
            delay: (self.left).map_or(0., |at| (GOING * 0.75 - since(at)).max(0.)),
            ..Slide::entering(self.slide)
        }
    }
    /// The heading row `i` stands under.
    fn group(&self, i: usize) -> &'static str {
        if self.task.is_some() {
            return FILE_TOOLS;
        }
        if self.inside() {
            return "Newest first";
        }
        if self.query.is_empty() {
            return "Favorites";
        }
        if i >= self.body() {
            return "More";
        }
        if i == 0 {
            return "Top hit";
        }
        let row = &self.rows[i];
        if let (Target::App(first), Target::App(next)) = (&self.rows[0].target, &row.target) {
            let apps = self.index.apps();
            if apps.get(*first).zip(apps.get(*next)).is_some_and(|(a, b)| {
                !a.identity().0.is_empty() && a.identity().0 == b.identity().0
            }) {
                return "Related shortcuts";
            }
        }
        row.group()
    }
    /// Where the rows kept at the end begin (the number of rows if there are none). They stand at
    /// the bottom from the first letter on, so a late file fills free space and moves nothing.
    fn body(&self) -> usize {
        let files_may_come = self.chip == 0 && self.task.is_none() && !self.query.trim().is_empty();
        (self.rows.iter())
            .position(|r| files_may_come && !self.paused() && r.target.tail())
            .unwrap_or(self.rows.len())
    }
    /// Where the rows kept at the end are drawn; the others stop above it.
    fn floor(&self) -> u32 {
        match (self.rows.len() - self.body()) as u32 {
            0 => BOTTOM,
            n => BOTTOM - HEADING - n * ROW,
        }
    }
    /// The number row `i` is keyed by, and back: a row at the end keeps its own at any place.
    fn slot(&self, i: usize) -> usize {
        i.checked_sub(self.body()).map_or(i, |n| PINNED + n)
    }
    fn unslot(&self, slot: usize) -> usize {
        if self.inside() {
            // (a long folder has rows past `PINNED`, and none at the end)
            return slot;
        }
        slot.checked_sub(PINNED).map_or(slot, |n| self.body() + n)
    }
    /// One past the last row that fits above the kept ones when row `top` is first.
    fn end(&self, top: usize) -> usize {
        let (body, floor) = (self.body(), self.floor());
        let mut y = if self.paused() { 190 } else { LIST };
        let mut last = "";
        for i in top..body {
            let group = self.group(i);
            if group != last {
                y += HEADING;
                last = group;
            }
            let high = self.rows[i].high();
            if y + high > floor {
                return i;
            }
            y += high + 1;
        }
        body
    }
    /// The rows in view: from the first one on, and those kept at the end.
    fn seen(&self) -> impl Iterator<Item = usize> + use<> {
        (self.top..self.end(self.top)).chain(self.body()..self.rows.len())
    }
    /// Whether the pick is on a row at the end, and whether only such rows are there.
    fn stands(&self) -> (bool, bool) {
        let body = self.body();
        (
            self.pick >= body && self.pick < self.rows.len(),
            body == 0 && !self.rows.is_empty(),
        )
    }
    /// After the rows changed: whether the bar fades over to the pick instead of gliding there.
    fn stand_bar(&mut self) {
        let now = self.stands();
        let was = std::mem::replace(&mut self.stood, now);
        if was.0 != now.0 && was.1 != now.1 {
            self.bar = (self.bar + 1) % TURNS;
        }
    }
    /// Scrolls just far enough that the picked row is in view, with no empty end.
    fn follow(&mut self) {
        let n = self.body();
        self.top = self.top.min(self.pick).min(n.saturating_sub(1));
        while self.pick < n && self.top < self.pick && self.pick >= self.end(self.top) {
            self.top += 1;
        }
        while self.top > 0 && self.end(self.top - 1) == n {
            self.top -= 1;
        }
    }
    /// A wheel step scrolls the list; the pick stays in view. True when the rows moved.
    fn wheel(&mut self, delta: i16) -> bool {
        self.roll += i32::from(delta);
        let notches = self.roll / 120;
        self.roll %= 120;
        let was = self.top;
        for _ in 0..notches.unsigned_abs() {
            if notches > 0 {
                self.top = self.top.saturating_sub(1);
            } else if self.end(self.top) < self.body() {
                self.top += 1;
            }
        }
        if was == self.top {
            return false;
        }
        if self.pick < self.body() {
            self.pick = self.pick.clamp(self.top, self.end(self.top) - 1);
        }
        self.navigated = true;
        true
    }
    fn label(
        &self,
        ui: &Ui,
        text: &str,
        size: f32,
        weight: i32,
        max: u32,
        argb: u32,
    ) -> Result<Node> {
        let key = (text.to_owned(), size.to_bits(), weight, max, argb);
        if let Some(node) = self.labels.borrow().get(&key) {
            return Ok(node.clone());
        }
        let node = ui.label(text, size, weight, max, false, argb)?;
        let mut labels = self.labels.borrow_mut();
        if labels.len() >= 512 {
            labels.clear()
        }
        labels.insert(key, node.clone());
        Ok(node)
    }
    /// The app whose logo a row shows (an open window: the app it belongs to), by `token`.
    fn row_app(&self, row: &Row) -> Option<(u64, Launch)> {
        let apps = self.index.apps();
        let known = |a: &glass_sys::catalog::App| (token(a), a.launch.clone());
        match row.target {
            Target::App(i) => apps.get(i).map(known),
            Target::Window(i) => {
                let w = &self.windows.get(i)?.app;
                let id = w.aumid.as_deref().filter(|id| !id.is_empty());
                let same = |a: &&glass_sys::catalog::App| matches!((&a.launch, id), (Launch::AppId(a), Some(id)) if a.eq_ignore_ascii_case(id));
                let exe = |a: &&glass_sys::catalog::App| {
                    !w.path.is_empty() && a.identity().0.eq_ignore_ascii_case(&w.path)
                };
                if let Some(a) = (apps.iter().find(same)).or_else(|| apps.iter().find(exe)) {
                    return Some(known(a));
                }
                if w.path.is_empty() {
                    let id = id?;
                    return Some((token_of(id, ""), Launch::AppId(id.into())));
                }
                let key = token_of(&w.path.to_lowercase(), "");
                Some((key, Launch::File((&w.path).into())))
            }
            _ => None,
        }
    }
    fn app_icon(&self, row: &Row) -> Option<&glass_sys::pilot_data::Image> {
        self.icons.get(&self.row_app(row)?.0)?.as_ref()
    }
    /// What a row is. Another one at its place comes as a whole; the same one (a logo that
    /// loaded, a web row while you type) stays, and only its words follow the typing.
    fn who(&self, row: &Row) -> String {
        match row.target.echoes() {
            true => self.face(row),
            false => format!("{}\0{}", self.face(row), row.title),
        }
    }
    /// The city whose time a row tells: its note starts with it.
    fn city<'a>(&self, row: &'a Row) -> Option<&'a str> {
        (row.target == Target::Answer && spotlight::city_place(&self.query).is_some())
            .then(|| row.note.split(" · ").next())?
    }
    /// A row's words in the list.
    fn words(&self, row: &Row) -> String {
        match self.city(row) {
            Some(city) => format!("{} in {city}", row.title),
            None => row.title.clone(),
        }
    }
    /// The sign of a row without a picture: a clock for a city's time.
    fn sign(&self, row: &Row) -> char {
        if let Target::Clip(id) = row.target {
            return self.clip_sign(id);
        }
        self.city(row).map_or(row.icon(), |_| '\u{e823}')
    }
    /// What a row's picture stands for.
    fn face(&self, row: &Row) -> String {
        match &row.target {
            Target::Local(shell::Hit::Item { path, .. }) => path.to_string_lossy().into_owned(),
            Target::Local(shell::Hit::Page(name, uri)) => format!("{name}{uri}"),
            _ => match self.row_app(row) {
                Some((id, _)) => id.to_string(),
                None => self.sign(row).to_string(),
            },
        }
    }
    /// The visible app and window rows whose logo was never asked for; marks them asked. What
    /// Launchpad already read is taken from its store at once: no sign stands in for it.
    fn wanted_icons(&mut self) -> Vec<(u64, Launch)> {
        let ids: Vec<_> = self.rows.iter().filter_map(|r| self.row_app(r)).collect();
        if self.icons.len() > 256 {
            self.icons.retain(|id, _| ids.iter().any(|v| v.0 == *id))
        }
        let mut wanted = vec![];
        for (id, launch) in ids {
            if let std::collections::hash_map::Entry::Vacant(slot) = self.icons.entry(id) {
                let app = self.index.apps().iter().find(|a| token(a) == id);
                let kept = app.and_then(crate::apps::icon);
                if slot.insert(kept).is_none() {
                    wanted.push((id, launch))
                }
            }
        }
        wanted
    }
    fn answer_row(&self) -> Option<Row> {
        if self.chip != 0
            || self.inside()
            || self.query.trim().is_empty()
            || (self.reminders_on && reminders::command(&self.query).is_some())
            || self.note_text().is_some()
        {
            return None;
        }
        let a = self.answer_to(self.query.trim())?;
        Some(Row {
            target: Target::Answer,
            title: a.value,
            note: a.note,
            stale: a.stale,
        })
    }
    /// "days until 14 March".
    fn day_row(&self) -> Option<(Row, glass_sys::dates::Dated)> {
        use glass_sys::dates;
        if self.chip != 0 || self.note_text().is_some() {
            return None;
        }
        let ask = |q: &str| dates::answer(q, dates::today(), self.month_first);
        // "14 marc" is "14 march" on its way: the answer to "14 mar" stays.
        let dated = ask(&self.query).or_else(|| ask(&spotlight::finish_day_name(&self.query)?))?;
        let row = Row {
            target: Target::Day,
            title: dated.text(),
            note: dated.tail.clone(),
            stale: false,
        };
        Some((row, dated))
    }
    /// The number's next frame: Some while it counts, true when it changed.
    fn count_up(&mut self) -> Option<bool> {
        let still = self.still;
        let count = self.count.as_mut().filter(|c| c.shown != c.to)?;
        Some(count.step(still))
    }
    /// The number on screen, wherever it stands.
    fn show_count(&self, ui: &Ui, host: &mut glass_ui::Host, t: &Theme) -> Result<()> {
        for (key, size, argb) in [
            (NUMBER, 23., t.ink),
            (RIDE + NUMBER, 23., 0xffffffff),
            (NUMBER + 1, 30., t.ink),
        ] {
            if host.layer(key).is_ok()
                && let Some(n) = self.number(ui, size, argb)?
            {
                // (one on its way out is no longer in the tree)
                let _ = host.replace(key, n);
            }
        }
        Ok(())
    }
    /// The number as it stands now, as wide as it will be.
    fn number(&self, ui: &Ui, size: f32, argb: u32) -> Result<Option<Node>> {
        let Some(count) = &self.count else {
            return Ok(None);
        };
        let text = |n| ui.label(&glass_sys::dates::grouped(n), size, 600, 200, true, argb);
        let (end, now) = (text(count.to)?, text(count.shown)?);
        // (coming down from a longer one)
        let wide = end.size().0.max(now.size().0);
        Ok(Some(now.fixed_width(wide, Align::End)?))
    }
    fn answer_to(&self, q: &str) -> Option<spotlight::Answer> {
        spotlight::regional_answer(
            q,
            now(),
            &self.rates,
            glass_sys::agenda::city_offset,
            self.hour24,
            &self.currency,
        )
    }
    fn refresh_rates(&mut self, rates: spotlight::Rates) -> bool {
        self.rates = rates;
        let Some(mut answer) = self.answer_row() else {
            return false;
        };
        self.conversion_row(&mut answer);
        if let Some(old) = self.rows.iter_mut().find(|r| r.target == Target::Answer) {
            if old.title == answer.title && old.note == answer.note && old.stale == answer.stale {
                return false;
            }
            *old = answer;
        } else if !self.look && !self.navigated && self.menu.is_none() {
            // A newly supported currency, before any user navigation.
            self.update();
        } else {
            return false;
        }
        true
    }
    // A warm Spotlight can outlive both a preference change and an
    // installation. Recheck before any new query, including after prewarm.
    fn refresh_providers(&mut self, prefs: &str, installed: bool) {
        let enabled = |name| !matches!(get(prefs, name), Some("0" | "false" | "off"));
        self.web = enabled("spotlight_web");
        self.friday = installed && enabled("spotlight_friday");
        self.windows_on = enabled("spotlight_windows");
        self.reminders_on = enabled("spotlight_reminders");
        self.note_on = enabled("spotlight_note");
        self.pages_on = enabled("spotlight_winsettings");
        self.laptop_on = enabled("spotlight_laptop");
        // Off unless the owner switched it on.
        self.clips_on = matches!(get(prefs, "spotlight_clips"), Some("1" | "true" | "on"));
        self.options = self.live;
        self.tools_on = enabled("file_tools");
        self.colours = cards::colours(get(prefs, "spotlight_colors").unwrap_or_default());
        // Do not cache a failed dictionary connection for the shell lifetime.
        self.defined.retain(|_, meaning| meaning.is_some());
    }
    /// Saves the picked reminder row; on failure the row says so and Spotlight stays open.
    fn save_reminder(&mut self, dir: Option<&std::path::Path>) -> bool {
        let Some(row) = self.rows.get_mut(self.pick) else {
            return false;
        };
        let Target::Reminder(ref text, due) = row.target else {
            return false;
        };
        let saved = dir.is_some_and(|d| reminders::add(d, text, due).is_ok());
        if !saved {
            row.note = "Not saved".into();
            row.stale = true;
        }
        saved
    }
    /// "note …": the row that saves it.
    fn note_text(&self) -> Option<picks::Pick> {
        picks::note(&self.query).filter(|_| self.note_on && self.chip == 0)
    }
    /// Saves the picked note row; on failure the row says so and Spotlight stays open.
    fn save_note(&mut self, file: Option<&std::path::Path>) -> bool {
        let Some(row) = self.rows.get_mut(self.pick) else {
            return false;
        };
        let Target::Note(ref text) = row.target else {
            return false;
        };
        let saved = file.is_some_and(|f| glass_core::notes::save(f, text).is_ok());
        if !saved {
            row.note = "Not saved".into();
            row.stale = true;
        }
        saved
    }
    /// The settings pages for the query, best first, and whether the first may be the top hit:
    /// no app's name fits as well (another program's tool gives way when it does), and whole
    /// words were typed (three letters or more) or the app on top only has it inside a word or in
    /// its file's name.
    fn pages(&self) -> (Vec<shell::Hit>, bool) {
        if !self.pages_on || !matches!(self.chip, 0 | 4) || self.typed_path().is_some() {
            return (vec![], false);
        }
        let q = self.query.trim();
        let mut found = picks::settings(q);
        // Next to an app that fits, a guess at a mistyped word is only noise.
        // (or next to an option of Glass Settings)
        let fits = |r: &Row| matches!(r.target, Target::App(_) | Target::Setting(..));
        if self.chip == 0 && self.rows.iter().any(fits) {
            found.retain(|p| !p.guess);
        }
        let term = q.to_lowercase();
        let name = |p: &picks::Pick| match p.action {
            picks::Action::Page(name, _) | picks::Action::GlassPage(name) => name,
            _ => "",
        };
        // Or the app on top has the letters only inside a word, or not in its name at all, and
        // the page starts one.
        let starts = |name: &str| holds(name, &term) >= Holds::Word;
        let weak = || {
            (self.rows.first())
                .is_some_and(|r| matches!(r.target, Target::App(_)) && !starts(&r.title))
        };
        let lead = !term.is_empty()
            && found.first().is_some_and(|p| {
                p.exact && q.chars().count() >= 3 || !p.guess && starts(name(p)) && weak()
            })
            && !(self.index.apps().iter()).any(|a| {
                let page = found.first().map_or(Holds::No, |p| holds(name(p), &term));
                holds(&a.name, &term) >= page.max(Holds::Word) && !crate::apps::tool(a, "")
            });
        let hits = found.into_iter().filter_map(|p| match p.action {
            picks::Action::Page(name, uri) => Some(shell::Hit::Page(name, uri)),
            picks::Action::GlassPage(name) => Some(shell::Hit::Page(name, GLASS_PAGE)),
            _ => None,
        });
        (hits.collect(), lead)
    }
    /// Whether this opening reads the window list: a real one, never the pre-warm or a preview.
    fn wants_windows(&self, shown: bool, fixture: bool) -> bool {
        shown && !fixture && self.windows_on
    }
    /// Whether a hover needs a new frame.
    /// Late results can land on a hover event, so a `dirty` frame is drawn even when the
    /// hover itself changed nothing: rows on screen must be the rows a click runs.
    fn hovered(&mut self, h: Option<usize>, at: [f32; 2], dirty: bool) -> bool {
        let moved = self.moved(h.map(|_| at));
        if let Some(menu) = self.menu.as_mut() {
            let h = h
                .filter(|id| (MENU..MENU + menu.names.len()).contains(id))
                .map(|id| id - MENU);
            let changed = h != menu.hover;
            menu.hover = h;
            // The pointer is the menu's now: the row that opened it is not lit behind it.
            return self.hover.take().is_some() || changed || dirty;
        }
        match h {
            Some(id)
                if moved
                    && (TOP..NOTE).contains(&id)
                    && self.task.is_none()
                    && self.pick != self.unslot(id - TOP) =>
            {
                self.pick = self.unslot(id - TOP);
                self.hover = None;
                true
            }
            _ => {
                let lit = h.filter(|id| {
                    matches!(id, 10..16 | 30..40) || *id == CRUMB || COLOURS.contains(id)
                });
                let changed = lit != self.hover;
                self.hover = lit;
                changed || dirty
            }
        }
    }
    /// Whether the pointer really went somewhere. Rows that slide under a resting pointer send
    /// a mouse move too, from the place it was; the first one seen may be such a move.
    fn moved(&mut self, at: Option<[f32; 2]>) -> bool {
        let was = std::mem::replace(&mut self.pointer, at);
        was.is_some() && at.is_some() && was != at
    }
    /// Parked: nothing from this opening stays, above all no window title.
    fn park(&mut self) {
        self.pointer = None;
        self.labels.get_mut().clear();
        self.picture = None;
        // Nothing copied, read or lifted stays behind.
        self.held.clear();
        (self.clipping, self.pasting, self.paste) = (false, None, false);
        (self.reader, self.lift) = (None, Default::default());
        self.desk.forget();
        self.windows.clear();
        (self.task, self.menu_at) = (None, None);
        self.leave_folders();
        self.reset_query();
        self.hover = None;
        self.menu = None;
        self.marked.clear();
        self.earth = None;
        (self.dated, self.count, self.slide) = (None, None, None);
        let keep: Vec<_> = self
            .rows
            .iter()
            .filter_map(|row| match row.target {
                Target::App(i) => self.index.apps().get(i).map(token),
                _ => None,
            })
            .collect();
        self.icons.retain(|id, _| keep.contains(id));
    }
    fn reset_query(&mut self) {
        self.roll = 0;
        self.chip = 0;
        self.selected = true;
        self.edit("");
    }
    fn update(&mut self) {
        self.navigated = false;
        self.look = false;
        self.late = None;
        self.picture = None;
        (self.conversion, self.sliding, self.armed) = (None, false, false);
        (self.card, self.hotspot, self.asked) = (None, None, None);
        self.revision = self.revision.wrapping_add(1);
        self.pick = 0;
        self.top = 0;
        let old = std::mem::take(&mut self.rows);
        self.dated = None;
        let count = self.count.take();
        if self.chip == 0 && self.task.is_none() && !self.inside() {
            self.look_at_city();
        }
        if self.clip_mode() {
            self.clip_rows();
            return;
        }
        let q = self.query.trim();
        if let Some(task) = &self.task {
            self.rows = task.rows(q);
            return;
        }
        if self.inside() {
            self.rows = self.folder_rows();
            // Space looks at the first file at once; in a name it is a letter.
            self.navigated = q.is_empty();
            return;
        }
        if q.is_empty() {
            // An empty field lists the favourites (V1).
            for (i, app) in self.index.apps().iter().enumerate() {
                if self.chip <= 1 && self.favorites.contains(&token(app)) {
                    self.rows.push(Row {
                        target: Target::App(i),
                        title: app.name.clone(),
                        note: "Application".into(),
                        stale: false,
                    })
                }
            }
            let rank = |r: &Row| match r.target {
                Target::App(i) => {
                    let t = token(&self.index.apps()[i]);
                    self.favorites.iter().position(|f| *f == t)
                }
                _ => None,
            };
            self.rows.sort_by_key(rank);
            return;
        }
        if let Some(path) = self.typed_path() {
            // Only what lies there, asked at once: no web search stands above your own file.
            self.rows = old;
            (self.rows).retain(|r| {
                matches!(&r.target, Target::Local(shell::Hit::Item { path: p, folder, .. })
                    if *p == path && (self.chip == 0 || self.chip == if *folder { 3 } else { 2 }))
            });
            return;
        }
        if self.chip == 0
            && self.reminders_on
            && let Some(rest) = reminders::command(q)
        {
            let now = reminders::Local::now();
            let (text, due) = reminders::parse(rest, now);
            // A time alone has nothing to save, and the store takes 512 characters.
            let bare = ["at", "in", "tomorrow"]
                .iter()
                .any(|w| text.eq_ignore_ascii_case(w))
                // "in 5 min", "at 5": nothing left once a word stands in front of the time.
                || reminders::parse(&format!("x {text}"), now).0 == "x";
            if !bare && text.chars().count() <= 512 {
                self.rows.push(Row {
                    title: format!("Add reminder: {text}"),
                    note: reminders::when(due, now, self.hour24),
                    target: Target::Reminder(text, due),
                    stale: false,
                })
            }
        }
        if let Some(picks::Pick {
            title,
            note,
            action: picks::Action::Note(text),
            ..
        }) = self.note_text()
        {
            self.rows.push(Row {
                target: Target::Note(text),
                title,
                note,
                stale: false,
            })
        }
        if let Some(mut answer) = self.answer_row() {
            self.conversion = spotlight::conversion(q, &self.currency, &self.rates);
            if let Some(c) = &self.conversion {
                answer.title = c.title();
            }
            self.rows.push(answer);
        } else if let Some((row, dated)) = self.day_row() {
            self.rows.push(row);
            self.count = dated.count.map(|to| Count::new(to, count, self.still));
            self.dated = Some(dated);
        }
        let card = self.card_row();
        self.rows.extend(card);
        if self.chip == 0 && self.rows.is_empty() {
            let lower = q.trim().to_lowercase();
            if let Some(picks::Pick {
                title,
                note,
                action: picks::Action::Focus(secs),
                ..
            }) = picks::focus(q, glass_sys::live::parse_timer)
            {
                self.rows.push(Row {
                    target: Target::Focus(secs),
                    title,
                    note,
                    stale: false,
                })
            }
            if let Some(secs) = glass_sys::live::parse_timer(q) {
                self.rows.push(Row {
                    target: Target::Timer(secs),
                    title: format!("Start a {}:{:02} timer", secs / 60, secs % 60),
                    note: "Counts down in the menu bar".into(),
                    stale: false,
                })
            } else if lower == "stopwatch" || lower == "sw" {
                self.rows.push(Row {
                    target: Target::Stopwatch,
                    title: "Start a stopwatch".into(),
                    note: "Counts up in the menu bar".into(),
                    stale: false,
                })
            }
        }
        if self.chip == 0
            && self.rows.is_empty()
            && let Some(word) = self.define_word()
            && let Some(Some((meaning, kind))) = self.defined.get(&word)
        {
            self.rows.push(Row {
                title: meaning.clone(),
                note: kind.clone(),
                target: Target::Define(word),
                stale: false,
            })
        }
        if matches!(self.chip, 0 | 5)
            && self.rows.is_empty()
            && let Some(url) = spotlight::as_url(q)
        {
            self.rows.push(Row {
                target: Target::Url(url),
                title: format!("Open {q}"),
                note: "Website".into(),
                stale: false,
            })
        }
        if self.chip <= 1 {
            // All keeps its short list; the Apps chip scrolls through V1's 14.
            let room = if self.chip == 1 {
                14
            } else {
                5 - usize::from(self.friday)
            };
            let mut matches = ranked(&self.index, q, &self.usage);
            // Profiles and launch arguments remain distinct. Group only matches
            // for the exact same executable, preserving rank inside each group.
            if let Some(&lead) = matches.first() {
                let apps = self.index.apps();
                let exe = apps[lead].identity().0;
                if !exe.is_empty() {
                    matches[1..].sort_by_key(|&id| apps[id].identity().0 != exe);
                }
            }
            // Open windows by app name or title, app-name matches first.
            let mut open = vec![];
            if self.chip == 0 && self.windows_on {
                let names: Vec<(&str, &str)> = (self.windows.iter())
                    .map(|w| (w.name.as_str(), w.title.as_str()))
                    .collect();
                open = picks::windows(q, &names);
                // Next to an app that fits, a guess at a mistyped word is only noise.
                open.retain(|p| !p.guess || matches.is_empty());
                open.truncate(if matches.is_empty() { 3 } else { 2 });
            }
            let room = room.saturating_sub(open.len()).max(1);
            for i in matches.into_iter().take(room) {
                self.rows.push(Row {
                    target: Target::App(i),
                    title: self.index.apps()[i].name.clone(),
                    note: "Application".into(),
                    stale: false,
                });
            }
            // Right under the app's own row, so one Down then Enter switches.
            let at = (self.rows.iter())
                .position(|r| matches!(r.target, Target::App(_)))
                .map_or(self.rows.len(), |i| i + 1);
            self.rows.splice(
                at..at,
                open.into_iter().filter_map(|p| match p.action {
                    picks::Action::Window(i) => Some(Row {
                        target: Target::Window(i),
                        title: p.title,
                        note: p.note,
                        stale: false,
                    }),
                    _ => None,
                }),
            );
        }
        if self.chip <= 1 {
            let term = q.to_lowercase();
            let starts = |name: &str| {
                let name = name.to_lowercase();
                name.starts_with(&term) || name.split_whitespace().any(|w| w.starts_with(&term))
            };
            for (cmd, name, _) in COMMANDS {
                let named = if cmd == Cmd::Qr {
                    asks_qr(&term)
                } else {
                    starts(name)
                };
                let asked = cmd.asked_by(&term);
                let named = asked.unwrap_or(named);
                if term.len() < 2 || !named || matches!(cmd, Cmd::Grab | Cmd::Qr) && !self.grab {
                    continue;
                }
                let row = Row {
                    target: Target::Command(cmd),
                    title: name.into(),
                    note: match cmd {
                        Cmd::Clean => "Black screen, keys off. Hold Esc to leave",
                        _ => "Command",
                    }
                    .into(),
                    stale: false,
                };
                // Typed from its first letter, it is the top hit unless an app's name is too.
                let app_too = self.rows.first().is_some_and(|r| {
                    !matches!(r.target, Target::Command(_) | Target::Qr(_))
                        && r.title.to_lowercase().starts_with(&term)
                });
                let first =
                    cmd == Cmd::Qr || asked == Some(true) || name.to_lowercase().starts_with(&term);
                if first && !app_too {
                    self.rows.insert(0, row)
                } else {
                    self.rows.push(row)
                }
            }
        }
        if self.converts().is_some_and(|rest| rest.is_empty()) {
            self.rows.push(Row {
                target: Target::Say(0),
                title: "Type a file name after convert".into(),
                note: "Then pick what to make of it".into(),
                stale: false,
            })
        }
        if self.web && matches!(self.chip, 0 | 5) {
            self.rows.push(Row {
                target: Target::Web,
                title: format!("Search the web for “{q}”"),
                note: "Google".into(),
                stale: false,
            })
        }
        if self.friday && matches!(self.chip, 0 | 5) {
            let short: String = q.chars().take(40).collect();
            let more = if short.len() < q.len() { "…" } else { "" };
            self.rows.push(Row {
                target: Target::Friday,
                title: format!("Ask FRIDAY about “{short}{more}”"),
                note: "Ask her instead of searching".into(),
                stale: false,
            })
        }
        let mut local = self.pages().0;
        let term = self.file_query().to_lowercase();
        for row in old {
            if let Target::Local(hit @ shell::Hit::Item { folder, .. }) = row.target
                && (self.chip == 0 || self.chip == if folder { 3 } else { 2 })
                && row.title.to_lowercase().contains(&term)
            {
                local.push(hit)
            }
        }
        if !local.is_empty() {
            self.place(local, false);
        }
        self.option_rows();
        self.laptop_rows();
    }
    /// Options of Glass Settings that the words name, under the rows and above the web's.
    fn option_rows(&mut self) {
        let q = self.query.trim();
        if !self.options || !self.pages_on || !matches!(self.chip, 0 | 4) || q.chars().count() < 3 {
            return;
        }
        let found = settings_window::find(q, if self.chip == 4 { 14 } else { 3 });
        if self.chip == 0 && !found.is_empty() {
            // An option the words name beats a guess at a mistyped page (as in `pages`).
            let guesses: Vec<&str> = (picks::settings(q).iter())
                .filter_map(|p| match p.action {
                    picks::Action::Page(name, _) | picks::Action::GlassPage(name) if p.guess => {
                        Some(name)
                    }
                    _ => None,
                })
                .collect();
            self.rows.retain(|r| {
                !matches!(r.target, Target::Local(shell::Hit::Page(name, _)) if guesses.contains(&name))
            });
        }
        let listed = |title: &str| {
            self.rows.iter().any(|r| {
                matches!(r.target, Target::Local(shell::Hit::Page(..))) && r.title == title
            })
        };
        let rows: Vec<Row> = found
            .into_iter()
            .filter(|f| !listed(f.title))
            .map(|f| Row {
                target: Target::Setting(f.key, f.page, f.icon),
                title: f.title.into(),
                note: f.page.into(),
                stale: false,
            })
            .collect();
        let at = (self.rows.iter())
            .position(|r| r.target.tail())
            .unwrap_or(self.rows.len());
        self.rows.splice(at..at, rows);
    }
    /// The globe turns to the city whose time is asked for.
    fn look_at_city(&mut self) {
        let Some(place) = spotlight::city_place(&self.query) else {
            return;
        };
        match &mut self.earth {
            Some(earth) => {
                earth.globe.aim(place, now(), self.still);
                earth.still = earth.canvas.paint(&earth.globe).into();
            }
            None => {
                let globe = Globe::new(place, now(), self.still);
                self.earth = Some(Earth::new(globe, self.scale.max(1.)));
            }
        }
    }
    /// The globe, while the picked row is a city's time.
    fn earth(&self) -> Option<&Earth> {
        let row = self.rows.get(self.pick)?;
        (row.target == Target::Answer && spotlight::city_place(&self.query).is_some())
            .then_some(self.earth.as_ref())?
    }
    /// The next frame of the globe in view: its new picture, or None at rest.
    fn turn_earth(&mut self) -> Result<Option<Node>> {
        if self.earth().is_none_or(|e| !e.globe.moving()) {
            if let Some(earth) = &mut self.earth {
                earth.at = None;
            }
            return Ok(None);
        }
        let Some(earth) = &mut self.earth else {
            return Ok(None);
        };
        let now = std::time::Instant::now();
        let dt = (earth.at.replace(now)).map_or(1. / 120., |at| (now - at).as_secs_f32());
        earth.turn(dt);
        earth.picture().map(Some)
    }
    /// "qr ..." and "color": the row of a QR card or of the colour picker.
    fn card_row(&self) -> Option<Row> {
        if self.chip != 0 {
            return None;
        }
        let row = |target, title: String, note: &str| Row {
            target,
            title,
            note: note.into(),
            stale: false,
        };
        match cards::qr(&self.query) {
            Some(cards::Qr::Empty) => Some(row(
                Target::Say(1),
                "Type a link or text after qr".into(),
                "Or qr hotspot",
            )),
            Some(cards::Qr::Hotspot) => Some(row(
                Target::Hotspot,
                "Join this laptop's hotspot".into(),
                "Looking at Mobile hotspot",
            )),
            Some(cards::Qr::Text(text)) => {
                let short: String = text.chars().take(40).collect();
                let more = if short.len() < text.len() { "…" } else { "" };
                let title = format!("QR code for {short}{more}");
                Some(match phone_qr::fits(&text) {
                    true => row(Target::Qr(text), title, "For your phone's camera"),
                    false => Row {
                        stale: true,
                        ..row(Target::Say(2), title, "Too long for a code")
                    },
                })
            }
            None if cards::asks_colour(&self.query) => Some(row(
                Target::Colour,
                "Pick a colour on the screen".into(),
                "Click copies it, Esc leaves",
            )),
            None => None,
        }
    }
    /// The card in the preview, if the picked row has one.
    fn has_card(&self) -> bool {
        self.rows
            .get(self.pick)
            .is_some_and(|r| matches!(r.target, Target::Qr(_) | Target::Hotspot))
    }
    /// Whether the hotspot's worker still has to be asked if it runs.
    fn wants_hotspot(&self) -> bool {
        self.hotspot.is_none()
            && self.asked.is_none()
            && self.rows.iter().any(|r| r.target == Target::Hotspot)
    }
    /// The owner clicked "Show code" on the hotspot's card. `hide` keeps this window out of
    /// recordings and shared screens; without that the password is not even read.
    fn uncover(
        &mut self,
        hide: impl FnOnce() -> bool,
        ask: impl FnOnce() -> mpsc::Receiver<Reply>,
    ) {
        if self.asked.is_some() || self.shown().is_some() {
            return;
        }
        let Some(row) = self.rows.get_mut(self.pick) else {
            return;
        };
        if row.target != Target::Hotspot || self.hotspot != Some(true) {
            return;
        }
        if glass_sys::presenter::active() {
            (row.note, row.stale) = ("Not while you present".into(), true);
        } else if !hide() {
            (row.note, row.stale) = ("Windows can't hide it from recordings".into(), true);
        } else {
            self.asked = Some(ask());
        }
    }
    /// Takes the hotspot worker's answer. True: draw again.
    fn hotspot_said(&mut self) -> bool {
        let Some(reply) = self.asked.as_ref().and_then(|rx| rx.try_recv().ok()) else {
            return false;
        };
        self.asked = None;
        let Some(row) = self.rows.iter_mut().find(|r| r.target == Target::Hotspot) else {
            return false;
        };
        (row.note, row.stale) = match reply {
            Reply::On(on) => {
                self.hotspot = Some(on);
                match on {
                    true => ("Click Show code to uncover it".into(), false),
                    false => ("Turn on Mobile hotspot first".into(), true),
                }
            }
            // The owner went on to another row meanwhile: dropped unseen.
            Reply::Code(Some(code)) => {
                if self.rows.get(self.pick).map(|r| &r.target) == Some(&Target::Hotspot) {
                    self.card = Card::new(Target::Hotspot, &code).ok();
                }
                return true;
            }
            Reply::Code(None) => {
                // Stays "on": nothing asks again, so the line stays and Show code can be tried again.
                self.hotspot = Some(true);
                ("Windows didn't give the code".into(), true)
            }
        };
        true
    }
    /// A code shows only under its own row; leaving that row covers it for good.
    fn cover(&mut self) {
        let here = self.rows.get(self.pick).map(|r| &r.target);
        if self.card.as_ref().is_some_and(|c| Some(&c.target) != here) {
            self.card = None;
        }
    }
    /// The card whose code shows, not one on its way back.
    fn shown(&self) -> Option<&Card> {
        self.card.as_ref().filter(|c| !c.closing)
    }
    /// Closes the code: its card turns back to its front. False: none shows.
    fn turn_back(&mut self) -> bool {
        let Some(card) = self.card.as_mut().filter(|c| !c.closing) else {
            return false;
        };
        (card.closing, card.turned) = (true, false);
        true
    }
    /// True once the card has landed on its front: its back goes, draw again.
    fn turned_back(&mut self) -> bool {
        let back = self.card.as_ref().and_then(|c| c.back.as_ref());
        let landed = back.is_some_and(glass_ui::Done::finished);
        if landed {
            self.card = None;
        }
        landed
    }
    /// How long the shown code may still stand.
    fn card_left(&self) -> Option<Duration> {
        let until = self.shown()?.until;
        Some(until.saturating_duration_since(std::time::Instant::now()))
    }
    /// "convert holiday": the file name to look for, when it is no sum or unit.
    fn converts(&self) -> Option<String> {
        if !self.tools_on || self.task.is_some() || self.inside() || !matches!(self.chip, 0 | 2) {
            return None;
        }
        // ("convert 5 km to m" asks for no file either.)
        picks::convert_file(&self.query)
            .filter(|rest| self.answer_row().is_none() && self.answer_to(rest).is_none())
    }
    /// The clip whose two ends to show; not while the typed text cannot be read.
    fn wanted_stills(&self) -> Option<Request> {
        let task = self.task.as_ref().filter(|k| k.tool == Tool::Trim)?;
        let typed = self.query.trim();
        let clear = typed.is_empty() || task.tool.understands(typed).is_ok();
        let path = task.files.first().filter(|_| clear)?.clone();
        Some(Request::Stills(self.revision, path, typed.into()))
    }
    /// The full path in the field, where files are looked for.
    fn typed_path(&self) -> Option<PathBuf> {
        (self.task.is_none() && !self.inside() && matches!(self.chip, 0 | 2 | 3))
            .then(|| as_path(&self.file_query()))
            .flatten()
    }
    /// What the file search is asked.
    fn file_query(&self) -> String {
        self.converts()
            .filter(|rest| !rest.is_empty())
            .unwrap_or_else(|| self.query.trim().to_owned())
    }
    /// The line an empty list shows; none in the moment a typed path is looked at.
    fn empty_line(&self) -> Option<&'static str> {
        if self.inside() {
            self.folder_line().filter(|_| self.rows.is_empty())
        } else if self.paused() {
            Some("Paused while a game is running")
        } else if self.body() > 0
            // (the rows kept at the end stand alone: only a finished search says there is nothing)
            || !self.rows.is_empty() && self.settled != self.revision
            || self.typed_path().is_some() && self.settled != self.revision
        {
            None
        } else if self.indexing && self.chip <= 1 {
            Some("Loading apps…")
        } else {
            Some("No results")
        }
    }
    /// A tool asks for its word or its yes here.
    fn begin(&mut self, tool: Tool, files: Vec<PathBuf>) {
        // (Read once, not per key.)
        let size = if tool == Tool::Names {
            names::size(&files)
        } else {
            0
        };
        self.leave_folders();
        self.task = Some(Task {
            tool,
            files,
            size,
            stills: None,
        });
        self.chip = 0;
        self.selected = true;
        self.edit("");
    }
    /// The File tools menu for the picked file, where its other menu stood.
    fn offer(&mut self, offered: Vec<Tool>, files: Vec<PathBuf>, group: Option<&'static str>) {
        let Some(row) = self.rows.get(self.pick) else {
            return;
        };
        let rows = file_tools::menu(&offered, group);
        if rows.is_empty() {
            return;
        }
        // Beside the actions it was opened from: the preview stays in sight.
        let at = self.menu_at.unwrap_or([226, H]);
        self.menu = Some(Menu {
            target: row.target.clone(),
            xy: menu_place(at, rows.len()),
            names: rows.iter().map(|r| r.label()).collect(),
            hover: None,
            tools: Some(ToolMenu {
                files,
                offered,
                rows,
            }),
        });
    }
    /// A click in the File tools menu: a tool to start now, else its next step is on screen.
    /// None: another menu is up.
    fn tool_row(&mut self, id: usize) -> Option<Option<(Tool, Vec<PathBuf>)>> {
        self.menu.as_ref()?.tools.as_ref()?;
        let ToolMenu {
            files,
            offered,
            rows,
        } = self.menu.take()?.tools?;
        match rows.get(id.wrapping_sub(MENU)) {
            Some(&Pick::Group(name)) => self.offer(offered, files, Some(name)),
            Some(&Pick::Tool(tool)) if tool.asks().is_none() && tool.warning().is_none() => {
                return Some(Some((tool, files)));
            }
            Some(&Pick::Tool(tool)) => self.begin(tool, files),
            None => {}
        }
        Some(None)
    }
    /// The word to look up, when the query asks for a meaning and web results are on.
    fn define_word(&self) -> Option<String> {
        spotlight::define_word(&self.query)
            .filter(|_| self.web && self.chip == 0 && self.task.is_none() && !self.inside())
            .filter(|_| !self.clipping)
            .filter(|_| self.note_text().is_none())
    }
    /// The word still to look up for this query (not asked before).
    fn wanted_define(&self) -> Option<String> {
        self.define_word().filter(|w| !self.defined.contains_key(w))
    }
    /// Pins or unpins the selected app (Ctrl+Shift+P, V1); returns the setting to save.
    fn toggle_favorite(&mut self) -> Option<String> {
        let Target::App(i) = self.rows.get(self.pick)?.target else {
            return None;
        };
        let t = token(self.index.apps().get(i)?);
        if let Some(at) = self.favorites.iter().position(|f| *f == t) {
            self.favorites.remove(at);
        } else {
            self.favorites.insert(0, t);
            self.favorites.truncate(3);
        }
        if self.query.trim().is_empty() {
            self.update()
        }
        Some(
            self.favorites
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(";"),
        )
    }
    /// The glass is grown: something typed, or favourites to list.
    fn tall(&self) -> bool {
        self.task.is_some()
            || self.inside()
            || !self.query.is_empty()
            || !self.rows.is_empty()
            || self.chip != 0
    }
    fn favorite(&self) -> bool {
        matches!(self.rows.get(self.pick).map(|r| &r.target), Some(Target::App(i))
            if self.index.apps().get(*i).is_some_and(|a| self.favorites.contains(&token(a))))
    }
    // Suggest only an actual adjacent transposition in the leading app.
    // Completing a partial query or a different shortcut should never rewrite it.
    fn correction(&self) -> Option<&str> {
        let first = self.rows.first()?;
        if !matches!(first.target, Target::App(_)) {
            return None;
        }
        let q = self.query.trim();
        if q.len() < 3 || !q.is_ascii() {
            return None;
        }
        first.title.split_whitespace().find(|word| {
            let a = q.as_bytes();
            let b = word.as_bytes();
            if a.len() != b.len() || !word.is_ascii() {
                return false;
            }
            let Some(i) = a
                .iter()
                .zip(b)
                .position(|(x, y)| !x.eq_ignore_ascii_case(y))
            else {
                return false;
            };
            i + 1 < a.len()
                && a[i].eq_ignore_ascii_case(&b[i + 1])
                && a[i + 1].eq_ignore_ascii_case(&b[i])
                && a[i + 2..].eq_ignore_ascii_case(&b[i + 2..])
        })
    }
    fn paste(&mut self, text: &str) {
        let mut remaining = 1024 - if self.selected { 0 } else { self.query.len() };
        let clean: String = text
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take_while(|c| {
                if remaining < c.len_utf8() {
                    return false;
                }
                remaining -= c.len_utf8();
                true
            })
            .collect();
        self.edit(&clean);
    }
    fn edit(&mut self, s: &str) {
        if self.selected {
            self.query.clear();
            self.caret = 0;
            self.selected = false
        }
        if self.query.len() + s.len() > 1024 {
            return;
        }
        self.rapid = false;
        self.query.insert_str(self.caret, s);
        self.caret += s.len();
        self.update()
    }
    /// The motion of the next picture, over one with row `shown` picked. While an arrow key is
    /// held the bar goes to each row at once, as the preview does: a spring aimed at a new row
    /// every 30 ms stays rows behind it.
    fn pace(&mut self, shown: usize, m: Motion) -> Motion {
        // Once: after the key is let go the mouse, the wheel and late results glide again.
        let jump = std::mem::take(&mut self.jump);
        Motion {
            instant: m.instant || (jump && self.pick != shown),
            ..m
        }
    }
    fn navigate(&mut self, key: u16, ctrl: bool, shift: bool) {
        // In a look, Left and Right go on to the next file, whatever it shows.
        if self.look && matches!(key, 37 | 39) {
            self.look_next(if key == 39 { 1 } else { -1 });
            return;
        }
        // A slider row reached with the arrows: Left and Right move it, not the caret.
        if matches!(key, 37 | 39) && !ctrl && !shift && self.navigated && self.task.is_none() {
            let by = if key == 39 { 1 } else { -1 };
            if self.caret == self.query.len()
                && (self.laptop_step(by) || self.convert_step(i32::from(by)))
            {
                return;
            }
        }
        self.way = self.way_of(key, !ctrl && !shift);
        if self.way.is_some() {
            return;
        }
        let prev = self.query[..self.caret]
            .char_indices()
            .next_back()
            .map_or(0, |p| p.0);
        let next = self.caret
            + self.query[self.caret..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        let count = self.rows.len().max(1);
        self.rapid = false;
        if matches!(key, 38 | 40) {
            (self.navigated, self.armed) = (true, false);
            let now = std::time::Instant::now();
            self.rapid = (self.stepped.replace(now)).is_some_and(|at| now - at < HELD);
        }
        self.jump = self.rapid;
        match key {
            // The new names only show: "Make it" keeps the pick.
            9 | 38 | 40 if self.task.is_some() => {}
            // (the filters are not there)
            9 if self.inside() => {}
            9 => {
                let n = if self.web || self.clipping { 6 } else { 5 };
                self.chip = (self.chip + if shift { n - 1 } else { 1 }) % n;
                self.update()
            }
            38 => self.pick = (self.pick + count - 1) % count,
            40 => self.pick = (self.pick + 1) % count,
            65 if ctrl => self.selected = true,
            8 | 46 if self.selected => self.edit(""),
            8 => {
                self.query.replace_range(prev..self.caret, "");
                self.caret = prev;
                self.update()
            }
            46 => {
                self.query.replace_range(self.caret..next, "");
                self.update()
            }
            35 | 36 | 37 | 39 => {
                self.selected = false;
                self.caret = match key {
                    35 => self.query.len(),
                    36 => 0,
                    37 => prev,
                    _ => next,
                }
            }
            32 => self.edit(" "),
            _ => (),
        }
    }
    /// Space opens or shuts Quick Look now; else it is a letter (names have spaces).
    fn space_looks(&self) -> bool {
        (self.navigated || self.look) && self.file().is_some()
    }
    fn actions(&self) -> Vec<(&'static str, &'static str)> {
        let Some(row) = self.rows.get(self.pick) else {
            return vec![];
        };
        match row.target {
            Target::Laptop(ask) => self.laptop_actions(ask),
            Target::Setting(..) => vec![("Open in Settings", "Enter")],
            Target::Clip(id) => self.clip_actions(id),
            Target::Command(Cmd::Prompter) => vec![("Run", "Enter"), (EDIT_SCRIPT, AT_FOLDER)],
            Target::Local(shell::Hit::Page(..)) => vec![("Open settings", "Enter")],
            Target::Local(shell::Hit::Item { folder, .. }) => {
                let mut a = vec![("Open", "Enter"), (REVEAL_FILE, AT_FOLDER)];
                if folder {
                    a.push((INSIDE, "→"))
                } else {
                    a.push((LOOK, if self.space_looks() { "Space" } else { "" }))
                }
                a.push((COPY, ""));
                if self.tools_on {
                    a.push((FILE_TOOLS, ""));
                }
                if self.converts().is_some_and(|rest| !rest.is_empty()) {
                    // Enter goes to the tools; Open takes their place.
                    let last = a.len() - 1;
                    (a[0], a[last]) = ((FILE_TOOLS, "Enter"), ("Open", ""));
                }
                if !folder {
                    a.push((OPEN_WITH, ""));
                    a.push((COPY_FILE, ""));
                }
                a.push((PROPERTIES, ""));
                a
            }
            Target::Answer if row.note.starts_with("ExchangeRate-API") => vec![
                ("Copy answer", "Enter"),
                ("Rates by ExchangeRate-API", "Source ↗"),
                (AS_QR, ""),
            ],
            Target::Answer | Target::Day => vec![("Copy answer", "Enter"), (AS_QR, "")],
            Target::Qr(_) | Target::Hotspot if self.shown().is_some() => {
                vec![("Close", "Enter")]
            }
            Target::Qr(_) => vec![(SHOW_CODE, "Enter")],
            Target::Hotspot if self.hotspot == Some(true) => vec![(SHOW_CODE, "Click")],
            Target::Hotspot => vec![],
            Target::Colour => vec![("Start", "Enter")],
            Target::Command(c) if c.asks() => vec![
                ("Ask first", "Enter"),
                (
                    if c == Cmd::Restart {
                        "Restart now"
                    } else {
                        "Shut down now"
                    },
                    AT_FOLDER,
                ),
            ],
            Target::Command(_) => vec![("Run", "Enter")],
            Target::Define(_) => vec![("Open dictionary", "Enter")],
            Target::Url(_) => vec![("Open website", "Enter"), (AS_QR, "")],
            Target::Web => vec![("Search Google", "Enter")],
            Target::Friday => vec![("Ask FRIDAY", "Enter")],
            Target::Timer(_) | Target::Stopwatch | Target::Focus(_) => vec![("Start", "Enter")],
            Target::Note(_) => vec![("Add note", "Enter")],
            Target::Window(_) => vec![("Switch to", "Enter")],
            Target::Reminder(..) => vec![("Add reminder", "Enter")],
            Target::Make => vec![("Make it", "Enter")],
            Target::Say(_) => vec![],
            Target::App(i) => {
                let a = &self.index.apps()[i];
                let mut v = vec![("Open", "Enter")];
                // V1: an app with a program file can be shown, copied and run as admin.
                if matches!(a.launch, Launch::Fixture) || app_file(a).is_some() {
                    v.push((REVEAL_APP, AT_FOLDER));
                }
                if matches!(a.launch, Launch::Fixture | Launch::AppId(_))
                    || admin_target(a).is_some()
                {
                    v.push((ADMIN, AS_ADMIN));
                } else {
                    v.push((NO_ADMIN, "No program file"));
                }
                if matches!(a.launch, Launch::Fixture) || app_file(a).is_some() {
                    v.push((COPY, ""));
                }
                v.push((
                    if self.favorite() {
                        "Remove favorite"
                    } else {
                        "Pin to favorites"
                    },
                    PIN,
                ));
                // V1's menu: what Start offers, then Uninstall.
                let fixture = matches!(a.launch, Launch::Fixture);
                if fixture || dock_id(&a.launch, a.identity()).is_some() {
                    v.push((KEEP, ""));
                }
                v.push((SHORTCUT, ""));
                if fixture || app_file(a).is_some() {
                    v.push((PROPERTIES, ""));
                }
                if glass_sys::app_actions::has_settings(a) {
                    v.push((APP_SETTINGS, ""));
                }
                v.push((UNINSTALL, ""));
                v
            }
        }
    }
    /// Right-click on row `i` at `[x, y]`: picks it and opens its menu (apps and files only).
    fn context(&mut self, i: usize, [x, y]: [f32; 2]) {
        self.menu = None;
        if i >= self.rows.len() || self.task.is_some() {
            return;
        }
        self.pick = i;
        let have: Vec<_> = self.actions().into_iter().map(|a| a.0).collect();
        let names: Vec<_> = MENU_ROWS.into_iter().filter(|n| have.contains(n)).collect();
        if names.is_empty() {
            return;
        }
        self.menu = Some(Menu {
            target: self.rows[i].target.clone(),
            xy: menu_place([x as u32, y as u32], names.len()),
            names,
            hover: None,
            tools: None,
        });
    }
    /// Up, Down and Enter while the menu is up: the row Enter runs. Any other key closes it.
    fn menu_key(&mut self, key: u16) -> Option<usize> {
        let menu = self.menu.as_mut()?;
        let n = menu.names.len();
        match key {
            38 => menu.hover = Some((menu.hover.unwrap_or(0) + n - 1) % n),
            40 => menu.hover = Some(menu.hover.map_or(0, |i| (i + 1) % n)),
            13 => return menu.hover.map(|i| MENU + i),
            _ => self.menu = None,
        }
        None
    }
    /// The row a click on `slot` means: in the first moment after a late result moved the
    /// rows, what stood there before. None: nothing did, or it has gone. The rows at the end
    /// never move.
    fn meant(&self, slot: usize) -> Option<usize> {
        let i = self.unslot(slot);
        match &self.late {
            Some((at, was)) if i < self.body() && at.elapsed() < LATE => {
                let pinned = self.body() < self.rows.len();
                let target = was.get(i).filter(|t| !(pinned && t.tail()))?;
                self.rows.iter().position(|r| r.target == *target)
            }
            _ => Some(i),
        }
    }
    fn targets(&self) -> Vec<Target> {
        self.rows.iter().map(|r| r.target.clone()).collect()
    }
    /// Notes that a late result changed the rows, which were `was`.
    fn came_late(&mut self, was: Vec<Target>) {
        if was != self.targets() {
            self.late = Some((std::time::Instant::now(), was))
        }
    }
    /// A click on result row `slot`: the action to run. The names under "Make it" only show.
    fn click_row(&mut self, slot: usize) -> Option<usize> {
        let i = self.meant(slot)?;
        if self.task.is_some() && i > 0 {
            return None;
        }
        self.pick = i;
        // Only "Show code" itself uncovers the hotspot, never a click on its row.
        (!self.covered()).then_some(0)
    }
    /// The hotspot's row with its code still covered.
    fn covered(&self) -> bool {
        self.shown().is_none()
            && (self.rows.get(self.pick)).is_some_and(|r| r.target == Target::Hotspot)
    }
    /// The action index a menu row runs, with its result row picked; None if that row is gone.
    fn choose(&mut self, k: usize) -> Option<usize> {
        let menu = self.menu.take()?;
        let name = *menu.names.get(k.checked_sub(MENU)?)?;
        self.menu_at = Some(menu.xy);
        self.pick = self.rows.iter().position(|r| r.target == menu.target)?;
        self.actions().iter().position(|a| a.0 == name)
    }
    /// The action a key chord runs (Enter, Ctrl+Enter, Ctrl+Shift+Enter), if this row has it.
    fn chord(&self, ctrl: bool, shift: bool) -> Option<usize> {
        let hint = match (ctrl, shift) {
            (false, _) => return (!self.covered()).then_some(0),
            (true, false) => AT_FOLDER,
            (true, true) => AS_ADMIN,
        };
        self.actions().iter().position(|a| a.1 == hint)
    }
    /// A click in the action pane: the first one on an unarmed Restart / Shut Down only asks.
    fn clicked(&self, action: usize) -> usize {
        match self.rows.get(self.pick) {
            Some(Row {
                target: Target::Command(c),
                stale: false,
                ..
            }) if c.asks() => 0,
            _ => action,
        }
    }
    /// Ctrl+C / Ctrl+X on the selected query (M18); a failed copy cuts nothing.
    fn copy_query(&mut self, cut: bool, copy: impl FnOnce(&str) -> bool) {
        if self.selected && copy(&self.query) && cut {
            self.edit("")
        }
    }
    fn activate(&mut self, which: usize, fixture: bool) -> bool {
        let Some(&(name, hint)) = self.actions().get(which) else {
            return false;
        };
        if name == NO_ADMIN {
            return false;
        }
        if hint == PIN {
            if let Some(value) = self.toggle_favorite()
                && !fixture
                && let Ok(mut settings) = glass_core::shared()
            {
                let _ = settings.set("spotlight_favorites", &value);
            }
            return false;
        }
        if name == AS_QR {
            let text = match &self.rows[self.pick] {
                Row {
                    target: Target::Url(url),
                    ..
                } => url.clone(),
                row => row.title.clone(),
            };
            self.selected = true;
            // The card is made under "All" only.
            self.chip = 0;
            self.edit(&format!("qr {text}"));
            // ("qr co..." may also be the start of "qr code on screen", which stands first.)
            let made = |r: &Row| matches!(r.target, Target::Qr(_));
            if let Some(i) = self.rows.iter().position(made) {
                self.pick = i;
                self.show_code();
            }
            return false;
        }
        let row = &self.rows[self.pick];
        match row.target {
            Target::Qr(_) if self.shown().is_none() => {
                self.show_code();
                false
            }
            // The run loop uncovers it (`uncover`): it owns the window.
            Target::Hotspot if self.shown().is_none() => false,
            Target::Qr(_) | Target::Hotspot => {
                self.turn_back();
                false
            }
            Target::Colour => {
                self.picker = true;
                true
            }
            // It stays open and shows the switch move.
            Target::Laptop(ask) => {
                self.laptop_enter(ask);
                false
            }
            Target::Setting(key, page, _) => !fixture && glass_setting(key, page),
            Target::Clip(id) => self.clip_action(id, name, fixture),
            Target::Command(Cmd::Prompter) if name == EDIT_SCRIPT => {
                if !fixture {
                    surface_later("prompter-edit");
                }
                !fixture
            }
            // The run loop starts it once Spotlight has closed, like the picker.
            Target::Command(Cmd::Lens) => {
                self.lens = !fixture;
                self.lens
            }
            Target::Command(Cmd::Pin) => {
                self.pin = !fixture;
                self.pin
            }
            Target::Command(Cmd::Clean) => {
                !fixture && self.start_cleaning(crate::cleaning::refused())
            }
            Target::Command(c) => {
                if c.asks() && which == 0 {
                    let verb = if c == Cmd::Restart {
                        "restart"
                    } else {
                        "shut down"
                    };
                    let row = &mut self.rows[self.pick];
                    row.note = format!("Press Ctrl + Enter to {verb}");
                    let running = glass_sys::cut_off::line();
                    if !running.is_empty() {
                        row.note += &format!("\nAlso running: {running}");
                    }
                    row.stale = true;
                    return false;
                }
                !fixture && c.run()
            }
            // The run loop owns the window the clipboard needs.
            Target::Local(_) if name == COPY_FILE => false,
            Target::Local(shell::Hit::Item { ref path, .. }) if name == FILE_TOOLS => {
                if !fixture {
                    let files = vec![path.clone()];
                    self.offer(file_tools::actions(&files), files, None);
                    self.menu_at = None;
                }
                false
            }
            Target::Say(_) => false,
            Target::Make => {
                let Some(task) = self.task.as_ref().filter(|_| !fixture) else {
                    return false;
                };
                let started = file_tools::start(task.tool, task.files.clone(), &self.query);
                if !started {
                    let row = &mut self.rows[self.pick];
                    (row.note, row.stale) = ("Another file tool is at work".into(), true);
                }
                started
            }
            Target::Local(shell::Hit::Item { ref path, .. }) if name == OPEN_WITH => {
                !fixture && open_with(path)
            }
            Target::Local(shell::Hit::Item { ref path, .. }) if name == PROPERTIES => {
                !fixture && glass_sys::app_actions::properties(path)
            }
            // The run loop slides there.
            Target::Local(_) if name == INSIDE => {
                self.way = Some(Way::In);
                false
            }
            Target::Local(_) if name == LOOK => {
                self.look = !self.look;
                false
            }
            Target::Local(ref hit) if name == COPY => {
                let path = match hit {
                    shell::Hit::Item { path, .. } => path.to_string_lossy(),
                    shell::Hit::Page(..) => return false,
                };
                if !fixture {
                    glass_sys::app_actions::copy_text(&path);
                }
                false
            }
            Target::Local(shell::Hit::Page(name, GLASS_PAGE)) => !fixture && glass_page(name),
            Target::Local(ref hit) => !fixture && hit.open(name == REVEAL_FILE),
            Target::Answer if which == 1 => !fixture && shell::rates_source(),
            // V1: Enter copies the answer and closes.
            Target::Answer | Target::Day => {
                let text = self.converted(1).unwrap_or_else(|| row.title.clone());
                !fixture && glass_sys::app_actions::copy_text(&text)
            }
            // A quick Enter before file hits arrive must not send a file name to the web.
            Target::Web if self.chip == 0 && self.settled != self.revision => false,
            Target::Web => {
                !fixture && self.web && shell::open_url(&spotlight::google(self.query.trim()))
            }
            Target::Define(ref word) => !fixture && shell::dictionary(word),
            Target::Url(ref url) => !fixture && shell::open_url(url),
            Target::Friday => !fixture && shell::ask_friday(&self.query),
            Target::Timer(secs) => !fixture && glass_sys::live::start_timer(secs),
            Target::Stopwatch => !fixture && glass_sys::live::start_stopwatch(),
            Target::Focus(secs) => !fixture && glass_sys::live::start_focus(secs),
            Target::Note(_) => !fixture && self.save_note(glass_core::notes::path().as_deref()),
            Target::Window(i) => {
                if fixture {
                    return false;
                }
                // `perform` checks the process id and program path again.
                let done = self
                    .windows
                    .get(i)
                    .is_some_and(|w| w.app.perform(Command::Restore).is_ok());
                if !done {
                    self.rows[self.pick].note = "Windows didn't allow the switch".into();
                }
                done
            }
            // shortcut: saves on the input thread (file lock up to 150 ms), move to a
            // worker if it is ever felt.
            Target::Reminder(..) => {
                !fixture && self.save_reminder(glass_core::settings_dir().as_deref())
            }
            Target::App(i) => {
                let app = &self.index.apps()[i];
                if name == COPY {
                    if !fixture && let Some(f) = app_file(app) {
                        glass_sys::app_actions::copy_text(&f.to_string_lossy());
                    }
                    return false;
                }
                let done = match name {
                    KEEP => Some(
                        !fixture
                            && dock_id(&app.launch, app.identity())
                                .is_some_and(|id| dock::pin_app(&id)),
                    ),
                    SHORTCUT => Some(!fixture && glass_sys::app_actions::desktop_shortcut(app)),
                    APP_SETTINGS => Some(!fixture && glass_sys::app_actions::app_settings(app)),
                    PROPERTIES => Some(
                        !fixture
                            && app_file(app)
                                .is_some_and(|f| glass_sys::app_actions::properties(&f)),
                    ),
                    _ => None,
                };
                if let Some(done) = done {
                    return done;
                }
                let action = match name {
                    REVEAL_APP => 1,
                    ADMIN => 2,
                    UNINSTALL => 3,
                    _ => 0,
                };
                let opened = !fixture && app_action(app, action).is_ok();
                if opened && action == 0 {
                    record(app);
                    self.usage.resize(self.index.apps().len(), 0);
                    self.usage[i] = self.usage[i].saturating_add(1);
                }
                opened
            }
        }
    }
}
impl State {
    /// True: Spotlight closes and the cleaning mode starts. Else the row says why not.
    fn start_cleaning(&mut self, refused: Option<&str>) -> bool {
        self.clean = refused.is_none();
        if let (Some(why), Some(row)) = (refused, self.rows.get_mut(self.pick)) {
            (row.note, row.stale) = (why.into(), true);
        }
        self.clean
    }
    fn show_code(&mut self) {
        let Some(row) = self.rows.get(self.pick) else {
            return;
        };
        if let Target::Qr(text) = &row.target {
            let code = phone_qr::encode(text);
            self.card = code.and_then(|c| Card::new(row.target.clone(), &c).ok());
        }
    }
}
/// Opens Glass Settings on a page; a window already open turns to it.
fn glass_page(name: &str) -> bool {
    glass_core::shared().is_ok_and(|mut s| ask_page(&mut s, name))
        && glass_sys::preview::launch_surface("settings").is_ok()
}
/// Opens Glass Settings on one option.
fn glass_setting(key: &str, page: &str) -> bool {
    glass_core::shared().is_ok_and(|mut s| ask_row(&mut s, page, key))
        && glass_sys::preview::launch_surface("settings").is_ok()
}
/// One write of both keys, so an open Settings turns once. The new value of the second one asks
/// also for the page that is already stored.
fn ask_page(s: &mut glass_core::Settings, name: &str) -> bool {
    // (no row: a page asked for by itself must not jump to the last option asked for)
    ask_row(s, name, "")
}
/// The same write with the option to scroll to and mark.
fn ask_row(s: &mut glass_core::Settings, page: &str, row: &str) -> bool {
    let at = glass_core::unix_ms().to_string();
    s.set_many([
        ("settings_page", page),
        ("settings_page_ask", at.as_str()),
        ("settings_row_ask", row),
    ])
    .is_ok()
}
#[test]
fn the_page_already_stored_can_be_asked_for_again() {
    let dir = std::env::temp_dir().join(format!("glass-ask-page-{}", std::process::id()));
    let mut s = glass_core::Settings::open(&dir, None).expect("settings");
    s.set("settings_page", "Dock").expect("stored");
    assert!(ask_page(&mut s, "Dock"));
    assert_eq!(s.get("settings_page"), Some("Dock"));
    assert!(s.get("settings_page_ask").is_some());
    assert!(ask_row(&mut s, "Appearance", "glass_liquid"));
    assert_eq!(s.get("settings_row_ask"), Some("glass_liquid"));
    assert!(ask_page(&mut s, "Dock"));
    assert!(matches!(s.get("settings_row_ask"), None | Some("")));
    let _ = std::fs::remove_dir_all(dir);
}
/// An app's own logo, scaled into a `size` square.
/// `on`: the panel's tone, for an icon that would be lost on it; `None` over the blue bar.
fn logo(img: &glass_sys::pilot_data::Image, size: u32, on: Option<Tone>) -> Result<Node> {
    let lifted = on.and_then(|on| {
        glass_ui::lift_icon(&img.pixels, img.width as usize, img.height as usize, on)
    });
    Ok(Node::leaf(
        size,
        size,
        Paint::Image {
            width: img.width,
            height: img.height,
            bgra: lifted.map_or_else(|| img.pixels.clone(), Into::into),
        },
    )?)
}
fn rect(w: u32, h: u32, r: f32, c: u32) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: c,
            radius: r,
            border: None,
        },
    )?)
}
struct View {
    tree: Node,
    targets: Vec<usize>,
    /// Click areas: each target's own rectangle, then the glass (`HEAD`) last. A region's
    /// id is the hit, so a region over the whole glass alone would swallow every row's click.
    areas: Vec<(usize, [u32; 4])>,
    caret: u32,
    /// The caret's layer, if one is drawn (it blinks on the compositor).
    caret_key: Option<usize>,
    /// Each drawn row's slot and its layers' key (`part`).
    rows: Vec<(usize, usize)>,
    /// Where the looked-at picture stands, for "Lift the subject".
    spot: Option<[u32; 4]>,
}
impl View {
    fn row(&self, slot: usize) -> Option<usize> {
        self.rows.iter().find(|r| r.0 == slot).map(|r| r.1)
    }
    /// The layer of a row's picture (none on screen has the last resort's key).
    fn face(&self, slot: usize) -> usize {
        self.row(slot).map_or(ROWS, |row| part(row, Part::Face))
    }
    /// Restart the caret's blink visible (after every key, like a text caret).
    fn blink(&self, host: &glass_ui::Host, on: bool) -> Result<()> {
        if let Some(key) = self.caret_key {
            host.cycle(key, glass_ui::Loop::Blink, 0., 1., 30, on)?;
        }
        Ok(())
    }
}
/// The field's room for text up to the caret.
const FIELD: u32 = 650;
/// Where the shown part of the field starts: at the front, or as far on as the caret (at byte
/// `caret`) needs to stay in sight.
// shortcut: worked out from the caret alone, so in a long text the caret walks back along the
// right edge; keep the last start in `State` if that ever bothers.
fn field_start(ui: &Ui, field: &str, caret: usize, room: u32) -> Result<usize> {
    let wide = |from: usize| -> Result<bool> {
        Ok(ui
            .label(&field[from..caret], 23., 400, 8192, false, 0)?
            .size()
            .0
            > room)
    };
    if caret == 0 || !wide(0)? {
        return Ok(0);
    }
    let starts: Vec<usize> = field[..caret].char_indices().map(|c| c.0).collect();
    // The first start from which all fits; one letter always does.
    let (mut cut, mut fits) = (0, starts.len() - 1);
    while cut + 1 < fits {
        let mid = usize::midpoint(cut, fits);
        if wide(starts[mid])? {
            cut = mid
        } else {
            fits = mid
        }
    }
    Ok(starts[fits])
}
/// Contrast of the words `ink` on `ground`.
fn contrast(ink: u32, ground: u32) -> f64 {
    let [a, b] = [ink, ground].map(glass_core::luminance);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
/// The plate's own tint over `page`, at its least over windows (glass-ui's `DIM`).
fn tinted(t: &Theme, page: u32) -> u32 {
    let own = glass_ui::plate_alpha(glass_sys::tint::liquid(), false).max(102);
    glass_ui::over(t.tint() & 0xffffff | u32::from(own) << 24, page)
}
/// The dim inside Spotlight's glass: what its tint lacks for the small words to read over the
/// worst a page holds, a black button under dark words or white paper under light ones. The
/// engine judges a plate by blocks a hundred DIP wide, and one button is lost in those.
fn shade(t: &Theme) -> Option<u32> {
    if glass_sys::tint::solid() {
        return None;
    }
    let ground = tinted(t, if t.light { 0xff000000 } else { 0xffffffff });
    let dim = |a: u32| t.tint() & 0xffffff | (a * 255 / 100) << 24;
    let reads = |a: &u32| contrast(t.muted, glass_ui::over(dim(*a), ground)) >= 4.5;
    // (from 0.75 on the engine takes it for a solid ground)
    let least = (0..70).find(reads).unwrap_or(70);
    (least > 0).then(|| dim(least))
}
fn draw(ui: &Ui, s: &State, t: &Theme) -> Result<View> {
    let tone = if t.light { Tone::Light } else { Tone::Dark };
    let expanded = s.tall();
    let h = if expanded { H } else { 68 };
    let label = |v: &str, z: f32, b: i32, w, c| ui.label(v, z, b, w, false, c);
    let mut targets = vec![HEAD, ESC];
    let mut faced = vec![];
    let mut areas = vec![(ESC, [750, 16, 58, 36])];
    let mut p = vec![];
    // (Over the bare desktop there is nothing to lose the words in: the glass stays clear.)
    if let Some(argb) = shade(t).filter(|_| !s.plain) {
        // As large as the glass and grown with it: no edge of its own anywhere.
        let shade = rect(W, h, 24., argb)?.continuous(true).keyed(SHADE);
        p.push((0, 0, shade.entering(Appear::NONE).leaving(Appear::NONE)));
    }
    p.push((21, 21, ui.symbol('\u{e721}', 23., t.muted)?));
    // The folder walked into stands first in the field.
    let crumb = match s.crumb() {
        Some(path) => {
            // (the end of a long path says where you are)
            let path = ui.label(&path, 13., 600, 230, false, t.ink)?;
            let sign = ui.symbol('\u{e8b7}', 13., t.muted)?;
            let (w, h) = path.size();
            let down = (30 - sign.size().1.min(30)) / 2;
            Some((w + 40, down, sign, 15 - h.min(30) / 2, path))
        }
        None => None,
    };
    let shift = crumb.as_ref().map_or(0, |c| c.0 + 10);
    let mut caret = 61 + shift;
    let mut field = s.query.clone();
    field.insert_str(s.caret, &s.marked);
    // The hint and the typed words stand in two holders: back out of a folder the words wait until
    // the folder's chip has gone from their place. (A text with a key of its own would crossfade
    // with every letter; without one it changes at once.)
    let back = matches!(s.slide, Some(Slide::Come(Way::Out))) && crumb.is_none();
    // The caret stands in the holder, so it glides with the words as the chip changes. It jumps
    // like a text caret (a key per place in the text, no glide) and blinks.
    let mut caret_key = None;
    let mut own = |n: Node, what: &str, x: u32| -> Result<Node> {
        let mut parts = vec![(0, 0, n)];
        if !s.selected {
            let key = CARET | x as usize;
            let line = rect(2, 29, 1., t.accent)?.keyed(key);
            parts.push((1 + x, 2, line.entering(Appear::NONE).leaving(Appear::NONE)));
            caret_key = Some(key);
        }
        Ok(Node::leaf(690 - shift, 48, Paint::Empty)?
            .keyed(content_key(ICON, ITEMS - 2, what))
            .entering(if back { SWAP } else { Appear::NONE })
            .leaving(Appear::NONE)
            .with_children(parts)?)
    };
    if field.is_empty() {
        let ask = s.task.as_ref().map(|k| k.tool);
        let here = if shift > 0 { "Search here" } else { "Search" };
        let ask = ask.map_or(here, |k| k.asks().unwrap_or(k.label()));
        let ask = label(ask, 24., 400, 630 - shift, t.muted)?;
        p.push((60 + shift, 17, own(ask, "hint", 0)?))
    } else {
        let end = s.caret + s.marked.len();
        let from = field_start(ui, &field, end, FIELD - shift)?;
        let (before, field) = (&field[from..end], &field[from..]);
        let text = label(
            field,
            23.,
            400,
            662 - shift,
            if s.selected { 0xffffffff } else { t.ink },
        )?;
        // The caret usually sits at the end: measure with the field's own layout.
        let x = if before.is_empty() {
            0
        } else if before.len() == field.len() {
            text.size().0
        } else {
            label(before, 23., 400, 662 - shift, t.ink)?.size().0
        };
        caret += x;
        if s.selected {
            p.push((56 + shift, 14, rect(x + 8, 39, 6., t.accent)?))
        }
        p.push((60 + shift, 17, own(text, "typed", x)?));
    }
    p.push((
        756,
        22,
        rect(46, 24, 7., t.control)?
            .keyed(ESC)
            .accessible(
                if s.look {
                    "Close preview"
                } else if s.shown().is_some() {
                    "Close code"
                } else {
                    "Close Spotlight"
                },
                glass_ui::Role::Button,
            )
            .with_children(vec![(10, 3, label("Esc", 12., 500, 30, t.muted)?)])?,
    ));
    if let Some((w, down, sign, y, path)) = crumb {
        let name = s.crumb().unwrap_or_default();
        targets.push(CRUMB);
        areas.push((CRUMB, [54, 19, w, 30]));
        let path = path.keyed(content_key(ICON, ITEMS - 1, &name));
        p.push((
            54,
            19,
            rect(
                w,
                30,
                10.,
                if s.hover == Some(CRUMB) {
                    t.selected
                } else {
                    t.control
                },
            )?
            .keyed(CRUMB)
            .leaving(QUICK)
            .accessible(&format!("Back from {name}"), glass_ui::Role::Button)
            .with_children(vec![(10, down, sign), (29, y, path)])?,
        ));
    }
    let mut spot = None;
    // Text looked at takes the whole of the grown glass.
    let reading = s.text_card(ui, t, &mut targets, &mut areas)?;
    let listing = expanded && reading.is_none();
    p.extend(reading);
    if listing {
        p.push((17, 66, rect(W - 34, 1, 0., t.faint)?.keyed(LINE)));
        let n = match &s.task {
            Some(_) => 0,
            None if s.inside() => 0,
            None if s.web || s.clipping => 6,
            None => 5,
        };
        if let Some(task) = &s.task {
            let files = match task.files.len() {
                1 => "1 file".into(),
                n => format!("{n} files"),
            };
            let what = format!("{} · {files}", task.tool.label());
            p.push((27, 83, label(&what, 13., 600, 760, t.muted)?.keyed(TASK)));
        } else if s.inside() {
            let words = s.folder_words();
            let line = label(&words, 13., 600, 760, t.muted)?;
            p.push((
                27,
                83,
                line.keyed(content_key(ICON, ITEMS, &words)).leaving(QUICK),
            ));
        } else {
            p.push((
                16 + s.chip as u32 * 86,
                77,
                rect(82, 32, 16., t.selected)?.keyed(3).leaving(QUICK),
            ));
        }
        let chip = s.hover.and_then(|id| id.checked_sub(10));
        if let Some(i) = chip.filter(|i| *i != s.chip && *i < n) {
            p.push((
                16 + i as u32 * 86,
                77,
                hover_fill(rect(82, 32, 16., t.control)?.keyed(HOVER)),
            ));
        }
        let names = if s.clipping { &clips::CHIPS } else { &CHIPS };
        for (i, text) in names.iter().take(n).enumerate() {
            let node = label(
                text,
                13.,
                600,
                78,
                if i == s.chip { t.ink } else { t.muted },
            )?;
            let x = 41 - node.size().0.min(82) / 2;
            targets.push(10 + i);
            areas.push((10 + i, [16 + i as u32 * 86, 77, 82, 32]));
            p.push((
                16 + i as u32 * 86,
                77,
                Node::leaf(82, 32, Paint::Empty)?
                    .keyed(10 + i)
                    .leaving(QUICK)
                    .accessible(text, glass_ui::Role::Button)
                    .with_children(vec![(x, 6, node)])?,
            ))
        }
        p.push((436, 121, rect(1, 387, 0., t.faint)?.keyed(SPLIT)));
        let paused = s.paused();
        // (no line: the folder is still read)
        let unread = s.inside() && s.rows.is_empty() && s.folder_line().is_none();
        if let Some(line) = s.empty_line() {
            p.push((27, 149, label(line, 17., 600, 375, t.muted)?.keyed(EMPTY)))
        } else if unread {
            // A folder of this disk is there before this shows.
            let line = label("Reading…", 17., 600, 375, t.muted)?.keyed(READING);
            p.push((
                27,
                // (under the bar that waits for the first row)
                LIST + HEADING + ROW + 9,
                line.entering(Appear {
                    delay: 180.,
                    ..SWAP
                }),
            ))
        }
        let mut y = if paused { 190 } else { LIST };
        let mut last = "";
        let (mut ride, mut bar) = (vec![], None);
        // The laptop rows' switches and sliders: above the bar, so they never turn white twice.
        let mut switches = vec![];
        for i in s.seen() {
            let (row, slot) = (&s.rows[i], s.slot(i));
            if i == s.body() {
                y = s.floor();
            }
            let group = s.group(i);
            if i == 0
                && let Some(word) = s.correction()
            {
                let hint = format!("Use {word}");
                let node = s.label(ui, &hint, 12., 600, 224, t.accent)?;
                let width = node.size().0 + 16;
                let x = 417 - width;
                targets.push(17);
                areas.push((17, [x, y, width, 24]));
                p.push((
                    x,
                    y,
                    Node::leaf(width, 24, Paint::Empty)?
                        .keyed(17)
                        .accessible(&hint, glass_ui::Role::Button)
                        .with_children(vec![(8, 3, node)])?,
                ));
            }
            if group != last {
                let head = (s.label(ui, group, 12., 600, 380, t.muted)?)
                    .keyed(content_key(GROUP, slot, group));
                let head = match s.slide {
                    Some(_) => head.entering(s.comes()).leaving(s.goes()),
                    // Gone before the row under it has moved up into its place.
                    None => head.leaving(Appear { ms: 60., ..QUICK }),
                };
                if !s.bare {
                    p.push((28, y + 3, head));
                }
                y += HEADING;
                last = group;
            }
            if i == s.pick {
                bar = Some((y, row.high()))
            }
            let high = row.high();
            let (who, words) = (s.who(row), s.words(row));
            let key = content_key(ROWS, slot, &who);
            faced.push((slot, key));
            let reminder = matches!(row.target, Target::Reminder(..))
                || (row.stale && matches!(row.target, Target::Note(_)));
            // `over`: the same row for `RIDE`, in white.
            let body = |over: usize, fg: u32| -> Result<Vec<(u32, u32, Node)>> {
                let key = over + key;
                // A late logo fades in over its own row's sign.
                let sign = content_key(ICON, slot, &format!("{}{who}", s.sign(row)));
                let held = match row.target {
                    Target::Clip(id) => s.clip_face(id)?,
                    _ => None,
                };
                let face = match s.app_icon(row) {
                    _ if held.is_some() => {
                        let n = held.ok_or("a clip's face")?;
                        let (w, h) = n.size();
                        (23 - w / 2, high / 2 - h / 2, n.keyed(part(key, Part::Icon)))
                    }
                    Some(img) => {
                        let on = (over == 0).then_some(tone);
                        let logo = logo(img, 24, on)?.keyed(part(key, Part::Icon));
                        (11, high / 2 - 12, logo.entering(SWAP))
                    }
                    None => (
                        14,
                        high / 2 - 10,
                        ui.symbol(s.sign(row), 18., fg)?
                            .keyed(over + sign)
                            .leaving(UNDER),
                    ),
                };
                let face = Node::leaf(46, high, Paint::Empty)?
                    .keyed(part(key, Part::Face))
                    .with_children(vec![face])?;
                if let (Target::Day, Some(dated)) = (&row.target, &s.dated) {
                    let mut body = vec![(0, 0, face)];
                    let mut x = 48;
                    if let Some(n) = s.number(ui, 23., fg)? {
                        let wide = n.size().0;
                        body.push((x, 7, echo(n, over + NUMBER)));
                        x += wide + 7;
                    }
                    let head = s.label(ui, &dated.head, 23., 600, 398 - x, fg)?;
                    let tail = s.label(ui, &dated.tail, 13., 500, 350, fg)?;
                    let of = |i: usize, words| over + content_key(ICON, 512 + i, words);
                    body.push((x, 7, echo(head, of(1, &dated.head))));
                    body.push((48, 38, echo(tail, of(2, &dated.tail))));
                    return Ok(body);
                }
                // The name of an option's page is whole; the option takes what is left.
                let page = match row.target {
                    Target::Setting(..) => Some(s.label(ui, &row.note, 11., 400, NOTE_PAGE, fg)?),
                    _ => None,
                };
                let wide = match row.target {
                    Target::Laptop(_) => 180,
                    _ if reminder => 215,
                    _ => page.as_ref().map_or(261, |p| 393 - p.size().0 - 12 - 48),
                };
                let title = s.label(ui, &words, 15., 500, wide, fg)?;
                let title = match row.target.echoes() {
                    true => echo(title, over + content_key(ICON, 512 + slot, &words)),
                    false => title.keyed(part(key, Part::Words)),
                };
                let mut body = vec![(0, 0, face), (48, 8, title)];
                // A file's age, or a reminder's time (seen before Enter).
                if reminder
                    || page.is_some()
                    || matches!(
                        row.target,
                        Target::Local(shell::Hit::Item { .. }) | Target::Clip(_)
                    )
                {
                    let wide = if reminder { NOTE_REMINDER } else { 72 };
                    let age = match page {
                        Some(page) => page,
                        None => s.label(ui, &row.note, 11., 400, wide, fg)?,
                    };
                    let x = 393 - age.size().0;
                    let age = match reminder {
                        true => echo(age, over + content_key(NOTE, slot, &row.note)),
                        false => age.keyed(part(key, Part::Age)),
                    };
                    body.push((x, 12, age));
                }
                Ok(body)
            };
            let row_of = |over: usize, fg: u32| -> Result<Node> {
                let body = Node::leaf(408, high, Paint::Empty)?
                    .keyed(part(over + key, Part::Body))
                    .with_children(body(over, fg)?)?;
                let mut whole = vec![(0, 0, body)];
                if over == 0 {
                    // What a click hits. It rides inside the row, so it never moves by itself:
                    // what comes in would wait for it as for a row still sliding away.
                    let hit = Node::leaf(408, high, Paint::Empty)?
                        .keyed(TOP + slot)
                        .accessible(&words, glass_ui::Role::Button);
                    whole.push((0, 0, hit));
                }
                Ok(Node::leaf(408, high, Paint::Empty)?
                    .keyed(part(over + key, Part::Row))
                    .entering(s.comes_at(i))
                    .leaving(s.goes())
                    .with_children(whole)?)
            };
            if !s.bare {
                ride.push((0, y - LIST, row_of(RIDE, 0xffffffff)?));
                // Its own click comes before the row's.
                if let Target::Laptop(ask) = row.target
                    && let Some((x, top, node, place)) =
                        s.laptop_node(ui, t, ask, slot, y, i == s.pick)?
                {
                    targets.push(LAPTOP + slot * 4);
                    areas.push((LAPTOP + slot * 4, place));
                    switches.push((x, top, node));
                }
                targets.push(TOP + slot);
                areas.push((TOP + slot, [14, y, 408, high]));
                p.push((14, y, row_of(0, t.ink)?));
            }
            y += high + 1;
        }
        // The bar glides over the rows, and a name turns white exactly where it is:
        // `follow_bar` cuts this column to the bar.
        // It stays while a folder is read, or it would go and come back within a few ms.
        let bar = bar.or_else(|| unread.then_some((LIST + HEADING, ROW - 1)));
        if let Some((y, high)) = bar {
            // (a new one comes with its rows, not over the ones still leaving)
            let comes = Appear {
                delay: s.comes().delay,
                ..BAR
            };
            let [bar_key, foot_key, ride_key] = bar_keys(s.bar);
            let bar = rect(408, high, 11., t.accent)?
                .keyed(bar_key)
                .entering(comes);
            let foot = Node::leaf(1, 1, Paint::Empty)?.keyed(foot_key);
            p.push((0, y + high, foot.entering(Appear::NONE)));
            p.push((14, y, bar));
            p.push((
                14,
                LIST,
                rect(408, H - LIST, 0., t.accent)?
                    .keyed(ride_key)
                    .entering(comes)
                    .with_children(ride)?,
            ))
        }
        p.append(&mut switches);
        // The preview slides in 8 px once and stays: a new selection crossfades its picture and
        // each text in place. (A group per selection stood empty between two of them, and its
        // unkeyed texts flew in from other places.)
        let mut q = vec![];
        let mut pane = PANE;
        if s.look
            && let Some(path) = s.file()
        {
            if let Some(img) = &s.picture {
                let scale = (346. / img.width as f32).min(248. / img.height as f32);
                let w = (img.width as f32 * scale).round().max(1.) as u32;
                let h = (img.height as f32 * scale).round().max(1.) as u32;
                q.push((
                    614 - w / 2,
                    242 - h / 2,
                    Node::leaf(
                        w,
                        h,
                        Paint::Image {
                            width: img.width,
                            height: img.height,
                            bgra: img.pixels.clone(),
                        },
                    )?
                    .keyed(PICTURE)
                    .preview_sheet(PICTURE + 2)?,
                ));
            } else {
                q.push((
                    607,
                    231,
                    ui.symbol('\u{e8a5}', 42., t.muted)?.keyed(PICTURE + 1),
                ));
            }
            pane = content_key(PANE, 1, &path.to_string_lossy());
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let size = match s.bytes {
                Some(n) if n >= 1048576 => format!("{:.1} MB", n as f64 / 1048576.),
                Some(n) => format!("{} KB", n.div_ceil(1024)),
                None => "File".into(),
            };
            for (y, v, z, b, c) in [
                (401, name.as_ref(), 17., 600, t.ink),
                (428, size.as_str(), 13., 400, t.muted),
            ] {
                let n = label(v, z, b, 342, c)?;
                q.push((628 - n.size().0 / 2, y, n));
            }
            let hint = label("Space to close    ← → files", 13., 500, 300, t.muted)?;
            q.push((628 - hint.size().0 / 2, 478, hint));
            if let Some(img) = &s.picture {
                let scale = (346. / img.width as f32).min(248. / img.height as f32);
                let w = (img.width as f32 * scale).round().max(1.) as u32;
                let h = (img.height as f32 * scale).round().max(1.) as u32;
                // (`preview_sheet` puts the picture 14 inside its box, with its shadow)
                spot = Some([628 - w / 2, 256 - h / 2, w, h]);
            }
        } else if let Some(row) = s.rows.get(s.pick) {
            pane = ROW_PANE;
            let who = s.who(row);
            let face = |what: &str| content_key(ICON, 1023, &format!("{what}{who}"));
            // While an arrow key is held each row is replaced before a fade could show it, and
            // the pane would stand empty until the key is let go.
            let (enter, leave) = match s.rapid {
                true => (Appear::NONE, Appear::NONE),
                false => (SWAP, QUICK),
            };
            let (card, earth) = (s.has_card(), s.earth());
            let words = if earth.is_some() { EARTH_WORDS } else { 244 };
            // The big picture of this row and no other: the last one leaves with its name.
            let of_row = |x: u32, y: u32, n: Node| -> Result<(u32, u32, Node)> {
                let holder = Node::leaf(332, 84, Paint::Empty)?
                    .keyed(content_key(ICON, 1022, &who))
                    .entering(enter)
                    .leaving(leave)
                    .with_children(vec![(x - 463, y - 146, n)])?;
                Ok((463, 146, holder))
            };
            // A copied item or a unit answer draws its own picture and words.
            let custom = match s.clip_pane(ui, t, &mut targets, &mut areas)? {
                Some(v) => Some(v),
                None => s.convert_card(ui, t, &mut targets, &mut areas)?,
            };
            let own = custom.is_some();
            if let Some(v) = custom {
                q.extend(v);
            } else if let Some(img) = s.picture.as_ref().filter(|_| s.file().is_some()) {
                // A file's thumbnail stands where the icon stood.
                let scale = (160. / img.width as f32).min(84. / img.height as f32);
                let w = (img.width as f32 * scale).round().max(1.) as u32;
                let h = (img.height as f32 * scale).round().max(1.) as u32;
                q.push(of_row(
                    629 - w / 2,
                    188 - h / 2,
                    Node::leaf(
                        w,
                        h,
                        Paint::Image {
                            width: img.width,
                            height: img.height,
                            bgra: img.pixels.clone(),
                        },
                    )?
                    .keyed(PICTURE + 3)
                    .entering(enter),
                )?);
            } else if let Some((g, file_tools::Stills(two))) =
                s.task.as_ref().and_then(|task| task.stills.as_ref())
            {
                // Where the icon stood: the first and the last picture that stay.
                for (i, (ms, img)) in two.iter().enumerate() {
                    let scale = (160. / img.width as f32).min(84. / img.height as f32);
                    let w = (img.width as f32 * scale).round().max(1.) as u32;
                    let h = (img.height as f32 * scale).round().max(1.) as u32;
                    let x = 545 + i as u32 * 168;
                    let key = PICTURE + 1024 + *g as usize * 4 + i;
                    let picture = Paint::Image {
                        width: img.width,
                        height: img.height,
                        bgra: img.pixels.clone(),
                    };
                    q.push((
                        x - w / 2,
                        172 - h / 2,
                        Node::leaf(w, h, picture)?.keyed(key),
                    ));
                    let time = label(&clock(*ms), 12., 500, 160, t.muted)?;
                    q.push((x - time.size().0 / 2, 220, time.keyed(key + 2)));
                }
            } else if let Some(img) = s.app_icon(row) {
                q.push(of_row(
                    589,
                    148,
                    logo(img, 80, Some(tone))?
                        .keyed(face("logo"))
                        .entering(enter),
                )?);
            } else if card {
                q.push((489, 136, qr_card(ui, s, t, row)?));
            } else if let Some(earth) = earth {
                let place = [629 - EARTH_SIDE / 2, 124, EARTH_SIDE, EARTH_SIDE];
                targets.push(EARTH);
                areas.push((EARTH, place));
                q.push((place[0], place[1], earth.picture()?));
            } else {
                let icon = ui.symbol(row.icon(), 43., 0xffffffff)?;
                q.push(of_row(
                    590,
                    149,
                    rect(78, 78, 21., glass_sys::tint::hue(t.accent, 0xff6c7079))?
                        .continuous(true)
                        .keyed(face(&row.icon().to_string()))
                        .leaving(UNDER)
                        .with_children(vec![(
                            39 - icon.size().0 / 2,
                            39 - icon.size().1 / 2,
                            icon.keyed(face("sign")),
                        )])?,
                )?);
            }
            // A meaning shows its word as the title and the meaning below the action.
            let (title, meaning) = match &row.target {
                Target::Define(word) => (word, Some(row.title.as_str())),
                _ => (
                    &row.title,
                    s.task.as_ref().and_then(|task| task.tool.warning()),
                ),
            };
            let note = match row.target {
                Target::Reminder(..) | Target::Note(_) if row.stale => {
                    "Couldn't save. Press Enter to retry"
                }
                _ => row.note.as_str(),
            };
            // What a restart would cut off stands under "Press Ctrl + Enter".
            let (note, running) = note.split_once('\n').unwrap_or((note, ""));
            for (j, line) in wrap(running, 48, 2).iter().enumerate() {
                let line = label(line, 12., 500, 334, t.ink)?;
                let x = 629 - line.size().0 / 2;
                q.push((x, 297 + j as u32 * 16, line.keyed(ROW_PANE + 4 + j)));
            }
            // A date's number stands large, and counts up here too.
            let number = match (&row.target, &s.dated) {
                (Target::Day, Some(dated)) => {
                    (s.number(ui, 30., t.ink)?).map(|n| (n, dated.head.as_str()))
                }
                _ => None,
            };
            let numbered = number.is_some();
            if let Some((n, head)) = number {
                let head_node = label(head, 30., 600, 220, t.ink)?;
                let (a, b) = (n.size().0, head_node.size().0);
                let x = 629 - (a + 9 + b) / 2;
                // (`echo` alone does not wait for the words of the row before)
                let head = echo(head_node, content_key(ICON, BIG, head)).entering(enter);
                q.push((x, 238, echo(n, NUMBER + 1).entering(enter)));
                q.push((x + a + 9, 238, head));
            }
            let title = match (&row.target, &s.dated) {
                (Target::Day, Some(dated)) => &dated.head,
                _ => title,
            };
            // The words under the picture change with it, never over each other.
            for (part, y, v, z, c) in [
                (1021, words, title.as_str(), 20., t.ink),
                (
                    1020,
                    words + 35,
                    note,
                    13.,
                    if row.stale {
                        if t.light { 0xff934d00 } else { 0xffffbd52 }
                    } else {
                        t.muted
                    },
                ),
            ]
            .into_iter()
            .filter(|v| !own && !card && !(numbered && v.0 == 1021))
            {
                let a = label(v, z, 600, 334, c)?;
                let wide = a.size().0.max(334);
                let a = a.fixed_width(wide, Align::Center)?;
                let a = match row.target.echoes() {
                    // One line that says something else: it moves down for the globe with the
                    // buttons under it, never through them.
                    true => echo(a, ROW_PANE + 7 + (part - 1020)).entering(enter),
                    false => a
                        .keyed(content_key(ICON, part, &format!("{v}{who}")))
                        .entering(enter)
                        .leaving(leave),
                };
                q.push((629 - wide / 2, y, a))
            }
            // A card takes the room above; its one action stands under it.
            let first = match (card, earth) {
                (true, _) => CARD_ACTION,
                (_, Some(_)) => EARTH_ACTION,
                _ => ACTIONS,
            };
            q.push((
                463,
                first - 9,
                rect(332, 1, 0., t.faint)?.keyed(ROW_PANE + 3),
            ));
            if row.target == Target::Colour && !s.colours.is_empty() {
                let shown = (s.hover.filter(|id| COLOURS.contains(id)))
                    .and_then(|id| s.colours.get(id - COLOURS.start));
                let line = shown.map_or("Last colours".into(), |c| cards::hex(*c));
                let line = label(&line, 13., 600, 334, t.muted)?;
                q.push((463, 390, echo(line, content_key(ICON, 1019, &who))));
                for (i, c) in s.colours.iter().enumerate() {
                    let (id, x) = (COLOURS.start + i, 463 + i as u32 * CHIP_STEP);
                    let chip = colour_chip(*c)?
                        .keyed(id)
                        .accessible(&cards::hex(*c), glass_ui::Role::Button);
                    targets.push(id);
                    areas.push((id, [x, 416, CHIP, CHIP]));
                    q.push((x, 416, chip));
                }
            }
            // Under the rows: it lies on none of their words.
            let under = q.len();
            for (i, (title, key)) in (s.actions().iter())
                .enumerate()
                .filter(|(_, a)| !MENU_ONLY.contains(&a.0))
                // Five fit: "Open with" gives its place to the tools and stays in the menu.
                .filter(|(_, a)| !(s.tools_on && a.0 == OPEN_WITH))
            {
                let hint = label(key, 12., 500, 138, t.muted)?;
                let wide = hint.size().0.max(138);
                let hint = hint.fixed_width(wide, Align::End)?;
                let title = label(title, 14., 500, 185, t.ink)?;
                let room = title.size().0.max(185);
                let title = title.fixed_width(room, Align::Start)?;
                let body = vec![
                    (9, 5, title.keyed(ROW_PANE + 20 + i)),
                    (335 - wide, 7, hint.keyed(ROW_PANE + 40 + i)),
                ];
                let y = first + i as u32 * ACTION;
                targets.push(30 + i);
                areas.push((30 + i, [455, y, 347, ACTION - 2]));
                if s.hover == Some(30 + i) {
                    let fill = rect(347, ACTION - 2, 8., t.control)?.keyed(ROW_PANE + 6);
                    q.insert(under, (455, y, hover_fill(fill)));
                }
                q.push((
                    455,
                    y,
                    rect(347, ACTION - 2, 8., if i == 0 { t.control } else { 0 })?
                        .keyed(30 + i)
                        .leaving(QUICK)
                        .with_children(body)?,
                ));
            }
            for (j, line) in meaning
                .map(|m| wrap(m, 46, 5))
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                let line = label(line, 14., 400, 334, t.ink)?.keyed(ROW_PANE + 60 + j);
                q.push((463, 394 + j as u32 * 21, line));
            }
        }
        if !q.is_empty() {
            let (x0, y0) = (437, 113);
            let q = q.into_iter().map(|(x, y, n)| (x - x0, y - y0, n)).collect();
            p.push((
                x0,
                y0,
                Node::leaf(W - x0, H - y0, Paint::Empty)?
                    .keyed(pane)
                    .entering(Appear {
                        offset: [0., if s.look { 4. } else { 8. }],
                        scale: 1.,
                        ms: 180.,
                        ..Appear::ENTER
                    })
                    .with_children(q)?,
            ));
        }
    }
    if let Some(spot) = spot.filter(|_| s.menu.is_none()) {
        p.extend(s.lift_layers(ui, t, spot, &mut targets, &mut areas)?);
    }
    if let Some(menu) = s.menu.as_ref().filter(|_| expanded) {
        let [x, y] = menu.xy;
        let opens = |i: usize| {
            (menu.tools.as_ref()).is_some_and(|m| matches!(m.rows.get(i), Some(Pick::Group(_))))
        };
        p.push((x, y, sheet(ui, *t, &menu.names, MENU, menu.hover, opens)?));
        // Open, only its rows answer; a click anywhere else on the glass closes it.
        targets = vec![HEAD];
        let rows =
            (0..menu.names.len()).map(|i| (MENU + i, [x + 4, y + 4 + i as u32 * 36, 194, 36]));
        targets.extend(rows.clone().map(|r| r.0));
        areas = rows.collect();
    }
    let plate = rect(W, h, 24., t.tint())?
        .material(Material {
            active: true,
            wash: t.wash,
            squircle: true,
            frosted: t.frosted,
        })
        .keyed(HEAD)
        .with_children(p)?;
    areas.push((HEAD, [0, 0, W, h]));
    Ok(View {
        tree: Node::leaf(W, H, Paint::Empty)?
            .transparent()
            .with_children(vec![(0, 0, plate)])?,
        targets,
        areas,
        caret,
        caret_key,
        rows: faced,
        spot,
    })
}

/// The code's side on its card, and the card.
const CODE: u32 = 232;
const CARD_W: u32 = 280;
const CARD_H: u32 = 292;
const CARD_ACTION: u32 = 446;
/// A kept colour's chip, and from one to the next.
pub(crate) const CHIP: u32 = 32;
pub(crate) const CHIP_STEP: u32 = 40;
/// A round chip of this colour with a light edge.
pub(crate) fn colour_chip(rgb: u32) -> Result<Node> {
    Ok(Node::leaf(
        CHIP,
        CHIP,
        Paint::Rect {
            argb: 0xff000000 | rgb,
            radius: CHIP as f32 / 2.,
            border: Some(0x99ffffff),
        },
    )?)
}
/// The QR card: its front says what it is; once its code is there, the back holds it.
fn qr_card(ui: &Ui, s: &State, t: &Theme, row: &Row) -> Result<Node> {
    let centred = |y: u32, n: Node| ((CARD_W - n.size().0.min(CARD_W)) / 2, y, n);
    let sign = ui.symbol(row.icon(), 43., 0xffffffff)?;
    let sign = rect(78, 78, 21., glass_sys::tint::hue(t.accent, 0xff6c7079))?
        .continuous(true)
        .with_children(vec![(39 - sign.size().0 / 2, 39 - sign.size().1 / 2, sign)])?;
    let mut front = vec![centred(36, sign)];
    // (28 letters of this size are at most the card's width)
    for (i, line) in wrap(&row.title, 28, 3).iter().enumerate() {
        let line = ui.label(line, 17., 600, CARD_W - 24, false, t.ink)?;
        front.push(centred(136 + i as u32 * 25, line));
    }
    let note = ui.label(
        &row.note,
        13.,
        600,
        CARD_W - 24,
        false,
        match (row.stale, t.light) {
            (true, true) => 0xff934d00,
            (true, false) => 0xffffbd52,
            _ => t.muted,
        },
    )?;
    front.push(centred(228, note));
    let plate = rect(CARD_W, CARD_H, 24., t.tint())?
        .keyed(CARD)
        .material(Material {
            active: true,
            wash: t.wash,
            squircle: true,
            frosted: t.frosted,
        });
    let Some(card) = s.card.as_ref().filter(|c| c.target == row.target) else {
        let side = Node::leaf(CARD_W, CARD_H, Paint::Empty)?
            .keyed(SIDES[0])
            .entering(Appear::NONE)
            .leaving(Appear::NONE)
            .with_children(front)?;
        return Ok(plate.with_children(vec![(0, 0, side)])?);
    };
    // White to the edge of the code: a camera needs it, whatever the glass lies on.
    let sheet = rect(CODE + 8, CODE + 8, 12., 0xffffffff)?.with_children(vec![(
        4,
        4,
        card.code.clone(),
    )])?;
    let hint = ui.label("Scan with your phone", 14., 600, CARD_W - 24, false, t.ink)?;
    let back = Node::leaf(CARD_W, CARD_H, Paint::Empty)?
        .with_children(vec![centred(20, sheet), centred(264, hint)])?;
    Ok(plate
        .with_children(front)?
        .faces(Some(SIDES[0]), (SIDES[1], back))?)
}
/// The window keeps its grown size: while only the field shows, clicks below it must reach
/// what is underneath. A window region also hides what is outside, so it goes on only once a
/// shrink has landed.
fn clicks(host: &glass_ui::Host, tall: bool) -> Result<()> {
    let bar: &[[u32; 4]] = if tall { &[] } else { &[[0, 0, W, 68]] };
    Ok(host.hit_area(bar)?)
}
/// Greedy word wrap into at most `lines` lines of about `width` characters; "…" if cut.
fn wrap(text: &str, width: usize, lines: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for word in text.split_whitespace() {
        let fits = out
            .last()
            .is_some_and(|l| l.chars().count() + 1 + word.chars().count() <= width);
        if fits && let Some(l) = out.last_mut() {
            l.push(' ');
            l.push_str(word)
        } else if out.len() == lines {
            out[lines - 1].push('…');
            break;
        } else {
            out.push(word.into())
        }
    }
    out
}
/// Open like a window: scale 0.96 on the snappy spring while fading in 160 ms.
fn open(host: &glass_ui::Host, m: Motion) -> Result<()> {
    host.seed(HEAD, if m.instant || m.fade { 1. } else { 0.96 }, 0.)?;
    host.anchored(HEAD, [0.5, 0.5])?.press(1., m)?;
    host.ease(HEAD, "Opacity", 1., 160., Curve::Out, m)?;
    Ok(())
}
/// `--motion-frames`: Spotlight (fixture index, not focused) opens, types 12 keys
/// 120 ms apart and closes on screen; WGC of its own window only.
pub fn frames(dir: &std::path::Path) -> Result<Vec<String>> {
    use std::time::Instant;
    let ui = Ui::new()?;
    let t = Theme::new(0x182233, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let mut s = sample();
    s.edit("");
    let mut view = draw(&ui, &s, &t)?;
    // A preview host: never takes focus, clicks pass through to the desktop.
    let mut host = ui.host(Kind::Panel, &view.tree, preview::display().percent, true)?;
    let area = glass_sys::desktop::work_area()?;
    host.place(
        [
            area.left + (area.right - area.left - (W as f32 * host.scale()) as i32) / 2,
            area.top + ((area.bottom - area.top - (H as f32 * host.scale()) as i32) / 3).max(0),
        ],
        24.,
        0,
    )?;
    // WGC needs a shown window: show it clear, then start capturing and open.
    host.seed(HEAD, 0.96, 0.)?;
    host.show_inactive()?;
    let mut rec = crate::frames::Rec::new(&host)?;
    rec.run(100)?;
    rec.report("")?;
    let mut out = vec![];
    let start = Instant::now();
    open(&host, m)?;
    view.blink(&host, true)?;
    rec.handled(start);
    rec.run(450)?;
    out.push(rec.report("spotlight open")?);
    let mut prior = 0;
    for c in "studio brief".chars() {
        let start = Instant::now();
        s.edit(&c.to_string());
        view = draw(&ui, &s, &t)?;
        host.animate_tree(view.tree.clone(), m)?;
        view.blink(&host, true)?;
        follow_bar(&host)?;
        for i in s.seen().filter(|i| *i >= prior) {
            if let Some(row) = view.row(s.slot(i)) {
                come_in(&host, row, i - prior, m)?
            }
        }
        prior = s.rows.len();
        rec.handled(start);
        rec.run(120)?;
    }
    rec.run(400)?;
    out.push(rec.report("spotlight typing (12 keys, 120 ms apart)")?);
    rec.shot(&host, HEAD, &dir.join("spotlight-results.png"))?;
    rec.report("")?;
    let done = host.batched(|h| h.transition(HEAD, CLOSE, true, m))?;
    rec.until(&done)?;
    out.push(rec.report("spotlight close")?);
    host.park();
    Ok(out)
}
/// Close like a window: 110 ms fade to 0.98 on the leave curve, then the caller parks.
const CLOSE: Appear = Appear {
    ms: 110.,
    scale: 0.98,
    ..Appear::EXIT
};
fn close(host: &mut glass_ui::Host, input: &mut Input, m: Motion) -> Result<()> {
    let done = host.batched(|h| h.transition(HEAD, CLOSE, true, m))?;
    crate::settle(host, input, done)
}
fn theme(prefs: &str, tone: u32) -> Theme {
    Theme::new(
        tone,
        bar::config::color(get(prefs, "glass_colour").unwrap_or_default()),
        get(prefs, "glass_material") == Some("frosted"),
    )
}
#[test]
fn spotlight_theme_follows_the_saved_glass() {
    let t = theme("glass_colour = ruby\r\nglass_material=frosted", 0x182233);
    assert_eq!((t.wash, t.frosted), (bar::config::color("ruby"), true));
    assert!(crate::restyled(&theme("", 0x182233), &t));
    assert!(!crate::restyled(&t, &t));
}
/// The theme after a new read behind; `None` while dark or light stays as it is.
fn turned(t: &Theme, tone: glass_ui::Tone) -> Option<Theme> {
    let next = Theme::new(tone.ground(), t.wash, t.frosted);
    (next.light != t.light).then_some(next)
}
#[test]
fn a_new_read_turns_the_theme_only_when_the_tone_changes() {
    let t = theme("glass_colour = ruby\r\nglass_material=frosted", 0xcccccc);
    let next = turned(&t, glass_ui::Tone::Dark).expect("dark now");
    assert!(!next.light && (next.wash, next.frosted) == (t.wash, t.frosted));
    assert!(turned(&t, glass_ui::Tone::Light).is_none());
}
fn settings() -> String {
    glass_sys::settings_text()
}
use glass_sys::quick::value as get;
/// Whether Spotlight goes away: a press elsewhere or the front lost, but never while the
/// clipboard history or emoji panel has the front. `lost` stays set once the panel took the
/// front, so it only counts while Spotlight has not got it back (`active`).
fn leaves(
    pressed: bool,
    lost: bool,
    active: impl FnOnce() -> bool,
    panel: impl FnOnce() -> bool,
) -> bool {
    (pressed || (lost && !active())) && !panel()
}
/// Win+V and Win+. are one Windows program's window.
fn input_panel_front() -> bool {
    let Ok(root) = std::env::var("SystemRoot") else {
        return false;
    };
    let host =
        format!(r"{root}\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\TextInputHost.exe");
    // shortcut: asks for the front program through the game path test (this crate has no
    // Win32, and games by folder are taken back out); a named glass-sys helper when next there.
    glass_sys::desktop::game_foreground_with(&[host])
        && !glass_sys::desktop::game_foreground_with(&[])
}
/// The id "Keep in Dock" pins for an app.
/// The program, else the Store id; None for what a pin could not start again as it is
/// (a shortcut with arguments, a known-folder id).
pub(crate) fn dock_id(launch: &Launch, (exe, args): (&str, &str)) -> Option<String> {
    if matches!(launch, Launch::Fixture) {
        return None;
    }
    if args.is_empty() && exe.ends_with(".exe") && std::path::Path::new(exe).is_absolute() {
        return Some(exe.into());
    }
    match launch {
        Launch::AppId(id) if !id.contains('\\') => Some(id.clone()),
        _ => None,
    }
}
/// The shared game gate, hand-added games included: never open or stay over one.
fn game_on(fullscreen: &mut glass_sys::desktop::Fullscreen) -> Result<bool> {
    Ok(fullscreen.active(&glass_sys::desktop::owner_games())?)
}
fn sample() -> State {
    State {
        index: Arc::new(Index::named_fixture(&[
            "Studio",
            "Studio Camera",
            "Studio Notes",
            "Studio Timer",
            "Studio Recorder",
        ])),
        web: true,
        windows_on: true,
        reminders_on: true,
        note_on: true,
        pages_on: true,
        tools_on: true,
        ..Default::default()
    }
}
enum Ready {
    Unavailable,
    Paused,
    Index(Arc<Index>, Vec<u32>),
    Rates(spotlight::Rates),
}
fn recent_file() -> Option<std::path::PathBuf> {
    Some(
        std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("GlassV2/Spotlight/recent"),
    )
}
/// The program file behind an app: its shortcut or program, or the program its Start entry
/// runs (a desktop app with its own id). None for Store apps.
pub(crate) fn app_file(app: &glass_sys::catalog::App) -> Option<std::path::PathBuf> {
    match &app.launch {
        Launch::File(p) => Some(p.clone()),
        Launch::AppId(_) => {
            if let Some(shortcut) = app.matched_shortcut() {
                return Some(shortcut.to_owned());
            }
            let exe = app.identity().0;
            let p = std::path::Path::new(exe);
            (exe.ends_with(".exe") && p.is_absolute()).then(|| p.to_owned())
        }
        Launch::Fixture => None,
    }
}
/// What "Run as administrator" starts: the program itself when the entry passes no arguments
/// (so ModePicker's always-admin list matches it), else the shortcut, which keeps them.
pub(crate) fn admin_target(app: &glass_sys::catalog::App) -> Option<std::path::PathBuf> {
    let (exe, args) = app.identity();
    if args.is_empty() && exe.ends_with(".exe") && std::path::Path::new(exe).is_absolute() {
        return Some(exe.into());
    }
    let p = app_file(app)?;
    (p.is_absolute()
        && p.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case("lnk") || (args.is_empty() && e.eq_ignore_ascii_case("exe"))
        }))
    .then_some(p)
}
#[test]
#[ignore = "Read-only current Windows catalog, aggregate counts only"]
fn real_admin_targets() {
    use glass_sys::catalog::{Update, start_index};
    let rx = start_index().expect("catalog");
    let mut count = 0;
    for update in rx {
        if let Update::Indexed(index) = update {
            let mut eligible = 0;
            let mut shortcuts = 0;
            let mut stale = 0;
            let mut native = 0;
            for app in index.apps() {
                count += 1;
                if let Some(target) = admin_target(app) {
                    assert!(target.is_absolute());
                    let link = target
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
                    assert!(link || app.identity().1.is_empty());
                    if link {
                        shortcuts += 1;
                    }
                    if !target.is_file() {
                        stale += 1;
                    }
                    eligible += 1;
                } else if let Launch::AppId(id) = &app.launch
                    && glass_sys::app_actions::registered_admin(id, false)
                {
                    native += 1;
                }
            }
            println!(
                "catalog={count} eligible={eligible} shortcuts={shortcuts} native={native} stale={stale}"
            );
            assert!(eligible > 0);
            break;
        }
    }
    assert!(count > 0);
}
/// 0 open, 1 open file location, 2 run as administrator, 3 uninstall.
pub(crate) fn app_action(app: &glass_sys::catalog::App, action: u8) -> Result<()> {
    let done = match (action, app_file(app)) {
        (1, Some(f)) => shell::reveal(&f),
        (2, _) => {
            let sent = if let Some(target) = admin_target(app) {
                glass_sys::app_actions::run_as_admin(&target)
            } else if let Launch::AppId(id) = &app.launch {
                std::env::current_exe().is_ok_and(|p| {
                    std::process::Command::new(p.with_file_name("ModePickerV2.exe"))
                        .args(["--glass-registered", id])
                        .spawn()
                        .is_ok()
                })
            } else {
                false
            };
            if !sent {
                glass_sys::app_actions::admin_notice(true);
            }
            sent
        }
        _ => shell::launch(app, action),
    };
    if done {
        Ok(())
    } else {
        Err("shell action unavailable".into())
    }
}
pub(crate) fn token(app: &glass_sys::catalog::App) -> u64 {
    let (a, b) = app.identity();
    token_of(a, b)
}
fn token_of(a: &str, b: &str) -> u64 {
    a.bytes()
        .chain([0])
        .chain(b.bytes())
        .fold(0xcbf29ce484222325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        })
}
pub(crate) fn recent() -> Vec<u64> {
    recent_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
        .lines()
        .take(40)
        .filter_map(|s| s.parse().ok())
        .collect()
}
pub(crate) fn record(app: &glass_sys::catalog::App) {
    use std::fmt::Write;
    let Some(file) = recent_file() else { return };
    let mut text = format!("{}\n", token(app));
    for id in recent().into_iter().take(39) {
        let _ = writeln!(text, "{id}");
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, text);
}
fn workers(online: bool) -> mpsc::Receiver<Ready> {
    let (tx, rx) = mpsc::channel();
    let a = tx.clone();
    let wake = preview::wake();
    std::thread::spawn(move || {
        for _ in 0..2 {
            let Ok(stream) = glass_sys::catalog::start_index() else {
                continue;
            };
            for change in stream {
                let index = match change {
                    glass_sys::catalog::Update::Indexed(index) => index,
                    glass_sys::catalog::Update::Paused => {
                        if a.send(Ready::Paused).is_err() {
                            return;
                        }
                        wake();
                        continue;
                    }
                    _ => continue,
                };
                let history = recent();
                let usage = index
                    .apps()
                    .iter()
                    .map(|app| {
                        let id = token(app);
                        history.iter().filter(|v| **v == id).count() as u32
                    })
                    .collect();
                let _ = a.send(Ready::Index(index, usage));
                wake();
                return;
            }
        }
        let _ = a.send(Ready::Unavailable);
        wake();
    });
    let wake = preview::wake();
    std::thread::spawn(move || {
        if let Some(root) = std::env::var_os("LOCALAPPDATA") {
            let dir = std::path::PathBuf::from(root).join("GlassV2/Spotlight");
            let rates = spotlight::Rates::load(&dir, now(), online, glass_sys::agenda::daily_rates);
            let _ = tx.send(Ready::Rates(rates));
            wake();
        }
    });
    rx
}
pub fn run(watch: Option<std::sync::Arc<preview::Surface>>) -> Result<()> {
    let fixture = watch.is_none();
    let mut fullscreen = glass_sys::desktop::Fullscreen::default();
    if game_on(&mut fullscreen)? {
        return Ok(());
    }
    let watch = match watch {
        Some(w) => w,
        None => {
            let Some(w) = preview::Surface::open("spotlight", true)? else {
                return Ok(());
            };
            std::sync::Arc::new(w)
        }
    };
    // A big panel: one still picture behind the glass, taken as it opens.
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::PANEL));
    let mut glass = glass_sys::tint::generation();
    let ui = Ui::new()?;
    let prefs = if fixture { String::new() } else { settings() };
    let read = |k: &str| get(&prefs, k);
    let mut t = theme(&prefs, glass_ui::Tone::windows().ground());
    let mut m = Motion::current(Preset::Snappy, "spotlight", read);
    let mut s = if fixture {
        sample()
    } else {
        State {
            indexing: true,
            live: true,
            currency: shell::regional_currency(),
            hour24: preview::clock_24h(),
            month_first: glass_sys::dates::month_first(),
            favorites: read("spotlight_favorites")
                .unwrap_or_default()
                .split(';')
                .filter_map(|v| v.parse().ok())
                .take(3)
                .collect(),
            ..Default::default()
        }
    };
    let mut changes = (!fixture)
        .then(|| glass_sys::catalog::Changes::new(preview::wake()).ok())
        .flatten();
    let mut ready = (!fixture).then(|| {
        workers(!matches!(
            read("spotlight_rates"),
            Some("0" | "false" | "off")
        ))
    });
    let mut away = crate::Away::new();
    'mount: loop {
        let mut view = draw(&ui, &s, &t)?;
        let mut host = ui.host(Kind::Panel, &view.tree, 0, false)?;
        let area = glass_sys::desktop::work_area()?;
        // The grown glass, in pixels: the bar is its top.
        let at = {
            let [w, h] = [W, H].map(|v| (v as f32 * host.scale()) as i32);
            [
                area.left + (area.right - area.left - w) / 2,
                area.top + ((area.bottom - area.top - h) / 3).max(0),
                w,
                h,
            ]
        };
        host.place([at[0], at[1]], 24., 0)?;
        host.regions(&view.areas)?;
        let mut input = Input::default();
        input.search_keys();
        input.report_moves(true);
        let _key = fixture.then(|| shell::Shortcut::register(host.hwnd()));
        loop {
            // A pre-warm only mounts (never shown) and waits parked for the first real open.
            let focus = if watch.take_warm() {
                None
            } else {
                // Re-read reduce motion, power and the speed/style settings on every open.
                let now_prefs = if fixture { String::new() } else { settings() };
                if !fixture {
                    let installed = glass_sys::friday_link::installed_companion().is_some();
                    s.refresh_providers(&now_prefs, installed);
                    s.grab = glass_sys::companion::installed().is_some();
                    // Dark or light from what is behind it, before the first frame; a
                    // kept-ready Spotlight follows the saved glass too.
                    let tone = glass_ui::tone_at(at, host.scale()).ground();
                    let next = theme(&now_prefs, tone);
                    let moved = glass != glass_sys::tint::generation();
                    let plain = !glass_sys::desktop::window_under(at);
                    let bared = std::mem::replace(&mut s.plain, plain) != plain;
                    if moved || bared || crate::restyled(&t, &next) {
                        glass = glass_sys::tint::generation();
                        t = next;
                        view = draw(&ui, &s, &t)?;
                        host.set_tree(view.tree.clone())?;
                        host.regions(&view.areas)?;
                    }
                }
                m = Motion::current(Preset::Snappy, "spotlight", |k| get(&now_prefs, k));
                (s.scale, s.still) = (host.scale(), m.fade || m.instant);
                // Opened by a file tool that needs a word or a yes.
                if !fixture && let Some((tool, files)) = names::take() {
                    s.begin(tool, files);
                    view = draw(&ui, &s, &t)?;
                    host.set_tree(view.tree.clone())?;
                    host.regions(&view.areas)?;
                }
                // Control Center's button on the hotspot's tile.
                if !fixture && phone_qr::take_hotspot() {
                    s.selected = true;
                    s.edit("qr hotspot");
                    view = draw(&ui, &s, &t)?;
                    host.set_tree(view.tree.clone())?;
                    host.regions(&view.areas)?;
                }
                // Words said into the hold-to-speak key, waiting for this opening.
                if !fixture && let Some(words) = shell::take_said() {
                    s.selected = true;
                    s.edit(&words);
                    view = draw(&ui, &s, &t)?;
                    host.set_tree(view.tree.clone())?;
                    host.regions(&view.areas)?;
                }
                if !fixture {
                    s.front = glass_sys::desktop::front_window();
                }
                clicks(&host, s.tall())?;
                // (the next change is judged against what this opening shows)
                s.stood = s.stands();
                open(&host, m)?;
                view.blink(&host, true)?;
                follow_bar(&host)?;
                crate::mark(0, 1);
                let focus = host.show_menu()?;
                crate::shown(0);
                if !fixture {
                    away.open(Some(host.hwnd().0 as isize));
                }
                Some(focus)
            };
            let mut high = None;
            // The read behind the glass already judged (`Host::tone_behind`).
            let mut judged = None;
            // This window is kept out of recordings while it may show the hotspot's code.
            let mut hidden = false;
            if !fixture && s.wants_hotspot() {
                s.asked = Some(ask_hotspot(false));
            }
            let (requests, found) = file_worker(fixture);
            let (looks, pictures) = file_worker(fixture);
            // Its own worker: the find worker's debounce would swallow icon requests.
            // Pending requests belonged to the old worker. Retry missing logos
            // once per opening, never on a redraw loop.
            s.icons.retain(|_, img| img.is_some());
            let (logos, logo_found) = file_worker(fixture);
            for (k, launch) in s.wanted_icons() {
                let _ = logos.send(Request::Icon(k, launch));
            }
            if s.wants_windows(focus.is_some(), fixture) {
                let _ = logos.send(Request::Windows);
            }
            let (defines, meanings) = file_worker(fixture);
            let mut sent = 0;
            // Opened by a tool: nothing has changed yet that would ask for the clip's two ends.
            if let Some(ask) = s.wanted_stills() {
                sent = s.revision;
                let _ = looks.send(ask);
            }
            let mut looking = None;
            // The copied picture whose larger form was asked for.
            let mut previewed = None;
            // The rows on screen: the list's, and those kept at the end.
            let (mut prior, mut tail) = (0, 0);
            let mut chip = 0;
            let mut raised =
                (focus.is_some() && s.pick < s.rows.len()).then(|| view.face(s.slot(s.pick)));
            if let Some(id) = raised {
                lift(&mut host, id, true, m)?;
            }
            // The row that is picked on screen.
            let mut shown = s.pick;
            let mut pressed = None;
            // The converter's swaps so far: its arrows turn half round each time.
            let mut swaps = 0;
            // The glass shrinking back to the bar: its click area follows once it lands.
            let mut shrinking: Option<glass_ui::Done> = None;
            let mut tall = s.tall();
            // A file's card on its way back to its row, and whether one was dropped in an app.
            let mut carried: Option<carry::Card> = None;
            let mut dropped = false;
            while let Some(focus) = &focus {
                if shrinking.as_ref().is_some_and(glass_ui::Done::finished) {
                    shrinking = None;
                    clicks(&host, false)?;
                }
                if carried.as_ref().is_some_and(carry::Card::gone) {
                    carried = None;
                }
                let event = input.poll(&mut host, &view.targets)?;
                // The slider moved: redrawn below, or on the next pass if this one ends early.
                let now_glass = glass_sys::tint::generation();
                let mut dirty = glass != now_glass;
                if dirty {
                    t = Theme::new(t.tone, t.wash, t.frosted);
                }
                if event.is_none() {
                    if changes
                        .as_mut()
                        .is_some_and(glass_sys::catalog::Changes::changed)
                    {
                        s.indexing = true;
                        ready = Some(workers(!matches!(
                            read("spotlight_rates"),
                            Some("0" | "false" | "off")
                        )));
                    }
                    dirty |= s.hotspot_said();
                    dirty |= s.desk_poll();
                    dirty |= s.text_poll(&mut input, host.scale())?;
                    if view.spot.is_some() {
                        dirty |= s.lift.poll(&mut host, LIFT, PICTURE, m)?;
                    }
                    let was = s.targets();
                    for result in found
                        .try_iter()
                        .chain(pictures.try_iter())
                        .chain(logo_found.try_iter())
                        .chain(meanings.try_iter())
                    {
                        if let Found::Hits(g, _) = result {
                            s.settled = g
                        }
                        dirty |= s.accept(result);
                    }
                    s.came_late(was);
                    if let Some(rx) = &ready {
                        for change in rx.try_iter() {
                            match change {
                                Ready::Paused => s.paused = true,
                                Ready::Unavailable => {
                                    s.paused = false;
                                    s.indexing = false;
                                }
                                Ready::Index(index, usage) => {
                                    s.paused = false;
                                    s.indexing = false;
                                    s.index = index;
                                    s.usage = usage;
                                }
                                Ready::Rates(rates) => {
                                    dirty |= s.refresh_rates(rates);
                                    continue;
                                }
                            }
                            s.refreshed();
                            dirty = true;
                        }
                    }
                }
                if matches!(event, Some(Event::Hover(_)))
                    && let Ok(icon) = logo_found.try_recv()
                {
                    dirty |= s.accept(icon);
                }
                if watch.stopped() {
                    return Ok(());
                }
                // The speech key, held while Spotlight is up, fills the field; it does not shut it.
                let asked = watch.requested();
                let said = if asked { shell::take_said() } else { None };
                if let Some(words) = &said {
                    s.selected = true;
                    s.edit(words);
                    dirty = true;
                }
                if asked && said.is_none()
                    || s.card_left().is_some_and(|left| left.is_zero())
                    // Not a press in the IME's own list while it composes.
                    || leaves(
                        away.pressed() && !input.composing_search(),
                        focus.lost(),
                        || focus.active(),
                        input_panel_front,
                    )
                    || game_on(&mut fullscreen)?
                    || glass_sys::notifications::sharing()
                {
                    break;
                }
                // The globe goes with the finger; let go, it eases back to its city.
                if let Some(earth) = &mut s.earth {
                    match event {
                        Some(Event::Drag(EARTH, dx, dy)) => {
                            let radius = earth.canvas.radius();
                            earth.globe.drag(dx as f32 / radius, dy as f32 / radius);
                        }
                        Some(
                            Event::Release(_) | Event::Activate(_) | Event::Cancel | Event::Close,
                        ) => drop(earth.globe.release()),
                        _ => {}
                    }
                }
                if let Some(event) = event {
                    let mut action = None;
                    let under = match event {
                        Event::Hover(h) => h,
                        Event::Move(id) => Some(id),
                        _ => None,
                    };
                    // The press springs back on release, wherever the button went up.
                    if matches!(
                        event,
                        Event::Activate(_) | Event::Release(_) | Event::Cancel
                    ) {
                        s.dragging = false;
                    }
                    if matches!(
                        event,
                        Event::Activate(_) | Event::Release(_) | Event::Cancel
                    ) && let Some(id) = pressed.take()
                    {
                        if (TOP..NOTE).contains(&id) {
                            let face = view.face(id - TOP);
                            lift(&mut host, face, raised == Some(face), m)?;
                        } else {
                            host.press(id, false, 1., m)?;
                        }
                    }
                    // The right-click menu takes every event while it is up.
                    if let Some(menu) = s.menu.as_ref() {
                        let rows = MENU..MENU + menu.names.len();
                        let row = |id: usize| rows.contains(&id);
                        // Enter on the marked row is a click on it.
                        let event = match event {
                            Event::Cancel => {
                                let key = input.command().map_or(0, |c| c.0);
                                s.menu_key(key).map_or(event, Event::Activate)
                            }
                            _ => event,
                        };
                        match event {
                            Event::Hover(_) | Event::Move(_) => {
                                if !s.hovered(under, input.position(), dirty) {
                                    continue;
                                }
                            }
                            Event::Press(id) if row(id) => {
                                host.press(id, true, 0.96, m)?;
                                pressed = Some(id);
                                continue;
                            }
                            Event::Activate(id) if row(id) => match s.tool_row(id) {
                                Some(Some((tool, files))) => {
                                    // Busy: the island already shows the job that runs.
                                    if !fixture {
                                        file_tools::start(tool, files, "");
                                    }
                                    break;
                                }
                                Some(None) => {}
                                None => action = s.choose(id),
                            },
                            Event::Release(_) | Event::Character(_) => continue,
                            // `menu_key` moved the mark or closed the menu.
                            Event::Cancel => {}
                            _ => s.menu = None,
                        }
                    } else {
                        match event {
                            // The lifted piece sinks before anything else takes Esc.
                            _ if s.lift_event(
                                event,
                                view.spot,
                                input.position(),
                                &mut host,
                                m,
                                &mut dirty,
                            )? =>
                            {
                                if !dirty {
                                    continue;
                                }
                            }
                            // The pane's buttons spring like the others.
                            Event::Press(id)
                                if id == SWAP_UNITS
                                    || (clips::PASTE_AS..clips::PASTE_AS + 4).contains(&id) =>
                            {
                                host.press(id, true, 0.94, m)?;
                                pressed = Some(id);
                                continue;
                            }
                            // The sliders, switches and chips of the rows and the pane.
                            Event::Press(id) | Event::Drag(id, ..) if id >= LAPTOP => {
                                let x = input.position()[0];
                                let moved = if (CONV..SWAP_UNITS).contains(&id) {
                                    s.sliding = true;
                                    s.drag_to(x)
                                } else if (LAPTOP..CONV).contains(&id) {
                                    s.dragging |= matches!(event, Event::Drag(..));
                                    if matches!(event, Event::Press(_))
                                        && let Some(knob) = s.laptop_knob(id)
                                        && host.press(knob, true, 0.94, m).is_ok()
                                    {
                                        pressed = Some(knob);
                                    }
                                    s.laptop_control(id, x, false)
                                } else {
                                    false
                                };
                                if !moved && !dirty {
                                    continue;
                                }
                            }
                            Event::Release(_) | Event::Cancel if s.sliding => {
                                s.sliding = false;
                                s.release_slider();
                            }
                            Event::Activate(id) if (CONV..SWAP_UNITS).contains(&id) => {
                                if std::mem::take(&mut s.sliding) {
                                    s.release_slider();
                                }
                            }
                            Event::Activate(SWAP_UNITS) => {
                                s.swap_units();
                                swaps += 1;
                                // (no arrows: the card left with this press)
                                let _ = host.half_turns(convert::SWAP_ARROWS, swaps, m);
                                s.hop_numbers(&host, m);
                            }
                            Event::Activate(id) if (LAPTOP..CONV).contains(&id) => {
                                s.laptop_control(id, input.position()[0], true);
                            }
                            Event::Activate(id)
                                if (clips::PASTE_AS..clips::PASTE_AS + 4).contains(&id) =>
                            {
                                s.paste_clip_as(id - clips::PASTE_AS)
                            }
                            Event::Activate(id) if s.number_of(id).is_some() => {
                                let text = s.number_of(id).and_then(|side| s.converted(side));
                                if let Some(text) = text.filter(|_| !fixture) {
                                    glass_sys::app_actions::copy_text(&text);
                                }
                            }
                            Event::Activate(id) if id >= LAPTOP => {}
                            Event::Wheel(_, delta) if s.reading_text().is_some() => {
                                let go = dock::text::Go::Wheel(delta);
                                s.scroll_text(&mut input, go, host.scale(), m)?;
                                // The compositor scrolls: no redraw, new lines come by `text_poll`.
                                if !dirty {
                                    continue;
                                }
                            }
                            Event::Close | Event::Activate(ESC) if s.look => s.look = false,
                            // The code first, Spotlight with the next one.
                            Event::Close | Event::Activate(ESC) if s.turn_back() => {}
                            Event::Close | Event::Activate(ESC) => break,
                            Event::Cancel => {
                                if let Some((key, ctrl, shift)) = input.command() {
                                    match key {
                                        0 => s.marked = shell::composition(host.hwnd(), false),
                                        86 if ctrl => {
                                            if let Some(text) = glass_sys::lyrics_paste::read() {
                                                s.paste(&text)
                                            }
                                        }
                                        1 => {
                                            s.marked.clear();
                                            let text = shell::composition(host.hwnd(), true);
                                            s.edit(&text);
                                            if ctrl {
                                                s.marked = shell::composition(host.hwnd(), false)
                                            }
                                        }
                                        2 => s.marked.clear(),
                                        32 if s.space_looks() => s.look = !s.look,
                                        80 if ctrl && shift => {
                                            action = s.actions().iter().position(|a| a.1 == PIN)
                                        }
                                        33..=36 | 38 | 40 if s.reading_text().is_some() => {
                                            if let Some(go) = dock::text::key(key) {
                                                s.scroll_text(&mut input, go, host.scale(), m)?;
                                            }
                                            if !dirty {
                                                continue;
                                            }
                                        }
                                        67 if ctrl && s.picked_clip().is_some() => s.copy_clip(),
                                        67 | 88 if ctrl => s.copy_query(key == 88, |q| {
                                            !fixture && glass_sys::app_actions::copy_text(q)
                                        }),
                                        13 => action = s.chord(ctrl, shift),
                                        _ => s.navigate(key, ctrl, shift),
                                    }
                                }
                            }
                            Event::Character(unit) if unit >= 32 => {
                                if (0xd800..=0xdbff).contains(&unit) {
                                    high = Some(unit);
                                    continue;
                                }
                                let pair = [high.take().unwrap_or(0), unit];
                                if let Ok(text) =
                                    String::from_utf16(&pair[usize::from(pair[0] == 0)..])
                                {
                                    s.edit(&text)
                                }
                            }
                            Event::Hover(_) | Event::Move(_) => {
                                if !s.hovered(under, input.position(), dirty) {
                                    continue;
                                }
                            }
                            Event::Press(id)
                                if id == ESC
                                    || id == CRUMB
                                    || id >= TOP
                                    || (10..16).contains(&id)
                                    || COLOURS.contains(&id) =>
                            {
                                if id >= TOP {
                                    if view.row(id - TOP).is_some() {
                                        for face in faces(view.face(id - TOP)) {
                                            host.press(face, true, 0.94, m)?;
                                        }
                                    }
                                } else {
                                    host.press(id, true, 0.94, m)?;
                                }
                                pressed = Some(id);
                                continue;
                            }
                            Event::Drag(id, ..) if id >= TOP && pressed == Some(id) => {
                                pressed = None;
                                let face = view.face(id - TOP);
                                lift(&mut host, face, raised == Some(face), m)?;
                                let area = view.areas.iter().find(|a| a.0 == id);
                                let place = area.map(|a| [a.1[0], a.1[1]]).zip(view.row(id - TOP));
                                let load = s.load(id - TOP).filter(|_| !fixture);
                                if let (Some((path, load)), Some((xy, row))) = (load, place) {
                                    let px = |i: usize| (xy[i] as f32 * host.scale()) as i32;
                                    let mut live = carry::Live {
                                        at: [at[0] + px(0), at[1] + px(1)],
                                        ui: &ui,
                                        t: &t,
                                        m,
                                        host: &mut host,
                                        load,
                                        row: [0, RIDE].map(|on| on + part(row, Part::Row)),
                                        card: None,
                                        sliding: None,
                                    };
                                    let end = carry::carry(&mut live, |moved| {
                                        shell::drag_copy(&path, moved)
                                    })?;
                                    let (card, sliding) = (live.card, live.sliding);
                                    if end != carry::End::Never {
                                        // The button came up in the drag, maybe elsewhere.
                                        away.pressed();
                                        input = Input::default();
                                        input.search_keys();
                                        input.report_moves(true);
                                    }
                                    if end == carry::End::Dropped {
                                        carry::put_away(&mut host, &mut input, sliding, m)?;
                                        if let Some(card) = card {
                                            card.settle(&mut host, &mut input)?;
                                        }
                                        dropped = true;
                                        break;
                                    }
                                    carried = card;
                                } else if !dirty {
                                    continue;
                                }
                            }
                            Event::Activate(CRUMB) => s.way = Some(Way::Out),
                            Event::Activate(id) if id >= TOP => action = s.click_row(id - TOP),
                            Event::Activate(id) if (30..40).contains(&id) => {
                                action = Some(s.clicked(id - 30))
                            }
                            Event::Activate(id) if COLOURS.contains(&id) => {
                                let colour = s.colours.get(id - COLOURS.start);
                                if colour.is_some_and(|c| {
                                    !fixture && glass_sys::app_actions::copy_text(&cards::hex(*c))
                                }) {
                                    break;
                                }
                            }
                            Event::Context(id) if id >= TOP => {
                                if let Some(i) = s.meant(id - TOP) {
                                    s.context(i, input.position())
                                }
                            }
                            Event::Activate(17) => {
                                if let Some(word) = s.correction().map(str::to_owned) {
                                    s.selected = true;
                                    s.edit(&word);
                                }
                            }
                            Event::Activate(id) if (10..16).contains(&id) => {
                                s.chip = id - 10;
                                s.update()
                            }
                            Event::Wheel(_, delta) => {
                                if !s.wheel(delta) && !dirty {
                                    continue;
                                }
                            }
                            _ => {
                                if !dirty {
                                    continue;
                                }
                            }
                        }
                    }
                    if let Some(a) = action
                        && s.covered()
                        && s.actions().get(a).is_some_and(|v| v.0 == SHOW_CODE)
                    {
                        s.uncover(
                            || {
                                hidden = shell::keep_from_captures(host.hwnd(), true);
                                hidden
                            },
                            || ask_hotspot(true),
                        );
                    } else if let Some(a) = action
                        && s.actions().get(a).is_some_and(|v| v.0 == COPY_FILE)
                    {
                        if !fixture && let Some(path) = s.file() {
                            let _ = glass_sys::desktop::dock::copy_files(
                                host.hwnd(),
                                &[path.to_path_buf()],
                            );
                        }
                    } else if let Some(a) = action {
                        // Settings' empty glass comes while this panel still fades.
                        if (s.rows.get(s.pick)).is_some_and(|r| r.target.opens_glass_settings()) {
                            host.out_of_reads(true);
                        }
                        if s.activate(a, fixture) {
                            break;
                        }
                    }
                    // Opened by a key: that key's next Enter needs a marked row.
                    if matches!(event, Event::Cancel)
                        && let Some(menu) = s.menu.as_mut()
                    {
                        menu.hover = menu.hover.or(Some(0));
                    }
                    dirty = true;
                }
                if s.pasted(&mut dirty) {
                    break;
                }
                // The lifted piece, pulled far enough, leaves in a real drag.
                if let Some([x, y, ..]) = view.spot
                    && s.lift.ready()
                {
                    let scale = host.scale();
                    let to = |i: usize, v: u32| {
                        at[i] + ((v as f32 - dock::lift::MARGIN as f32) * scale).round() as i32
                    };
                    let corner = [to(0, x), to(1, y)];
                    s.lift.carry(&ui, &mut host, (LIFT, PICTURE), corner, m)?;
                    // The button came up in the drag, maybe elsewhere.
                    away.pressed();
                    input = Input::default();
                    input.search_keys();
                    input.report_moves(true);
                    pressed = None;
                    dirty = true;
                }
                if let Some(way) = s.way.take() {
                    s.turn_page(way, &ui, &mut host, &t, m)?;
                    dirty = true;
                }
                if let Some(dir) = s.unread() {
                    s.reading = Some(walk::ask(dir, fixture));
                }
                dirty |= s.folder_read();
                dirty |= s.turned_back();
                // The page behind changed and was read again: dark or light follows it. Only on a
                // pass of its own: `retone` fades, and would lose a list change's movement.
                let mut toned = false;
                if !fixture
                    && !dirty
                    && event.is_none()
                    && let Some(tone) = host.tone_behind(at, &mut judged)
                    && let Some(next) = turned(&t, tone)
                {
                    (t, toned, dirty) = (next, true, true);
                }
                if dirty {
                    glass = now_glass;
                    if sent != s.revision {
                        sent = s.revision;
                        if matches!(s.chip, 0 | 2 | 3)
                            && !s.query.trim().is_empty()
                            && s.task.is_none()
                            && !s.inside()
                        {
                            let _ = requests.send(Request::Find(sent, s.chip, s.file_query()));
                        }
                        if let Some(ask) = s.wanted_stills() {
                            let _ = looks.send(ask);
                        }
                        if let Some(word) = s.wanted_define() {
                            let _ = defines.send(Request::Define(word));
                        }
                    }
                    for (k, launch) in s.wanted_icons() {
                        let _ = logos.send(Request::Icon(k, launch));
                    }
                    if s.wants_hotspot() && !fixture {
                        s.asked = Some(ask_hotspot(false));
                    }
                    if s.file().is_none() {
                        s.look = false
                    }
                    s.follow();
                    s.stand_bar();
                    s.cover();
                    if !s.look {
                        s.set_down(&mut host, m)?;
                    }
                    let current = s.file().map(|p| (s.revision, s.pick, p.to_owned()));
                    if looking != current {
                        s.set_down(&mut host, m)?;
                        s.picture = None;
                        s.bytes = None;
                        if let Some((g, i, p)) = &current {
                            let _ = looks.send(Request::Look(*g, *i, p.clone()));
                        }
                        looking = current;
                    }
                    let copied = s.picked_clip().and_then(|i| {
                        matches!(i.clip, clips::Clip::Picture { .. }).then_some((s.revision, i.id))
                    });
                    if previewed != copied {
                        if let Some((_, id)) = copied {
                            s.picture = None;
                            let _ = looks.send(Request::Copied(id));
                        }
                        previewed = copied;
                    }
                    s.follow_text(&ui, &host, &mut input)?;
                    let mut pace = s.pace(std::mem::replace(&mut shown, s.pick), m);
                    // A dragged number follows the hand: nothing eases behind it.
                    pace.instant |= s.sliding || s.dragging;
                    view = draw(&ui, &s, &t)?;
                    if !s.marked.is_empty() || input.composing_search() {
                        shell::candidate(
                            host.hwnd(),
                            (view.caret as f32 * host.scale()) as i32,
                            (52. * host.scale()) as i32,
                        );
                    }
                    if toned {
                        host.retone(view.tree.clone(), m)?;
                    } else if s.tall() {
                        shrinking = None;
                        clicks(&host, true)?;
                        host.animate_tree(view.tree.clone(), pace)?;
                    } else if tall {
                        shrinking =
                            Some(host.batched(|h| h.animate_tree(view.tree.clone(), pace))?);
                    } else {
                        host.animate_tree(view.tree.clone(), pace)?;
                    }
                    if let Some(card) = s.card.as_mut().filter(|c| !c.turned) {
                        card.turned = true;
                        let back = !card.closing;
                        let done = host.batched(|h| h.turn_over(CARD, SIDES, back, m))?;
                        card.back = card.closing.then_some(done);
                    }
                    tall = s.tall();
                    let next = (pressed.is_none() && s.menu.is_none() && s.pick < s.rows.len())
                        .then(|| view.face(s.slot(s.pick)));
                    if raised != next {
                        if let Some(old) = raised {
                            lift(&mut host, old, false, m)?;
                        }
                        if let Some(id) = next {
                            lift(&mut host, id, true, m)?;
                        }
                        raised = next;
                    }
                    view.blink(&host, true)?;
                    follow_bar(&host)?;
                    host.regions(&view.areas)?;
                    s.attach_text(&host, &mut input)?;
                    if view.spot.is_some() {
                        s.lift.drawn(&mut host, LIFT, PICTURE, m)?;
                    }
                    // Rows new to this frame rise in; late rows from the worker too.
                    let body = s.body();
                    let (first, kept) = stayed(prior, tail, chip == s.chip);
                    // (what slides in from the side does not rise as well)
                    let slides = s.slide.is_some();
                    if s.reading.is_none() {
                        (s.slide, s.left) = (None, None);
                    }
                    for i in s.seen().filter(|_| !slides) {
                        let n = i - if i < body { 0 } else { body };
                        let old = if i < body { first } else { kept };
                        if let Some(row) = view.row(s.slot(i)).filter(|_| n >= old) {
                            come_in(&host, row, n - old, m)?
                        }
                    }
                    chip = s.chip;
                    (prior, tail) = (body, s.rows.len() - body);
                } else if let Some(earth) = s.turn_earth()? {
                    // The ball changes shape with every angle, so the compositor cannot turn it:
                    // one picture per frame, until it rests.
                    host.replace(EARTH, earth)?;
                    glass_ui::flush_frame()?;
                } else if let Some(changed) = s.count_up() {
                    if changed {
                        s.show_count(&ui, &mut host, &t)?;
                    }
                    glass_ui::flush_frame()?;
                } else {
                    let mut wait = shrinking
                        .as_ref()
                        .map_or(Duration::MAX, glass_ui::Done::left);
                    if let Some(left) = s.card_left() {
                        wait = wait.min(left);
                    }
                    if let Some(back) = s.card.as_ref().and_then(|c| c.back.as_ref()) {
                        wait = wait.min(back.left());
                    }
                    if let Some(card) = &carried {
                        wait = wait.min(card.left());
                    }
                    if view.spot.is_some() {
                        wait = wait.min(s.lift.wait());
                    }
                    // The input panel has the front: no message says where it goes next.
                    if focus.lost() && !focus.active() {
                        wait = wait.min(Duration::from_millis(250));
                    }
                    Input::wait_events(Some(&host), &watch.signals(), wait)?
                }
            }
            if let Some(old) = raised {
                lift(&mut host, old, false, m)?;
            }
            away.open(None);
            // Nothing blinks on a parked window.
            view.blink(&host, false)?;
            drop(requests);
            drop(found);
            drop(looks);
            drop(pictures);
            drop(logos);
            drop(logo_found);
            drop(defines);
            drop(meanings);
            // Unanswered (or failed) logos are asked again next time.
            s.icons.retain(|_, v| v.is_some());
            let mut black = None;
            if focus.is_some() {
                drop(focus);
                // The focus given back first, then the black: it comes in as Spotlight goes,
                // and the bare desktop never stands between them.
                if s.clean && !fixture && crate::cleaning::refused().is_none() {
                    black = crate::cleaning::start(&ui)?;
                }
                if std::mem::take(&mut s.pin) && !fixture {
                    crate::pin::start();
                }
                if !dropped {
                    close(&mut host, &mut input, m)?;
                }
            }
            host.park();
            host.out_of_reads(false);
            if watch.stopped() {
                return Ok(());
            }
            let picker = std::mem::take(&mut s.picker);
            let lens = std::mem::take(&mut s.lens);
            let paste = std::mem::take(&mut s.paste).then_some(s.front);
            (s.clean, s.pin) = (false, false);
            // A parked search needs no layouts or thumbnails from the previous query.
            s.park();
            view = draw(&ui, &s, &t)?;
            host.set_tree(view.tree.clone())?;
            host.regions(&view.areas)?;
            if hidden {
                // Parked, and the code is out of its tree.
                shell::keep_from_captures(host.hwnd(), false);
            }
            if picker && !fixture {
                glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
                let done = crate::loupe::run(&ui, &watch);
                glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::PANEL));
                done?;
            }
            if let Some(black) = black {
                black.hold(&watch)?;
            }
            // Into the window that was in front, now that it has the focus back.
            match paste {
                Some(front) if glass_sys::desktop::takes_input(front) => once_closed(move || {
                    glass_sys::island_actions::paste(front);
                }),
                // Windows would drop the keys: say so.
                Some(_) => once_closed(crate::pill::say_admin_paste),
                None => {}
            }
            if lens && !fixture {
                crate::lens::run(&ui, &watch)?;
            }
            ui.trim_idle();
            input = Input::default();
            input.search_keys();
            input.report_moves(true);
            let parked = crate::Parked::now(0);
            loop {
                if watch.stopped() {
                    return Ok(());
                }
                let pressed = (watch.requested() && !away.swallows())
                    || matches!(input.poll(&mut host, &[])?, Some(Event::Close))
                        && input.command().is_some_and(|v| v.0 == 612);
                if pressed {
                    crate::mark(0, 0);
                }
                if pressed && !game_on(&mut fullscreen)? && !glass_sys::notifications::sharing() {
                    break;
                }
                let remaining = parked.remaining(fixture);
                if remaining.is_zero() {
                    drop(_key);
                    drop(view);
                    drop(host);
                    if !parked.wait(&ui, &watch)? {
                        return Ok(());
                    }
                    continue 'mount;
                }
                // A switch pressed just before closing still goes once the laptop was read.
                s.desk_poll();
                host.sync_dpi()?;
                Input::wait_events(Some(&host), &watch.signals(), remaining)?;
            }
            host.sync_dpi()?;
        }
    }
}
fn rounded(mut image: glass_sys::pilot_data::Image) -> glass_sys::pilot_data::Image {
    let (w, h) = (image.width as usize, image.height as usize);
    let r = (w.min(h) / 12).min(24);
    let pixels = Arc::make_mut(&mut image.pixels);
    for y in 0..r {
        for x in 0..r {
            let d = ((r - x) as f32 - 0.5).hypot((r - y) as f32 - 0.5);
            let alpha = (r as f32 + 0.5 - d).clamp(0., 1.);
            for i in [
                y * w + x,
                y * w + w - 1 - x,
                (h - 1 - y) * w + x,
                (h - y) * w - 1 - x,
            ] {
                for c in &mut pixels[4 * i..4 * i + 4] {
                    *c = (*c as f32 * alpha).round() as u8
                }
            }
        }
    }
    image
}
fn sample_image() -> glass_sys::pilot_data::Image {
    let mut pixels = Vec::with_capacity(252 * 174 * 4);
    for y in 0i32..174 {
        for x in 0i32..252 {
            let c = if y > 124 + (x - 128).abs() / 6 - (x - 94).abs() / 3 {
                [76, 50, 33, 255]
            } else if y > 62 + (x - 156).abs() / 2 {
                [143, 101, 80, 255]
            } else if y > 45 + (x - 78).abs() * 2 / 3 {
                [165, 129, 118, 255]
            } else if (x - 176).pow(2) + (y - 45).pow(2) < 400 {
                [191, 238, 255, 255]
            } else {
                [
                    210 - y as u8 / 2,
                    135 + y as u8 / 2,
                    126u8.saturating_add(y as u8),
                    255,
                ]
            };
            pixels.extend_from_slice(&c)
        }
    }
    glass_sys::pilot_data::Image {
        width: 252,
        height: 174,
        pixels: pixels.into(),
    }
}
pub fn proof() -> Result<()> {
    let ui = Ui::new_proof()?;
    for (name, bg) in [
        ("bright", 0xffebf3ff),
        ("dark", 0xff18233b),
        ("striped", 0xff122140),
        ("quick-look", 0xff122140),
        ("bar", 0xffdee9f8),
        ("paused", 0xff18233b),
        ("answer", 0xff18233b),
        ("define", 0xff18233b),
        ("url", 0xffebf3ff),
        ("friday", 0xff18233b),
        ("favorites", 0xff122140),
    ] {
        let mut s = sample();
        if name == "define" {
            s.edit("define serendipity");
            s.accept(Found::Defined(
                "serendipity".into(),
                Some((
                    "The occurrence and development of events by chance in a happy or beneficial way, as when you find something valuable you were not looking for.".into(),
                    "noun".into(),
                )),
            ));
        } else if name == "url" {
            s.edit("github.com");
        } else if name == "friday" {
            s.friday = true;
            s.edit("Studio");
            s.pick = s.rows.len() - 1;
        } else if name == "favorites" {
            s.favorites = vec![token(&s.index.apps()[2]), token(&s.index.apps()[0])];
            s.edit("");
        } else if name == "paused" {
            s.paused = true;
            s.indexing = true;
            s.edit("Unavailable");
        } else if name == "answer" {
            s.edit("50 USD to EUR")
        } else if name != "bar" {
            s.edit("Studio");
            s.accept(Found::Hits(s.revision, shell::find("Studio", 0, true)));
            if name == "quick-look" {
                s.pick = 3;
                s.look = true;
                s.picture = Some(rounded(sample_image()));
                s.bytes = Some(862430);
            }
        }
        let t = Theme::new(bg, 0, false);
        let mut p = vec![];
        for x in (0..W + 40).step_by(48) {
            let color = if name == "striped" {
                [bg, 0xff325ca1, 0xfff59171, 0xff64ced6][(x / 48 % 4) as usize]
            } else {
                bg
            };
            p.push((x, 0, rect((W + 40 - x).min(48), H + 40, 0., color)?))
        }
        p.push((20, 20, draw(&ui, &s, &t)?.tree));
        let tree = Node::leaf(W + 40, H + 40, Paint::Empty)?
            .transparent()
            .with_children(p)?;
        let host = ui.host(Kind::Bar, &tree, 100, false)?;
        let mut obs = Observer::proof(&host)?;
        let path = format!("spotlight-{name}.png");
        let mut saved = false;
        for _ in 0..70 {
            Input::pump(&mut [])?;
            Input::wait(&host, Duration::from_millis(12))?;
            if obs.save_fixture(path.as_ref())? {
                saved = true;
                break;
            }
        }
        if !saved {
            return Err("no isolated frame".into());
        }
    }
    Ok(())
}
#[test]
fn field_navigation() {
    let mut s = sample();
    s.marked = "東京".into();
    assert_eq!(s.revision, 0);
    s.marked.clear();
    s.edit("🎧");
    s.navigate(8, false, false);
    assert_eq!(s.query, "");
    s.edit("Studio");
    assert_eq!(s.rows.len(), 6);
    s.navigate(38, false, false);
    assert!(matches!(s.rows[s.pick].target, Target::Web));
    assert!(!s.activate(0, true));
    s.navigate(9, false, false);
    assert_eq!(s.rows.len(), 5);
    s.navigate(65, true, false);
    s.navigate(8, false, false);
    assert!(s.rows.is_empty());
}

enum Found {
    Hits(u64, Vec<shell::Hit>),
    Picture(
        u64,
        usize,
        Option<glass_sys::pilot_data::Image>,
        Option<u64>,
        std::path::PathBuf,
    ),
    Icon(u64, Option<glass_sys::pilot_data::Image>),
    Windows(Vec<Open>),
    Defined(String, Option<(String, String)>),
    Stills(u64, file_tools::Stills),
    Copied(u64, Option<glass_sys::pilot_data::Image>),
}
enum Request {
    Find(u64, usize, String),
    Define(String),
    Look(u64, usize, std::path::PathBuf),
    Icon(u64, Launch),
    Windows,
    /// The two ends of this part of a clip.
    Stills(u64, PathBuf, String),
    /// A copied picture, larger than its thumbnail.
    Copied(u64),
}
fn file_worker(fixture: bool) -> (mpsc::Sender<Request>, mpsc::Receiver<Found>) {
    let (tx, rx) = mpsc::channel();
    let (out, results) = mpsc::channel();
    let wake = preview::wake();
    std::thread::spawn(move || {
        let Ok(_com) = glass_sys::status::Worker::new() else {
            return;
        };
        // What came while a clip was being read.
        let mut next = None;
        while let Ok(mut req) = next.take().map_or_else(|| rx.recv(), Ok) {
            if matches!(req, Request::Look(..)) {
                for later in rx.try_iter() {
                    req = later;
                }
            }
            // Only the words you stopped typing go to the index or the dictionary (V1 120/250 ms).
            while let Request::Find(..) | Request::Define(..) | Request::Stills(..) = req {
                // (a path needs no index: it is only looked at)
                if matches!(&req, Request::Find(_, _, q) if as_path(q).is_some()) {
                    break;
                }
                let ms = if matches!(req, Request::Find(..)) {
                    120
                } else {
                    250
                };
                match rx.recv_timeout(Duration::from_millis(ms)) {
                    Ok(later) => req = later,
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(_) => return,
                }
            }
            let result = match req {
                Request::Find(g, chip, q) => Found::Hits(
                    g,
                    match as_path(&q) {
                        // A preview never touches the disk.
                        Some(path) if !fixture => at_path(path, chip),
                        _ => shell::find(&q, chip, fixture),
                    },
                ),
                Request::Look(g, i, p) => Found::Picture(
                    g,
                    i,
                    if fixture {
                        p.extension().is_some_and(|x| x == "png").then(sample_image)
                    } else {
                        glass_sys::pilot_data::cached_preview(&p)
                            .or_else(|_| glass_sys::pilot_data::file_preview(&p, 256))
                            .ok()
                    }
                    .map(rounded),
                    if fixture {
                        Some(862430)
                    } else {
                        p.metadata().ok().map(|v| v.len())
                    },
                    p,
                ),
                Request::Copied(id) => {
                    let large = (!fixture).then(|| clips::clips::preview(id, 664));
                    Found::Copied(id, large.flatten())
                }
                Request::Define(word) => {
                    let meaning = if fixture {
                        Some((
                            "The faculty of making fortunate discoveries by accident.".into(),
                            "noun".into(),
                        ))
                    } else {
                        shell::define(&word)
                    };
                    Found::Defined(word, meaning)
                }
                Request::Stills(g, path, typed) => {
                    let mut newer = || match rx.try_recv() {
                        Ok(later) => {
                            next = Some(later);
                            true
                        }
                        Err(e) => e == mpsc::TryRecvError::Disconnected,
                    };
                    let stills = if fixture {
                        Some(file_tools::Stills(
                            [0, 47_500].map(|ms| (ms, sample_image())),
                        ))
                    } else {
                        file_tools::stills(path, &typed, &mut newer)
                    };
                    let Some(file_tools::Stills(two)) = stills else {
                        continue;
                    };
                    Found::Stills(g, file_tools::Stills(two.map(|(ms, p)| (ms, rounded(p)))))
                }
                Request::Windows => {
                    Found::Windows(glass_sys::mission::open_windows().unwrap_or_default())
                }
                Request::Icon(k, launch) => Found::Icon(
                    k,
                    match launch {
                        Launch::AppId(id) => glass_sys::pilot_data::app_icon(&id).ok(),
                        Launch::File(p) => {
                            p.to_str().and_then(|p| glass_sys::pilot_data::icon(p).ok())
                        }
                        Launch::Fixture => None,
                    },
                ),
            };
            if out.send(result).is_err() {
                return;
            }
            wake();
        }
    });
    (tx, results)
}
/// A full path as Explorer copies it, with or without quotes: `C:\x`, `C:/x`, `\\host\share`.
fn as_path(q: &str) -> Option<PathBuf> {
    let q = q.trim();
    let q = (q
        .strip_prefix('"')
        .map(|q| q.strip_suffix('"').unwrap_or(q)))
    .unwrap_or(q);
    let q = q.replace('/', "\\");
    let bad = |c: char| c.is_control() || "<>|*?\"".contains(c);
    let network = |rest: &str| {
        let mut parts = rest.split('\\');
        (parts.next()).is_some_and(|h| h.starts_with(|c: char| c.is_alphanumeric()))
            && parts.next().is_some_and(|share| !share.is_empty())
    };
    let whole = match q.as_bytes() {
        [drive, b':', b'\\', ..] => drive.is_ascii_alphabetic() && !q[2..].contains(':'),
        [b'\\', b'\\', ..] => network(&q[2..]),
        _ => false,
    };
    (whole && !q.contains(bad)).then(|| q.into())
}
/// What lies at a typed path, for this chip.
fn at_path(path: PathBuf, chip: usize) -> Vec<shell::Hit> {
    // shortcut: a network path is offered as a folder without a look (typing must not call a
    // server), so a network file is not under the Files chip; look at it if that is asked for.
    let (folder, modified) = if path.as_os_str().to_string_lossy().starts_with(r"\\") {
        (true, 0)
    } else if let Ok(found) = path.metadata() {
        let time = found.modified().ok();
        let secs = time.and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        (found.is_dir(), secs.map_or(0, |t| t.as_secs() as i64))
    } else {
        return vec![];
    };
    if chip != 0 && chip != if folder { 3 } else { 2 } {
        return vec![];
    }
    vec![shell::Hit::Item {
        path,
        folder,
        modified,
    }]
}
impl State {
    /// Files and pages into the list. `late`: rows are on screen already, so none of them goes
    /// and none moves up; the new ones stand below them, above the web row.
    fn place(&mut self, hits: Vec<shell::Hit>, late: bool) -> bool {
        let was = self.targets();
        let selected = self.rows.get(self.pick).map(|r| r.target.clone());
        let page = |t: &Target| matches!(t, Target::Local(shell::Hit::Page(..)));
        let led = self.rows.first().is_some_and(|r| page(&r.target));
        let shown = self.rows.iter().filter(|r| !r.target.tail()).count();
        let old: Vec<_> = (self.rows.iter())
            .filter_map(|r| match &r.target {
                Target::Local(hit) => Some(hit.clone()),
                _ => None,
            })
            .collect();
        self.rows.retain(|r| !matches!(r.target, Target::Local(_)));
        let at = self
            .rows
            .iter()
            .position(|r| r.target.tail())
            .unwrap_or(self.rows.len());
        let tail = self.rows.split_off(at);
        // Pages first; the worker brings only files, so they are found again here.
        let (mut pages, lead) = self.pages();
        let mut hits = hits;
        hits.retain(|h| !pages.contains(h));
        // The page asked for by its own word goes on top, unless an answer, a command
        // or an open window stands there or the owner moved. There it stays.
        let top = lead
            && (led
                || self.pick == 0
                    && !self.navigated
                    && (self.rows.first()).is_none_or(|r| matches!(r.target, Target::App(_))));
        let first = top.then(|| pages.remove(0));
        let held = usize::from(top);
        pages.append(&mut hits);
        let mut hits = pages;
        hits.sort_by_key(|h| {
            let at = old.iter().position(|o| o == h).unwrap_or(old.len());
            (!matches!(h, shell::Hit::Page(..)), at)
        });
        // A files, folders or apps chip scrolls through V1's 14.
        let mut limit = if matches!(self.chip, 1..=4) { 14 } else { 6 } - tail.len() - held;
        if late {
            let file = |h: &shell::Hit| matches!(h, shell::Hit::Item { .. });
            limit = limit.max(shown + usize::from(!old.iter().any(file)) - held);
        }
        let reserve = usize::from(!top && matches!(hits.first(), Some(shell::Hit::Page(..))));
        let capacity = if !hits.is_empty() && self.chip == 0 {
            // Open-window rows never vanish when late hits arrive.
            let windows = self
                .rows
                .iter()
                .rposition(|r| matches!(r.target, Target::Window(_)))
                .map_or(0, |i| i + 1);
            3.max(self.pick + 1).max(windows).min(limit - reserve)
        } else {
            limit - reserve
        };
        while !late && self.rows.len() > capacity {
            let last = self.rows.len() - 1;
            let kept = |r: &Row| selected.as_ref() == Some(&r.target);
            // Commands and open windows stay while there is anything else to drop.
            let at = self.rows.iter().rposition(|r| {
                !kept(r) && !matches!(r.target, Target::Command(_) | Target::Window(_))
            });
            let fallback = last - usize::from(kept(&self.rows[last]));
            self.rows.remove(at.unwrap_or(fallback));
        }
        if self.chip == 0 {
            // Two pages at most, and a place left for a file.
            let files = hits.iter().any(|h| matches!(h, shell::Hit::Item { .. }));
            let room = limit.saturating_sub(self.rows.len());
            let most = if files {
                room.saturating_sub(1).max(1 - held)
            } else {
                room
            }
            .min(2 - held);
            let mut shown = 0;
            hits.retain(|h| {
                let page = matches!(h, shell::Hit::Page(..));
                shown += usize::from(page);
                !page || shown <= most
            });
        }
        let limit = limit + held;
        for hit in first.into_iter().chain(hits) {
            if self.rows.len() >= limit {
                break;
            }
            self.rows.push(Row::found(hit))
        }
        if top {
            // The first of the pages just added.
            let at = self.rows.iter().position(|r| page(&r.target)).unwrap_or(0);
            self.rows[..=at].rotate_right(1);
        }
        self.rows.extend(tail);
        if late {
            // What is on screen keeps its order; what is new comes under it.
            self.rows.sort_by_key(|r| {
                let at = was.iter().position(|t| *t == r.target);
                (r.target.tail(), at.unwrap_or(was.len()))
            });
        }
        self.pick = selected
            .filter(|_| led || !top)
            .filter(|v| !v.tail() || self.navigated)
            .and_then(|v| self.rows.iter().position(|r| r.target == v))
            .unwrap_or(0);
        true
    }
    fn accept(&mut self, result: Found) -> bool {
        match result {
            Found::Hits(g, hits) if g == self.revision && !self.clipping => self.place(hits, true),
            Found::Picture(g, i, img, bytes, path)
                if g == self.revision && i == self.pick && self.file() == Some(path.as_path()) =>
            {
                self.bytes = bytes;
                self.picture = img;
                true
            }
            Found::Stills(g, stills) if g == self.revision => {
                if let Some(task) = &mut self.task {
                    task.stills = Some((g, stills));
                }
                true
            }
            Found::Copied(id, img) if self.picked_clip().is_some_and(|i| i.id == id) => {
                self.picture = img.map(rounded);
                true
            }
            Found::Icon(k, img) => {
                let shown = img.is_some();
                self.icons.insert(k, img);
                shown
            }
            Found::Windows(windows) => {
                self.windows = windows;
                self.outdate();
                // As for late rates: never under a moved selection or an open menu.
                if self.query.trim().is_empty()
                    || self.inside()
                    || self.look
                    || self.navigated
                    || self.menu.is_some()
                {
                    return false;
                }
                self.update();
                true
            }
            Found::Defined(word, meaning) => {
                if self.defined.len() > 200 {
                    self.defined.clear()
                }
                self.defined.insert(word.clone(), meaning.clone());
                let Some((title, note)) = meaning.filter(|_| {
                    self.define_word().as_ref() == Some(&word)
                        && !self.rows.iter().any(|r| r.target == Target::Answer)
                }) else {
                    return false;
                };
                // The meaning becomes the top hit; a row you moved to stays picked.
                self.rows.insert(
                    0,
                    Row {
                        target: Target::Define(word),
                        title,
                        note,
                        stale: false,
                    },
                );
                if self.navigated {
                    self.pick += 1
                } else {
                    self.pick = 0
                }
                true
            }
            _ => false,
        }
    }
    fn file(&self) -> Option<&std::path::Path> {
        match &self.rows.get(self.pick)?.target {
            Target::Local(shell::Hit::Item {
                path,
                folder: false,
                ..
            }) => Some(path),
            _ => None,
        }
    }
}
#[test]
fn app_logos_are_asked_once_and_shown() {
    let _one = crate::apps::ONE_STORE.lock();
    let mut s = sample();
    s.edit("Studio");
    let wanted = s.wanted_icons();
    assert_eq!(wanted.len(), 5, "one per app row, none for the web row");
    assert!(s.wanted_icons().is_empty(), "never asked twice");
    assert!(
        !s.accept(Found::Icon(wanted[1].0, None)),
        "no logo: glyph stays"
    );
    let img = glass_sys::pilot_data::Image {
        width: 1,
        height: 1,
        pixels: vec![1, 2, 3, 255].into(),
    };
    assert!(s.accept(Found::Icon(wanted[0].0, Some(img))));
    assert_eq!(s.rows.iter().filter(|r| s.app_icon(r).is_some()).count(), 1);
    assert!(s.wanted_icons().is_empty(), "a found logo is kept");
}
#[test]
fn replacing_a_file_in_place_rejects_its_old_picture() {
    let mut s = sample();
    s.chip = 2;
    s.edit("brief");
    let hit = |name: &str| shell::Hit::Item {
        path: name.into(),
        folder: false,
        modified: 1,
    };
    let g = s.revision;
    s.accept(Found::Hits(g, vec![hit("brief.png")]));
    s.look = true;
    s.accept(Found::Hits(g, vec![hit("brief2.png")]));
    assert!(!s.accept(Found::Picture(g, 0, None, Some(55), "brief.png".into())));
    assert!(s.accept(Found::Picture(g, 0, None, Some(32), "brief2.png".into())));
    assert_eq!(s.bytes, Some(32));
}
#[test]
fn rates_keep_file_selection_and_reopen_restores_favorites() {
    let mut s = sample();
    s.favorites.push(token(&s.index.apps()[0]));
    s.chip = 2;
    s.edit("file");
    s.accept(Found::Hits(
        s.revision,
        (0..3)
            .map(|i| shell::Hit::Item {
                path: format!("file{i}.png").into(),
                folder: false,
                modified: 1,
            })
            .collect(),
    ));
    s.pick = 2;
    assert!(s.file().is_some());
    s.look = true;
    s.navigated = true;
    let g = s.revision;
    assert!(!s.refresh_rates(Default::default()));
    assert!(s.look && s.navigated && s.pick == 2 && s.revision == g);
    s.reset_query();
    assert!(s.rows.len() == 1 && s.rows[0].target == Target::App(0));
}
#[test]
fn stale_results_and_preview() {
    let mut s = sample();
    s.chip = 2;
    s.edit("studio");
    let g = s.revision;
    s.edit(" brief");
    assert!(!s.accept(Found::Hits(g, shell::find("studio", 2, true))));
    assert!(s.accept(Found::Hits(
        s.revision,
        shell::find("studio brief", 2, true)
    )));
    assert_eq!(s.rows.len(), 1);
    assert!(s.file().is_some());
    s.look = true;
    assert!(!s.accept(Found::Picture(
        g,
        0,
        None,
        None,
        s.file().expect("file").to_owned()
    )));
    assert!(!s.activate(0, true))
}

pub fn budget() -> Result<()> {
    use glass_ui::diagnostics as diag;
    use std::{io::Write, time::Instant};
    let mut guard = glass_sys::desktop::Fullscreen::default();
    if guard.active(&[])? {
        return Err("fullscreen".into());
    }
    let mut log = std::fs::File::create("spotlight-budget.txt")?;
    let cold = Instant::now();
    let ui = Ui::new_proof()?;
    let ui_us = cold.elapsed().as_micros();
    let mut s = sample();
    let theme = Theme::new(0x182233, 0, false);
    let m = Motion::resolve(
        Preset::Snappy,
        "spotlight",
        |_| None,
        glass_ui::windows_motion()?,
        glass_sys::status::power().is_ok_and(|p| p.ac == Some(false)),
        false,
    );
    let baseline = glass_sys::sample()?.private_working_set;
    let mut host = ui.host(
        Kind::Panel,
        &draw(&ui, &s, &theme)?.tree,
        preview::display().percent,
        false,
    )?;
    let adapter = host.adapter()?;
    let scale = host.scale();
    writeln!(
        log,
        "hidden=true scale={scale} hz={} dwm_hz={} ui_us={ui_us} cold_handler_us={} base_ws={baseline}",
        diag::display_mode(&host)?.hz,
        diag::timing()?.0,
        cold.elapsed().as_micros()
    )?;
    let mut obs = Observer::proof(&host)?;
    let wait = crate::wait_fixture;
    wait(350)?;
    let mut dropped = 0;
    for cycle in 0..50 {
        if host.visible() || guard.active(&[])? {
            return Err("interrupted".into());
        }
        for _ in 0..8 {
            if obs.coverage(scale)?.is_none() {
                break;
            }
        }
        host.panel_visible(false, 0.)?;
        wait(80)?;
        let mut clear = false;
        for _ in 0..70 {
            if let Some((_, 0)) = obs.coverage(scale)? {
                clear = true;
                break;
            }
            wait(2)?
        }
        if !clear {
            writeln!(log, "failed=clear")?;
            return Err("missing clear frame".into());
        }
        let (vblank, period, _) = diag::refresh_grid()?;
        let start = diag::clock()?;
        host.panel_visible(true, 0.)?;
        open(&host, m)?;
        let end = diag::clock()?;
        let mut first = None;
        for _ in 0..125 {
            wait(2)?;
            if let Some((t, w)) = obs.coverage(scale)?
                && w > 1
                && t >= start
            {
                first = Some(t);
                break;
            }
        }
        if first.is_none() {
            writeln!(log, "failed=first")?;
        }
        let t = first.ok_or("no new frame")?;
        let next = period - (end - vblank).rem_euclid(period);
        let refresh = 1 + ((t - end - next + period / 2).div_euclid(period)).max(0);
        let mut max = 0;
        let before_drops = diag::timing()?.1;
        for query in ["S", "St", "", "Studio", ""] {
            let before = Instant::now();
            s.selected = true;
            s.edit(query);
            host.animate_tree(draw(&ui, &s, &theme)?.tree, m)?;
            max = max.max(before.elapsed().as_micros());
            Input::pump(&mut [])?;
            wait(22)?
        }
        wait(260)?;
        dropped += diag::timing()?.1.saturating_sub(before_drops);
        if cycle == 49 {
            writeln!(log, "edits_global_drops={dropped}")?;
        }
        Input::pump(&mut [])?;
        let mem = glass_sys::sample()?;
        let (local, shared) = glass_sys::gpu_bytes(&adapter)?;
        writeln!(
            log,
            "cycle={cycle} handler_us={} opacity_proxy_us={} refresh={refresh} max_edit_us={max} private={} peak_commit={} local={local} shared={shared} handles={}",
            (end - start) / 10,
            (t - start) / 10,
            mem.private_working_set,
            mem.peak_commit,
            glass_sys::handle_count()?
        )?;
    }
    Ok(())
}

pub fn memory_tree(ui: &Ui) -> Result<Node> {
    let s = sample();
    Ok(draw(ui, &s, &Theme::new(0x182233, 0, false))?.tree)
}

#[test]
fn local_rows_survive_edits_and_deliveries() {
    let mut s = sample();
    s.chip = 2;
    s.edit("stud");
    s.accept(Found::Hits(s.revision, shell::find("stud", 2, true)));
    s.edit("io");
    assert!(s.file().is_some());
    s.navigate(32, false, false);
    assert_eq!(s.query, "studio ");
    assert!(!s.look);
    s.chip = 0;
    s.selected = true;
    s.edit("sound");
    s.accept(Found::Hits(
        s.revision,
        vec![
            shell::Hit::Item {
                path: "sound.mp3".into(),
                folder: false,
                modified: 1,
            },
            shell::Hit::Page("Sound", "ms-settings:sound"),
        ],
    ));
    assert!(s.rows.iter().any(|r| r.group() == "Settings"));
    s.selected = true;
    s.edit("studio");
    s.pick = 3;
    s.navigated = true;
    let chosen = s.rows[s.pick].target.clone();
    s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
    assert!(s.rows[s.pick].target == chosen);
    s.pick = s.rows.len() - 1;
    s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
    assert!(s.rows[s.pick].target == Target::Web);
}

#[test]
fn paste_controls_and_utf8_limits() {
    let mut s = State::default();
    s.paste("a\tb\rc\u{1b}d");
    assert_eq!(s.query, "a b c d");
    s.selected = true;
    s.paste(&("x".repeat(1021) + "🎧x"));
    assert_eq!(s.query.len(), 1021);
    s.paste("€xx");
    assert_eq!(s.query.len(), 1024);
}

#[test]
fn reserve_settings_with_a_late_selection() {
    for web in [true, false] {
        let mut s = sample();
        s.web = web;
        s.chip = 0;
        s.rows = (0..6)
            .map(|i| Row {
                target: Target::App(i),
                title: i.to_string(),
                note: String::new(),
                stale: false,
            })
            .collect();
        s.pick = 5;
        if web {
            s.rows.push(Row {
                target: Target::Web,
                title: String::new(),
                note: String::new(),
                stale: false,
            });
        }
        s.accept(Found::Hits(
            s.revision,
            vec![shell::Hit::Page("Sound", "ms-settings:sound")],
        ));
        // Six rows were on screen: a late one takes none of them away.
        assert_eq!(s.rows.len(), 7 + usize::from(web));
        assert!(s.rows[s.pick].target == Target::App(5));
        assert!(s.rows.iter().any(|r| r.group() == "Settings"));
        assert_eq!(s.rows.last().is_some_and(|r| r.target == Target::Web), web);
    }
}
#[test]
fn web_waits_for_file_hits() {
    let mut s = sample();
    s.edit("report2024.pdf");
    assert!(matches!(s.rows[s.pick].target, Target::Web));
    // Not settled: refused before any browser is opened.
    assert!(!s.activate(0, false));
    s.settled = s.revision;
    assert!(s.accept(Found::Hits(s.revision, vec![])));
    assert!(matches!(s.rows[s.pick].target, Target::Web));
}
#[test]
fn caret_blinks_where_it_stands_and_rows_lay_out_once() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("");
    // An empty field still shows the caret, at the start.
    assert_eq!(draw(&ui, &s, &t)?.caret_key, Some(CARET));
    s.edit("studio");
    let end = draw(&ui, &s, &t)?;
    let x = end.caret_key.ok_or("caret")? & !CARET;
    assert!(x > 0 && end.caret == 61 + x as u32);
    s.selected = true;
    assert_eq!(
        draw(&ui, &s, &t)?.caret_key,
        None,
        "selected text hides the caret"
    );
    let rows = s.labels.borrow().len();
    // Typing over the selection brings back the same rows.
    s.edit("studio");
    draw(&ui, &s, &t)?;
    assert_eq!(
        s.labels.borrow().len(),
        rows,
        "unchanged rows reuse their layout"
    );
    Ok(())
}
#[test]
fn favorites_round_trip_and_list_when_empty() {
    let mut s = sample();
    s.edit("Studio Notes");
    s.pick = s
        .rows
        .iter()
        .position(|r| r.title == "Studio Notes")
        .expect("app row");
    let pin = s.actions().iter().position(|a| a.1 == PIN).expect("pin");
    assert_eq!(s.actions()[pin].0, "Pin to favorites");
    assert!(!s.activate(pin, true), "pinning keeps Spotlight open");
    assert_eq!(s.actions()[pin].0, "Remove favorite");
    let notes = token(
        s.index
            .apps()
            .iter()
            .find(|a| a.name == "Studio Notes")
            .expect("app"),
    );
    assert_eq!(s.favorites, vec![notes]);
    // Saved as V1's key, read back by `run`.
    let saved = s
        .favorites
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(";");
    let back: Vec<u64> = saved.split(';').filter_map(|v| v.parse().ok()).collect();
    assert_eq!(back, s.favorites);
    // Newest first, at most 3.
    for name in ["Studio", "Studio Camera", "Studio Timer"] {
        s.selected = true;
        s.edit(name);
        s.pick = s.rows.iter().position(|r| r.title == name).expect("row");
        s.toggle_favorite();
    }
    assert_eq!(s.favorites.len(), 3);
    assert!(!s.favorites.contains(&notes), "the oldest falls off");
    s.selected = true;
    s.edit("");
    assert!(s.tall(), "favourites grow the glass");
    assert_eq!(
        s.rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
        ["Studio Timer", "Studio Camera", "Studio"]
    );
    // Unpinning from the list removes the row at once.
    s.pick = 0;
    s.toggle_favorite();
    assert_eq!(s.rows.len(), 2);
    s.favorites.clear();
    s.update();
    assert!(!s.tall());
}
#[cfg(test)]
fn fake_window(name: &str, title: &str) -> Open {
    Open {
        app: glass_sys::desktop::dock::AppWindow {
            id: 0,
            pid: 0,
            path: String::new(),
            aumid: None,
            minimized: false,
            foreground: false,
            tucked: false,
        },
        name: name.into(),
        title: title.into(),
    }
}
#[cfg(test)]
fn window_rows(s: &State) -> Vec<usize> {
    s.rows
        .iter()
        .filter_map(|r| match r.target {
            Target::Window(i) => Some(i),
            _ => None,
        })
        .collect()
}
#[test]
fn open_windows_are_rows_under_their_app() {
    let mut s = sample();
    s.windows = vec![
        fake_window("Notepad", "zebra-secret"),
        fake_window("Studio", "one"),
        fake_window("Studio", "two"),
        fake_window("Studio", ""),
        fake_window("Edge", "studio tickets"),
    ];
    // One letter lists none.
    s.edit("s");
    assert!(window_rows(&s).is_empty());
    s.reset_query();
    s.edit("studio");
    // At most 2 under an app, right below the top hit, app-name matches first.
    assert!(matches!(s.rows[0].target, Target::App(_)));
    assert!(matches!(s.rows[1].target, Target::Window(1)));
    assert!(matches!(s.rows[2].target, Target::Window(2)));
    assert_eq!(window_rows(&s), [1, 2]);
    assert_eq!(s.rows[1].note, "Switch to · Studio");
    assert_eq!(s.rows[1].group(), "Open windows");
    // Late file and settings hits do not cut them off.
    s.friday = true;
    s.update();
    s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
    assert_eq!(window_rows(&s), [1, 2]);
    // Only the All chip lists them.
    s.chip = 1;
    s.update();
    assert!(window_rows(&s).is_empty());
    // No app matches: the first window is the top hit, up to 3, found by title.
    s.chip = 0;
    s.reset_query();
    s.windows = (0..4).map(|_| fake_window("Edge", "")).collect();
    s.edit("edge");
    assert_eq!(window_rows(&s), [0, 1, 2]);
    assert_eq!(s.rows[0].title, "Edge", "an empty title shows the app");
    // Switched off: none.
    s.windows_on = false;
    s.update();
    assert!(window_rows(&s).is_empty());
}
#[test]
fn a_window_title_stays_in_its_row_and_is_dropped_on_park() {
    let mut s = sample();
    s.windows = vec![fake_window("Notepad", "zebra-secret")];
    s.edit("zebra");
    assert_eq!(window_rows(&s), [0]);
    assert_eq!(s.actions(), [("Switch to", "Enter")]);
    assert!(!s.activate(0, true));
    s.context(0, [0., 0.]);
    assert!(s.menu.is_none(), "no menu, so nothing to copy");
    assert!(s.toggle_favorite().is_none());
    assert_eq!(s.query, "zebra");
    assert!(s.favorites.is_empty());
    s.park();
    assert!(s.windows.is_empty() && s.rows.is_empty() && s.labels.borrow().is_empty());
}
#[test]
fn a_late_window_list_never_leaves_old_rows_on_screen() {
    let mut s = sample();
    let list = || Found::Windows(vec![fake_window("Studio", "one")]);
    // Before anything is typed it is only kept.
    assert!(!s.accept(list()));
    assert!(s.rows.is_empty() && s.windows.len() == 1);
    s.windows.clear();
    s.edit("studio");
    assert!(s.accept(list()));
    assert_eq!(window_rows(&s), [0]);
    // A row you moved to stays: the next key press shows the windows.
    s.windows.clear();
    s.update();
    s.navigate(40, false, false);
    assert!(!s.accept(list()));
    assert!(window_rows(&s).is_empty() && s.pick == 1);
    // It can land on a hover event that itself changes nothing: the frame is still drawn.
    s.hover = None;
    assert!(s.hovered(None, [0.; 2], true));
    assert!(s.hovered(Some(TOP + s.pick), [0.; 2], true));
    assert!(!s.hovered(None, [0.; 2], false));
    s.context(0, [0., 0.]);
    assert!(s.menu.is_some());
    assert!(s.hovered(None, [0.; 2], true));
    assert!(!s.hovered(None, [0.; 2], false));
}
#[test]
fn the_window_list_is_read_only_for_a_real_opening() {
    let mut s = sample();
    assert!(s.wants_windows(true, false));
    assert!(!s.wants_windows(false, false), "pre-warm");
    assert!(!s.wants_windows(true, true), "preview");
    s.windows_on = false;
    assert!(!s.wants_windows(true, false));
}
#[test]
fn feature_switches_default_on() {
    let mut s = State::default();
    s.refresh_providers("", false);
    assert!(s.windows_on && s.reminders_on);
    s.refresh_providers("spotlight_windows=0\nspotlight_reminders=0", false);
    assert!(!s.windows_on && !s.reminders_on);
}
#[test]
fn remind_adds_the_row_that_is_saved() {
    let mut s = sample();
    s.edit("remind me to call Sam at 5pm tomorrow");
    let Target::Reminder(ref text, due) = s.rows[0].target else {
        panic!("no reminder row");
    };
    assert_eq!(text, "call Sam");
    assert!(due > 0);
    assert_eq!(s.rows[0].title, "Add reminder: call Sam");
    assert!(s.rows[0].note.starts_with("Tomorrow"), "{}", s.rows[0].note);
    assert_eq!(s.rows[0].group(), "Answer");
    assert_eq!(s.actions(), [("Add reminder", "Enter")]);
    assert!(!s.activate(0, true));
    for q in [
        "remind me",
        "remind me to",
        "remind me at 5pm",
        "remind me in 5 min",
        "remind me in 5min",
        "remind me at 5",
        "remind me 5pm",
        "reminder app",
    ] {
        s.reset_query();
        s.edit(q);
        let none = !s
            .rows
            .iter()
            .any(|r| matches!(r.target, Target::Reminder(..)));
        assert!(none, "{q}");
    }
    s.reset_query();
    s.edit(&format!("remind {}", "x".repeat(513)));
    assert!(
        !s.rows
            .iter()
            .any(|r| matches!(r.target, Target::Reminder(..)))
    );
    s.reset_query();
    s.reminders_on = false;
    s.edit("remind me to call Sam");
    assert!(
        !s.rows
            .iter()
            .any(|r| matches!(r.target, Target::Reminder(..)))
    );
}
#[test]
fn a_reminder_saves_or_says_it_did_not() {
    let dir = std::env::temp_dir().join(format!("glass-spotlight-remind-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_file(&dir);
    let mut s = sample();
    s.edit("remind me to call Sam");
    assert_eq!(s.rows[0].note, "No time set");
    // A store that cannot be written: stay open and say so.
    std::fs::write(&dir, "not a folder").expect("write");
    assert!(!s.save_reminder(Some(&dir)));
    assert!(s.rows[0].stale && s.rows[0].note == "Not saved");
    std::fs::remove_file(&dir).expect("remove");
    // (a new name: Windows can hold a just deleted one for a moment)
    let dir = dir.with_extension("ok");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(s.save_reminder(Some(&dir)));
    let saved = bar::center::reminders::list(&dir).expect("list");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].title, "call Sam");
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn a_reminder_time_fits_the_list_note() -> Result<()> {
    let ui = Ui::new_proof()?;
    for note in [
        "No time set",
        "Tomorrow 10:00 AM",
        "In 999 days, 12:00 PM",
        "In 999+ days",
        "Not saved",
    ] {
        let fit = ui.label(note, 11., 400, NOTE_REMINDER, false, 0xffffffff)?;
        let full = ui.label(note, 11., 400, 600, false, 0xffffffff)?;
        assert_eq!(fit.size().0, full.size().0, "{note} is cut");
    }
    Ok(())
}
#[test]
fn parked_search_rechecks_providers_before_another_query() {
    let mut s = sample();
    for (prefs, installed, friday, web) in [
        ("", false, false, true),
        ("", true, true, true),
        ("spotlight_friday=0\nspotlight_web=off", true, false, false),
        ("", false, false, true),
    ] {
        s.reset_query();
        s.refresh_providers(prefs, installed);
        s.edit("define example");
        assert_eq!(
            s.rows.iter().any(|r| matches!(r.target, Target::Friday)),
            friday
        );
        assert_eq!(s.wanted_define().is_some(), web);
        s.accept(Found::Defined("example".into(), None));
        assert!(s.wanted_define().is_none());
    }
}
#[test]
fn define_url_web_and_friday_rows() {
    let mut s = sample();
    s.edit("define serendipity");
    assert_eq!(s.wanted_define().as_deref(), Some("serendipity"));
    assert!(!s.accept(Found::Defined(
        "other".into(),
        Some(("x".into(), "y".into()))
    )));
    s.navigated = true;
    s.pick = 0;
    assert!(s.accept(Found::Defined(
        "serendipity".into(),
        Some(("A happy accident.".into(), "noun".into()))
    )));
    assert_eq!(s.pick, 1, "a row you moved to stays picked");
    assert!(s.rows[0].target == Target::Define("serendipity".into()));
    assert_eq!(s.wanted_define(), None, "asked once");
    // Cached: the next edit shows it at once, as the top hit.
    s.edit(" ");
    assert!(matches!(s.rows[0].target, Target::Define(_)));
    assert_eq!(s.actions(), vec![("Open dictionary", "Enter")]);
    // Unknown words are remembered too, and web results off means no lookups.
    s.selected = true;
    s.edit("define zzzq");
    s.accept(Found::Defined("zzzq".into(), None));
    assert!(
        s.rows
            .iter()
            .all(|r| !matches!(r.target, Target::Define(_)))
    );
    s.web = false;
    s.selected = true;
    s.edit("define cat");
    assert_eq!(s.wanted_define(), None);
    s.web = true;
    s.selected = true;
    s.edit("github.com");
    assert!(s.rows[0].target == Target::Url("https://github.com".into()));
    assert!(matches!(
        s.rows.last().map(|r| &r.target),
        Some(Target::Web)
    ));
    assert_eq!(s.rows.last().map(|r| r.note.as_str()), Some("Google"));
    // FRIDAY: the last row, only when on; the fixture never hands anything over.
    s.friday = true;
    s.selected = true;
    s.edit("Studio");
    let last = s.rows.len() - 1;
    assert!(s.rows[last].target == Target::Friday);
    assert!(s.rows[last - 1].target == Target::Web);
    assert_eq!(s.rows[last].title, "Ask FRIDAY about “Studio”");
    s.pick = last;
    assert!(!s.activate(0, true));
    // Late file hits keep both tail rows at the end, and the total at most 6.
    s.settled = s.revision;
    s.accept(Found::Hits(s.revision, shell::find("Studio", 0, true)));
    assert_eq!(s.seen().count(), s.rows.len(), "all in view");
    assert!(s.rows[s.rows.len() - 1].target == Target::Friday);
    assert!(s.rows[s.rows.len() - 2].target == Target::Web);
    assert_eq!(
        wrap("one two three four five six", 9, 2),
        ["one two", "three…"]
    );
}
#[test]
fn timer_and_stopwatch_rows() {
    let mut s = sample();
    s.edit("timer 1h 30m");
    assert!(s.rows[0].target == Target::Timer(5400));
    assert_eq!(s.rows[0].title, "Start a 90:00 timer");
    assert_eq!(s.actions(), vec![("Start", "Enter")]);
    s.pick = 0;
    assert!(!s.activate(0, true), "the fixture starts nothing");
    s.selected = true;
    s.edit("stopwatch");
    assert!(s.rows[0].target == Target::Stopwatch);
    s.selected = true;
    s.edit("timer");
    assert!(s.rows.iter().all(|r| !matches!(r.target, Target::Timer(_))));
}
#[test]
fn every_row_chip_and_action_takes_its_own_click() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("studio");
    s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
    for pick in [0, s.rows.len() - 1] {
        s.pick = pick;
        let v = draw(&ui, &s, &t)?;
        // The glass is the last area, so it only takes clicks no target took (V2 live bug:
        // one area over the whole glass made every row and action unclickable).
        assert_eq!(v.areas.last().map(|a| a.0), Some(HEAD));
        assert_eq!(v.areas.len(), v.targets.len());
        assert!(v.areas.contains(&(ESC, [750, 16, 58, 36])));
        assert!(v.areas.iter().any(|a| a.0 == TOP) && v.areas.iter().any(|a| a.0 == 30));
        for &(id, [x, y, w, h]) in &v.areas[..v.areas.len() - 1] {
            let (cx, cy) = (x + w / 2, y + h / 2);
            let first = v.areas.iter().find(|(_, [ax, ay, aw, ah])| {
                cx >= *ax && cx < ax + aw && cy >= *ay && cy < ay + ah
            });
            assert_eq!(first.map(|a| a.0), Some(id), "area order");
            assert_eq!(
                v.tree.hit(cx as i32, cy as i32, &v.targets),
                Some(id),
                "area matches the drawing"
            );
        }
    }
    Ok(())
}
/// Every Spotlight target presses: rows (0.97) and chips (0.94) on Spotlight's own press,
/// the action buttons and the rest on the engine's default. Only the glass is a region.
#[test]
fn every_button_presses() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("studio");
    s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
    let v = draw(&ui, &s, &t)?;
    let own: Vec<_> = (v.targets.iter().copied())
        .filter(|&id| id >= TOP || (10..16).contains(&id))
        .collect();
    let gaps = glass_ui::diagnostics::press_gaps(&ui, &v.tree, &v.targets, &own)?;
    assert_eq!(gaps, [HEAD], "targets with no press");
    Ok(())
}
#[test]
fn enter_chords_follow_the_row_actions() {
    let mut s = sample();
    s.edit("studio");
    s.pick = s
        .rows
        .iter()
        .position(|r| matches!(r.target, Target::App(_)))
        .expect("app");
    let names: Vec<_> = s.actions().iter().map(|a| a.0).collect();
    let pane: Vec<_> = (names.iter().copied())
        .filter(|n| !MENU_ONLY.contains(n))
        .collect();
    assert_eq!(pane, ["Open", REVEAL_APP, ADMIN, COPY, "Pin to favorites"]);
    assert_eq!(s.chord(false, false), Some(0));
    assert_eq!(s.chord(true, false), Some(1));
    assert_eq!(s.chord(true, true), Some(2));
    // A row without them: Ctrl+Enter no longer falls on another action (it pinned before).
    s.pick = s
        .rows
        .iter()
        .position(|r| r.target == Target::Web)
        .expect("web");
    assert_eq!((s.chord(true, false), s.chord(true, true)), (None, None));
    assert!(!s.activate(3, true));
    let app = &s.index.apps()[0];
    assert!(
        app_file(app).is_none() && admin_target(app).is_none(),
        "fixtures run nothing"
    );
}
#[test]
fn right_click_menu_runs_the_rows_actions() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("studio");
    s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
    let app = (s.rows.iter())
        .position(|r| matches!(r.target, Target::App(_)))
        .expect("app");
    s.context(app, [800., 520.]);
    let menu = s.menu.as_ref().expect("menu");
    assert_eq!(
        menu.names,
        [
            "Open", ADMIN, REVEAL_APP, COPY, KEEP, SHORTCUT, PROPERTIES, UNINSTALL
        ]
    );
    assert!(
        menu.xy[0] + 202 <= W && menu.xy[1] + 8 * 36 + 8 <= H,
        "inside the glass"
    );
    // Open, only its rows answer, and every one of them presses.
    let v = draw(&ui, &s, &t)?;
    let rows: Vec<_> = [HEAD].into_iter().chain(MENU..MENU + 8).collect();
    assert_eq!(v.targets, rows);
    let gaps = glass_ui::diagnostics::press_gaps(&ui, &v.tree, &v.targets, &v.targets[1..])?;
    assert_eq!(gaps, [HEAD], "targets with no press");
    // "Run as administrator" is the same action as Ctrl+Shift+Enter on that row.
    s.pick = 0;
    assert_eq!(s.choose(MENU + 1), s.chord(true, true));
    assert_eq!(s.pick, app);
    assert!(s.menu.is_none());
    // Files get Open, Show in folder, Copy path; the web row has no menu.
    if let Some(file) =
        (s.rows.iter()).position(|r| matches!(r.target, Target::Local(shell::Hit::Item { .. })))
    {
        s.context(file, [0., 0.]);
        assert_eq!(
            s.menu.as_ref().expect("file menu").names,
            [
                "Open",
                REVEAL_FILE,
                OPEN_WITH,
                COPY,
                COPY_FILE,
                FILE_TOOLS,
                PROPERTIES
            ]
        );
    }
    let web = (s.rows.iter())
        .position(|r| r.target == Target::Web)
        .expect("web");
    s.context(web, [0., 0.]);
    assert!(s.menu.is_none());
    Ok(())
}

#[test]
#[ignore = "hidden renders: GLASS_LENS_PICTURES=<folder>"]
fn lens_pictures() -> Result<()> {
    let ui = Ui::new_proof()?;
    // Spotlight names no surface, live or here: only the picture helper gives it a sample.
    for (panel, query) in [("spotlight", ""), ("spotlight-expanded", "Studio")] {
        let saved = glass_ui::diagnostics::lens_pictures(&ui, panel, |bright| {
            let mut s = sample();
            if !query.is_empty() {
                s.edit(query);
                s.accept(Found::Hits(s.revision, shell::find(query, 0, true)));
            }
            let t = Theme::new(if bright { 0xffebf3ff } else { 0xff18233b }, 0, false);
            Ok::<_, Box<dyn std::error::Error>>(draw(&ui, &s, &t)?.tree)
        })?;
        saved.iter().for_each(|name| println!("{name}"));
    }
    Ok(())
}

#[test]
fn spotlight_gate_knows_hand_added_games() {
    let source = include_str!("search.rs");
    let live = &source[source.find("\npub fn run(watch").expect("run")..];
    let live = &live[..live.find("\n}\n").expect("end")];
    assert!(
        !live.contains("active(&[])"),
        "a live gate ignores games_manual"
    );
    assert_eq!(live.matches("game_on(&mut fullscreen)?").count(), 3);
    let gate = &source[source.find("\nfn game_on(").expect("game_on")..];
    let gate = &gate[..gate.find("\n}").expect("end")];
    assert!(gate.contains("owner_games()"));
}
#[test]
fn enter_on_an_answer_copies_it() {
    let mut s = sample();
    s.edit("2+3");
    assert_eq!(s.actions()[0], ("Copy answer", "Enter"));
    assert!(!s.activate(0, true), "a fixture copies nothing and stays");
    assert_eq!(s.query, "2+3", "the typed sum is not replaced");
}
#[test]
fn a_filter_chip_keeps_the_glass_and_its_chips() {
    let mut s = sample();
    s.favorites = vec![token(&s.index.apps()[0])];
    s.reset_query();
    assert_eq!(s.rows.len(), 1);
    for chip in [2, 1] {
        s.chip = chip;
        s.update();
        assert!(s.tall(), "chip {chip} shrank the glass");
        assert_eq!(
            s.rows.len(),
            usize::from(chip == 1),
            "app favourites under Apps"
        );
    }
}
#[test]
fn grab_is_a_command_only_when_installed_and_waits_for_spotlight_to_close() {
    let mut s = sample();
    let grab = Target::Command(Cmd::Grab);
    s.edit("grab");
    assert!(s.rows.iter().all(|r| r.target != grab));
    (s.grab, s.selected) = (true, true);
    s.edit("gra");
    assert!(s.rows[0].target == grab && s.rows[0].title == "Grab");
    assert_eq!(s.actions(), [("Run", "Enter")]);
    let (tx, rx) = mpsc::channel();
    let begun = std::time::Instant::now();
    once_closed(move || tx.send(()).expect("the test waits"));
    rx.recv().expect("it runs");
    assert!(begun.elapsed() >= Duration::from_millis(300));
}
#[test]
fn a_qr_code_is_read_by_grab_and_only_when_it_is_installed() {
    let mut s = sample();
    let qr = Target::Command(Cmd::Qr);
    for words in [
        "qr",
        "QR code",
        "scan qr",
        "read qr code",
        "read a qr code",
        "scan a qr code",
        "qr code on screen",
        "qrcode",
    ] {
        s.grab = false;
        s.edit("");
        s.selected = true;
        s.edit(words);
        assert!(s.rows.iter().all(|r| r.target != qr), "{words}: no Grab");
        s.grab = true;
        s.edit("");
        s.selected = true;
        s.edit(words);
        assert!(s.rows[0].target == qr, "{words}");
        assert_eq!(s.rows[0].title, "Read a QR code on screen");
        assert_eq!(s.actions(), [("Run", "Enter")]);
    }
    for words in ["read", "screen", "code", "scan", "qrs"] {
        s.edit("");
        s.selected = true;
        s.edit(words);
        assert!(s.rows.iter().all(|r| r.target != qr), "{words}");
    }
}
#[test]
fn commands_are_rows_and_a_restart_asks_first() {
    let mut s = sample();
    s.edit("lock");
    assert_eq!(s.rows[0].title, "Lock Screen");
    assert_eq!(s.actions(), [("Run", "Enter")]);
    s.edit("");
    s.selected = true;
    s.edit("restart");
    assert_eq!(s.rows[0].title, "Restart");
    assert_eq!(
        s.actions(),
        [("Ask first", "Enter"), ("Restart now", AT_FOLDER)]
    );
    assert!(!s.activate(0, true), "plain Enter only asks");
    assert!(s.rows[0].stale && s.rows[0].note.contains("Ctrl + Enter"));
    assert_eq!(s.chord(true, false), Some(1));
    s.context(0, [0., 0.]);
    assert!(s.menu.is_none(), "a command has no right-click menu");
}
#[test]
fn one_click_on_restart_now_only_asks() {
    let mut s = sample();
    s.selected = true;
    s.edit("restart");
    assert_eq!(s.clicked(1), 0, "the first click arms it");
    assert!(!s.activate(0, true) && s.rows[0].stale);
    assert_eq!(s.clicked(1), 1, "the second one runs it");
}
#[test]
fn a_restart_says_what_it_would_cut_off() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.selected = true;
    s.edit("restart");
    glass_sys::cut_off::publish("12 downloads · call · 12 file copies · recording");
    let asked = s.activate(0, true);
    glass_sys::cut_off::publish("");
    assert!(!asked);
    let note = &s.rows[0].note;
    assert!(note.starts_with("Press Ctrl + Enter to restart\nAlso running: 12 downloads"));
    draw(&ui, &s, &t)?;
    // Every word of the longest line is there and fits the pane.
    let lines = wrap(note.split_once('\n').expect("two parts").1, 48, 2);
    assert!(lines.last().is_some_and(|l| l.ends_with("recording")));
    for line in &lines {
        assert!(ui.label(line, 12., 500, 1000, false, t.ink)?.size().0 <= 334);
    }
    // Nothing runs: the old single line.
    s.selected = true;
    s.edit("shut down");
    s.activate(0, true);
    assert_eq!(s.rows[0].note, "Press Ctrl + Enter to shut down");
    Ok(())
}
#[test]
fn ctrl_c_and_x_copy_the_selected_query() {
    let mut s = sample();
    s.edit("lock");
    let mut got = String::new();
    s.copy_query(true, |_| panic!("nothing selected"));
    s.selected = true;
    s.copy_query(false, |q| {
        got = q.into();
        true
    });
    assert_eq!((got.as_str(), s.query.as_str()), ("lock", "lock"));
    s.copy_query(true, |_| false);
    assert_eq!(s.query, "lock", "a failed copy keeps the text");
    s.copy_query(true, |_| true);
    assert_eq!(s.query, "");
}
#[test]
fn late_hits_do_not_push_a_command_off() {
    let mut s = sample();
    s.edit("studio");
    for cmd in [Cmd::Lock, Cmd::Games] {
        let at = s
            .rows
            .iter()
            .position(|r| r.target.tail())
            .expect("the web row");
        let row = Row {
            target: Target::Command(cmd),
            title: String::new(),
            note: "Command".into(),
            stale: false,
        };
        s.rows.insert(at, row);
    }
    s.accept(Found::Hits(s.revision, vec![]));
    for cmd in [Cmd::Lock, Cmd::Games] {
        let wanted = Target::Command(cmd);
        assert!(s.rows.iter().any(|r| r.target == wanted));
    }
}
#[test]
fn a_late_file_goes_below_the_rows_already_there() {
    let mut s = sample();
    s.friday = true;
    s.edit("studio");
    let before = s.targets();
    let apps = before
        .iter()
        .filter(|t| matches!(t, Target::App(_)))
        .count();
    assert!(apps >= 4, "{apps}");
    let file = |name: &str| shell::Hit::Item {
        path: name.into(),
        folder: false,
        modified: 1,
    };
    assert!(s.accept(Found::Hits(s.revision, vec![file("studio.txt")])));
    let shown = before.len() - 2;
    assert!(
        s.targets()[..shown] == before[..shown],
        "no row went, none moved"
    );
    assert!(s.rows[shown].target == Target::Local(file("studio.txt")));
    assert!(s.rows[shown + 1..].iter().all(|r| r.target.tail()));
    assert_eq!(s.seen().count(), s.rows.len(), "and all of it is in view");
    // A second answer keeps the file that is there where it is.
    let two = vec![file("a studio.txt"), file("studio.txt")];
    s.accept(Found::Hits(s.revision, two));
    assert!(s.rows[shown].target == Target::Local(file("studio.txt")));
    // In the first moment a click where the file came means nothing; the web row stood still.
    s.came_late(before.clone());
    assert!(s.click_row(shown).is_none());
    assert!(s.click_row(PINNED).is_some() && s.rows[s.pick].target == Target::Web);
    // Later the click means what is seen there.
    s.late = (std::time::Instant::now().checked_sub(LATE)).map(|at| (at, before));
    assert!(s.click_row(shown).is_some() && s.pick == shown);
}
/// "Search the web" and "Ask FRIDAY" stand at the bottom from the first letter: late rows fill
/// the space above them, and seven rows under five headings are all inside the panel.
#[test]
fn the_last_rows_keep_their_place_when_files_come() -> Result<()> {
    let ui = Ui::new()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.friday = true;
    s.edit("studio");
    let row = |target, title: &str| Row {
        target,
        title: title.into(),
        note: String::new(),
        stale: false,
    };
    let mut rows = s.rows.split_off(s.body());
    s.rows.truncate(3);
    s.rows.push(row(Target::Command(Cmd::Lock), "Lock"));
    s.rows.append(&mut rows);
    let areas = |s: &State| -> Result<Vec<(usize, [u32; 4])>> {
        let mut v = draw(&ui, s, &t)?.areas;
        v.retain(|a| a.0 >= TOP);
        Ok(v)
    };
    let before = areas(&s)?;
    assert_eq!(before.len(), 6);
    let file = shell::Hit::Item {
        path: "studio.txt".into(),
        folder: false,
        modified: 1,
    };
    s.rows.insert(4, row(Target::Local(file), "studio.txt"));
    let after = areas(&s)?;
    assert!(before.iter().all(|a| after.contains(a)), "nothing moved");
    let mut groups: Vec<_> = (0..s.rows.len()).map(|i| s.group(i)).collect();
    groups.dedup();
    assert_eq!((after.len(), groups.len()), (7, 5));
    let edge = after.iter().map(|a| a.1[1] + a.1[3]).max();
    assert!(edge.is_some_and(|y| y <= BOTTOM));
    // No row lies on another.
    let mut tops: Vec<_> = after.iter().map(|a| a.1[1]).collect();
    tops.sort_unstable();
    assert!(tops.windows(2).all(|w| w[1] >= w[0] + 40), "{tops:?}");
    // One heading more: the file is scrolled to, the last two rows stand where they stood.
    let page = shell::Hit::Page("Sound", GLASS_PAGE);
    s.rows[2] = row(Target::Local(page), "Sound");
    s.rows.swap(2, 3);
    let tight = areas(&s)?;
    assert_eq!(tight.len(), 6);
    assert!(tight[4..] == after[5..] && s.wheel(-120) && s.end(s.top) == s.body());
    Ok(())
}
/// A white logo gets its shadow on the light panel, not on the dark one nor over the blue bar.
#[test]
fn a_white_logo_is_lifted_off_a_light_panel() -> Result<()> {
    let white = glass_sys::pilot_data::Image {
        width: 48,
        height: 48,
        pixels: (0..48 * 48usize)
            .flat_map(|i| {
                let inside = (12..36).contains(&(i % 48)) && (12..36).contains(&(i / 48));
                [if inside { 255 } else { 0 }; 4]
            })
            .collect::<Vec<u8>>()
            .into(),
    };
    for (on, lifted) in [
        (Some(Tone::Light), true),
        (Some(Tone::Dark), false),
        (None, false),
    ] {
        let node = logo(&white, 24, on)?;
        let Paint::Image { bgra, .. } = node.paint() else {
            panic!("a picture")
        };
        assert_eq!(bgra[..] != white.pixels[..], lifted, "{on:?}");
    }
    Ok(())
}
#[test]
fn an_icon_launchpad_has_is_there_with_the_row() {
    let _one = crate::apps::ONE_STORE.lock();
    let mut s = sample();
    s.edit("studio");
    let Target::App(i) = s.rows[0].target else {
        panic!("an app")
    };
    crate::apps::keep_icon(&s.index, i);
    let asked = s.wanted_icons();
    crate::apps::forget_icons();
    assert!(s.app_icon(&s.rows[0]).is_some(), "no sign first");
    let id = s.row_app(&s.rows[0]).expect("app").0;
    assert!(asked.iter().all(|a| a.0 != id), "and it is not read again");
    // Many icons later the rows on screen still have theirs.
    s.icons.extend((0..300).map(|n| (n, None)));
    s.wanted_icons();
    assert!(s.app_icon(&s.rows[0]).is_some());
}
#[test]
fn a_file_chip_lists_all_its_files() {
    let mut s = sample();
    s.edit("zzfile");
    s.chip = 2;
    s.update();
    let hits = (0..14)
        .map(|i| shell::Hit::Item {
            path: format!(r"C:\Fixture\zzfile{i}.txt").into(),
            folder: false,
            modified: 0,
        })
        .collect();
    s.accept(Found::Hits(s.revision, hits));
    assert_eq!(s.rows.len(), 14);
}
#[test]
fn a_selected_file_gets_its_picture_without_space() {
    let mut s = sample();
    s.edit("zzfile");
    let hit = shell::Hit::Item {
        path: r"C:\Fixture\zzfile.png".into(),
        folder: false,
        modified: 0,
    };
    s.accept(Found::Hits(s.revision, vec![hit]));
    s.pick = 0;
    let path = s.file().expect("file").to_owned();
    assert!(!s.look);
    assert!(s.accept(Found::Picture(
        s.revision,
        0,
        Some(sample_image()),
        Some(1),
        path
    )));
    let names: Vec<_> = s.actions().iter().map(|a| a.0).collect();
    assert_eq!(
        names,
        [
            "Open",
            REVEAL_FILE,
            LOOK,
            COPY,
            FILE_TOOLS,
            "Open with",
            "Copy file",
            "Properties"
        ]
    );
}
#[test]
fn an_app_menu_has_shortcut_properties_and_uninstall() {
    let mut s = sample();
    s.edit("studio");
    let app = (s.rows.iter())
        .position(|r| matches!(r.target, Target::App(_)))
        .expect("app");
    s.context(app, [0., 0.]);
    let names = s.menu.as_ref().expect("menu").names.clone();
    for name in ["Create Desktop shortcut", "Properties", "Uninstall…"] {
        assert!(names.contains(&name), "{name} missing: {names:?}");
    }
}
#[test]
fn the_clipboard_and_emoji_panel_keeps_spotlight_open() {
    let (yes, no) = (|| true, || false);
    // A press or a lost front closes, as before.
    assert!(leaves(true, false, yes, no));
    assert!(leaves(false, true, no, no));
    assert!(!leaves(false, false, yes, no));
    // Not while Win+V or Win+. is the front window: the press is in it, or it took the front.
    assert!(!leaves(true, false, yes, yes));
    assert!(!leaves(false, true, no, yes));
    // The panel closed and the front is Spotlight's again: the old loss no longer counts.
    assert!(!leaves(false, true, yes, no));
    let source = include_str!("search.rs");
    let live = &source[source.find("\npub fn run(watch").expect("run")..];
    assert!(live[..live.find("\nfn rounded(").expect("end")].contains("leaves("));
}
#[test]
fn keep_in_dock_is_offered_for_what_the_dock_can_pin() {
    let id = |l: Launch, exe: &str, args: &str| dock_id(&l, (exe, args));
    let exe = r"c:\apps\tool.exe";
    let link = Launch::File(r"c:\x\tool.lnk".into());
    assert_eq!(id(link.clone(), exe, ""), Some(exe.into()));
    // A profile shortcut would pin the bare program instead.
    assert_eq!(id(link, exe, "--profile=2"), None);
    let store = Launch::AppId("Vendor.App_123!App".into());
    assert_eq!(
        id(store, "vendor.app_123!app", ""),
        Some("Vendor.App_123!App".into())
    );
    let known = Launch::AppId(r"{guid}\tool.exe".into());
    assert_eq!(id(known, r"{guid}\tool.exe", ""), None);
    assert_eq!(id(Launch::Fixture, "", ""), None);
    let mut s = sample();
    s.edit("studio");
    let app = (s.rows.iter())
        .position(|r| matches!(r.target, Target::App(_)))
        .expect("app");
    s.context(app, [0., 0.]);
    let names = s.menu.as_ref().expect("menu").names.clone();
    assert!(names.contains(&"Keep in Dock"), "{names:?}");
    // The preview pane keeps its five actions.
    assert!(MENU_ONLY.contains(&"Keep in Dock"));
}
#[test]
fn clipboard_history_is_a_command() {
    let mut s = sample();
    s.edit("clip");
    assert_eq!(s.rows[0].title, "Clipboard History");
    assert_eq!(s.actions(), [("Run", "Enter")]);
}
#[test]
fn a_long_list_scrolls_with_the_pick_and_the_wheel() -> Result<()> {
    let mut s = sample();
    s.edit("zzfile");
    s.chip = 2;
    s.update();
    let hits = (0..14)
        .map(|i| shell::Hit::Item {
            path: format!(r"C:\Fixture\zzfile{i}.txt").into(),
            folder: false,
            modified: 0,
        })
        .collect();
    s.accept(Found::Hits(s.revision, hits));
    s.follow();
    let fits = s.end(0);
    assert!(s.top == 0 && (5..14).contains(&fits), "{fits}");
    s.pick = 13;
    s.follow();
    assert!(s.top > 0 && s.end(s.top) == 14);
    let ui = Ui::new_proof()?;
    let view = draw(&ui, &s, &Theme::new(0x182233, 0, false))?;
    assert!(view.areas.iter().any(|a| a.0 == TOP + 13));
    assert!(!view.areas.iter().any(|a| a.0 == TOP));
    let bottom = view.areas.iter().filter(|a| a.0 >= TOP);
    assert!(bottom.clone().all(|a| a.1[1] + a.1[3] <= BOTTOM));
    // Small touchpad steps add up to a notch; the pick stays in view.
    let top = s.top;
    assert!(!s.wheel(60));
    assert!(s.wheel(60) && s.top == top - 1);
    assert!(s.pick >= s.top && s.pick < s.end(s.top));
    assert!(s.wheel(-1200) && s.end(s.top) == 14, "stops at the end");
    assert!(!s.wheel(-120));
    Ok(())
}
#[test]
fn open_with_hands_rundll32_the_bare_path() {
    assert_eq!(
        open_with_line(std::path::Path::new(r"C:\a b\c.txt")),
        r"shell32.dll,OpenAs_RunDLL C:\a b\c.txt"
    );
}
#[test]
fn the_selection_glides_with_the_names_and_the_preview_stays() -> Result<()> {
    let ui = Ui::new()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("Studio");
    let mut panes = vec![];
    for pick in 0..2 {
        s.pick = pick;
        let view = draw(&ui, &s, &t)?;
        let tree = &view.tree;
        let parts = tree.children()[0].children();
        let at = |key| parts.iter().position(|p| p.key() == Some(key));
        let top = |i| part(view.row(i).expect("row"), Part::Row);
        let bar = at(4).expect("bar");
        // Over the rows, with the white names of all of them right on it.
        assert!(at(top(0)).expect("row") < bar && at(top(1)).expect("row") < bar);
        assert_eq!(at(RIDE), Some(bar + 1));
        assert!((0..2).all(|i| {
            let words = part(view.row(i).expect("row"), Part::Words);
            let white = tree.rect_of(RIDE + words);
            white.is_some() && white == tree.rect_of(words)
        }));
        let pane = &parts[at(ROW_PANE).expect("one preview for every row")];
        // An unkeyed part takes its layer from whatever stood at its place in the tree.
        assert!(pane.children().iter().all(|c| c.key().is_some()));
        let who = s.who(&s.rows[pick]);
        let title = content_key(ICON, 1021, &format!("{}{who}", s.rows[pick].title));
        panes.push(pane.rect_of(title).expect("title"));
    }
    assert_eq!(panes[0], panes[1], "the title changes in place");
    Ok(())
}
/// A held arrow key must not leave the preview blank: only a single step fades.
#[test]
fn a_held_arrow_key_changes_the_preview_at_once() {
    let mut s = sample();
    s.edit("studio");
    s.navigate(40, false, false);
    assert!(!s.rapid, "one step fades");
    s.navigate(40, false, false);
    assert!(s.rapid, "the next right after it does not");
    s.stepped = s.stepped.and_then(|at| at.checked_sub(HELD));
    s.navigate(38, false, false);
    assert!(!s.rapid);
    s.navigate(38, false, false);
    s.edit("s");
    assert!(!s.rapid, "typing again");
}
/// A header is its name's own layer: another name at the same place arrives, held back until
/// a row moving through has passed, and never swaps its words under it.
#[test]
fn a_header_is_keyed_by_its_name() -> Result<()> {
    let ui = Ui::new()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("Studio");
    let has = |s: &State, name: &str| -> Result<bool> {
        let tree = draw(&ui, s, &t)?.tree;
        let key = content_key(GROUP, 0, name);
        Ok(tree.children()[0]
            .children()
            .iter()
            .any(|p| p.key() == Some(key)))
    };
    assert!(has(&s, "Top hit")? && !has(&s, "Favorites")?);
    Ok(())
}
#[test]
fn a_menu_on_the_apps_own_icons_hides_them() -> Result<()> {
    let mut t = Theme::new(0x182233, 0, false);
    t.sheet = 0xa0222630;
    let menu = sheet(&Ui::new()?, t, &["Open"], MENU, None, |_| false)?;
    let Paint::Rect { argb, .. } = menu.paint() else {
        panic!("a filled sheet")
    };
    assert_eq!(*argb, 0xff222630);
    Ok(())
}
#[test]
fn a_settings_page_leads_only_when_its_own_word_is_typed() {
    let typed = |apps: &[&str], q: &str| {
        let mut s = sample();
        s.index = Arc::new(Index::named_fixture(apps));
        s.edit(q);
        s
    };
    let page = |s: &State, i: usize| match s.rows[i].target {
        Target::Local(shell::Hit::Page(name, uri)) => Some((name, uri)),
        _ => None,
    };
    let s = typed(&["Studio"], "printer");
    assert_eq!(
        page(&s, 0),
        Some(("Printers & scanners", "ms-settings:printers"))
    );
    assert_eq!((s.pick, &*s.rows[0].note), (0, "Windows Settings"));
    // Where Glass replaced Windows its page leads and the Windows one follows.
    let s = typed(&["Studio"], "taskbar");
    assert_eq!(page(&s, 0), Some(("Dock", GLASS_PAGE)));
    assert_eq!(page(&s, 1).map(|p| p.0), Some("Taskbar"));
    assert_eq!((&*s.rows[0].note, s.rows.len()), ("Glass Settings", 3));
    // Half a word, or an app with a word that starts with it: under the app.
    for (apps, q) in [
        (&["Update Studio"][..], "updat"),
        (&["Print Update Studio"], "update"),
        (&["Sound Studio"], "sound"),
    ] {
        let s = typed(apps, q);
        assert!(matches!(s.rows[0].target, Target::App(_)), "{q}");
        assert!(page(&s, 1).is_some(), "{q}");
    }
    // An app with it in a later word only gives way to the page that starts so.
    assert_eq!(
        page(&typed(&["Epic Sound"], "sound"), 0).map(|p| p.0),
        Some("Sound")
    );
    // A command and an open window keep their place.
    assert!(matches!(
        typed(&["Studio"], "sleep").rows[0].target,
        Target::Command(Cmd::Sleep)
    ));
    // The chip lists more, the switch hides them all, late files change nothing on top.
    let mut s = typed(&["Studio"], "sound");
    let file = |i: usize| shell::Hit::Item {
        path: format!("sound {i}.mp3").into(),
        folder: false,
        modified: 1,
    };
    s.accept(Found::Hits(s.revision, (0..5).map(file).collect()));
    assert_eq!(page(&s, 0).map(|p| p.0), Some("Sound"));
    let pages = |s: &State| (0..s.rows.len()).filter(|&i| page(s, i).is_some()).count();
    assert_eq!((pages(&s), s.rows.len(), s.pick), (2, 6, 0));
    s.pick = 3;
    let chosen = s.rows[3].target.clone();
    s.accept(Found::Hits(s.revision, (0..5).map(file).collect()));
    assert!(s.rows[s.pick].target == chosen && page(&s, 0).is_some());
    s.chip = 4;
    s.update();
    assert!(pages(&s) >= 2 && pages(&s) == s.rows.len());
    s.pages_on = false;
    s.update();
    assert_eq!(pages(&s), 0);
}
#[test]
fn every_glass_page_in_spotlight_is_in_settings() {
    for page in settings_window::page_names() {
        assert!(picks::glass_pages().any(|p| p == page), "{page} has no row");
    }
    for name in picks::glass_pages() {
        assert!(settings_window::page_names().any(|p| p == name), "{name}");
        // A preview never opens it.
        let mut s = sample();
        s.chip = 4;
        s.edit(name);
        assert!(!s.activate(0, true));
    }
}
/// The same place, in every form a path is typed or pasted.
#[test]
fn full_paths_are_told_from_words() {
    let path = |q: &str| as_path(q).map(|p| p.to_string_lossy().into_owned());
    for q in [
        r"C:\a b\c.txt",
        "C:/a b/c.txt",
        "\"C:\\a b\\c.txt\"",
        " \"C:/a b/c.txt",
    ] {
        assert_eq!(path(q).as_deref(), Some(r"C:\a b\c.txt"), "{q}");
    }
    assert_eq!(path(r"\\host\share\x").as_deref(), Some(r"\\host\share\x"));
    assert_eq!(path(r"d:\").as_deref(), Some(r"d:\"));
    for q in [
        "studio",
        "C:",
        "c:x",
        "a/b",
        r"\\host",
        r"\\?\C:\x",
        r"\\.\pipe\x",
        r"C:\a|b",
        r"C:\a:b",
        "1:/2",
        "https://a.b/c",
    ] {
        assert_eq!(path(q), None, "{q}");
    }
}
/// A path that exists: Open and Show in folder on top at once, and no web search there.
#[test]
fn a_typed_path_offers_the_file_first() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-path-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("sound.txt");
    std::fs::write(&file, "x")?;
    let mut s = sample();
    (s.web, s.friday) = (true, true);
    for (path, folder, q) in [
        (&file, false, format!("\"{}\"", file.display())),
        (&dir, true, dir.display().to_string()),
        (&file, false, format!("convert {}", file.display())),
    ] {
        s.selected = true;
        s.edit(&q);
        assert!(
            s.rows.is_empty() && s.empty_line().is_none(),
            "nothing wrong first"
        );
        assert_eq!(s.typed_path().as_ref(), Some(path));
        s.accept(Found::Hits(s.revision, at_path(path.clone(), s.chip)));
        assert_eq!(s.rows.len(), 1);
        assert!(
            matches!(&s.rows[0].target, Target::Local(shell::Hit::Item { path: p, folder: f, .. })
            if p == path && *f == folder)
        );
        let names: Vec<_> = s.actions().iter().map(|a| a.0).collect();
        let first = if q.starts_with("convert") {
            FILE_TOOLS
        } else {
            "Open"
        };
        assert_eq!(names[..2], [first, REVEAL_FILE]);
    }
    // Typed on, the old file goes; a place with nothing in it says so.
    s.edit("z");
    assert!(s.rows.is_empty());
    let none = at_path(s.typed_path().ok_or("a path")?, 0);
    assert!(none.is_empty());
    s.settled = s.revision;
    assert_eq!(s.empty_line(), Some("No results"));
    assert!(at_path(file, 3).is_empty() && at_path(dir.clone(), 2).is_empty());
    // A drive shows its letter.
    s.selected = true;
    s.edit(r"C:\");
    s.accept(Found::Hits(s.revision, at_path(r"C:\".into(), 0)));
    assert_eq!(s.rows[0].title, r"C:\");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
/// An open window shows its app's own icon, asked for once.
#[test]
fn a_window_row_has_its_apps_icon() {
    let mut s = sample();
    s.windows_on = true;
    let mut w = fake_window("Quartz", "zq draft");
    w.app.path = r"C:\Apps\Quartz.exe".into();
    s.windows = vec![w];
    s.edit("quartz");
    let at = window_rows(&s)[0];
    assert_eq!(at, 0);
    let wanted = s.wanted_icons();
    let (id, launch) = wanted.last().expect("the window's icon is asked for");
    assert!(matches!(launch, Launch::File(p) if p.ends_with("Quartz.exe")));
    let row = |s: &State| {
        let at = s.rows.iter().position(|r| r.target == Target::Window(0));
        s.app_icon(&s.rows[at.expect("a row")]).is_some()
    };
    assert!(!row(&s));
    s.accept(Found::Icon(*id, Some(sample_image())));
    assert!(row(&s) && s.wanted_icons().is_empty());
}
/// A row's picture changes in the frame its name does; a logo that comes later, or the web row
/// while you type, keeps its place and only fades.
#[test]
fn a_picture_never_stands_beside_another_rows_name() -> Result<()> {
    fn holder(n: &Node, key: usize) -> Option<&Node> {
        if n.key() == Some(key) {
            return Some(n);
        }
        n.children().iter().find_map(|c| holder(c, key))
    }
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    // The key of the picture's holder in row `i`, and of the picture in it.
    let seen = |s: &State, i: usize| -> Result<[Option<usize>; 2]> {
        let v = draw(&ui, s, &t)?;
        let face = holder(&v.tree, v.face(s.slot(i))).ok_or("a face")?;
        assert!(face.children().iter().all(|c| c.key().is_some()));
        Ok([face.key(), face.children()[0].key()])
    };
    let mut s = sample();
    s.edit("studio");
    let first = seen(&s, 0)?;
    let id = s.row_app(&s.rows[0]).ok_or("an app")?.0;
    s.accept(Found::Icon(id, Some(sample_image())));
    let logo = seen(&s, 0)?;
    assert_eq!(
        logo[0], first[0],
        "the same app: the logo fades in over its sign"
    );
    assert_ne!(logo[1], first[1]);
    s.rows.swap(0, 1);
    assert_ne!(
        seen(&s, 0)?[0],
        logo[0],
        "another app: the picture goes with the name"
    );
    // The big one as well: only its holder tells whose it is.
    let big = |s: &State| -> Result<Option<usize>> {
        let who = s.who(&s.rows[s.pick]);
        let key = content_key(ICON, 1022, &who);
        Ok(draw(&ui, s, &t)?.tree.rect_of(key).map(|_| key))
    };
    let one = big(&s)?;
    s.rows.swap(0, 1);
    assert!(one.is_some() && big(&s)?.is_some_and(|k| Some(k) != one));
    let web = |s: &State| s.rows.iter().position(|r| r.target == Target::Web);
    s.web = true;
    s.selected = true;
    s.edit("qqqzx");
    let at = web(&s).ok_or("web")?;
    let before = seen(&s, at)?;
    s.edit("w");
    assert_eq!(web(&s), Some(at));
    assert_eq!(seen(&s, at)?, before);
    Ok(())
}
#[test]
fn a_typed_note_is_saved_once_and_a_failure_is_told() -> Result<()> {
    let mut s = sample();
    s.edit("note studio brief");
    assert!(matches!(&s.rows[0].target, Target::Note(t) if t == "studio brief"));
    assert_eq!(s.actions()[0].0, "Add note");
    assert!(!s.activate(0, true), "a preview saves nothing");
    let dir = std::env::temp_dir().join(format!("glass-note-row-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("Quick Notes.txt");
    assert!(s.save_note(Some(&file)));
    let text = std::fs::read_to_string(&file)?;
    assert!(text.ends_with("  studio brief\r\n") && text.lines().count() == 1);
    std::fs::remove_dir_all(&dir)?;
    assert!(!s.save_note(None));
    assert!(s.rows[0].stale && s.rows[0].note == "Not saved");
    // The words of a note are never sent to the dictionary or read as a sum.
    s.selected = true;
    s.edit("note meaning");
    assert!(s.wanted_define().is_none());
    s.selected = true;
    s.edit("notepad");
    assert!(!matches!(s.rows[0].target, Target::Note(_)));
    s.note_on = false;
    s.selected = true;
    s.edit("note studio brief");
    assert!(!s.rows.iter().any(|r| matches!(r.target, Target::Note(_))));
    Ok(())
}
#[test]
fn focus_and_a_time_starts_the_session() {
    let mut s = sample();
    s.edit("focus 25");
    assert!(s.rows[0].target == Target::Focus(1500));
    assert_eq!(s.actions()[0].0, "Start");
    assert!(!s.activate(0, true));
    s.selected = true;
    s.edit("focus");
    assert!(matches!(
        s.rows[0].target,
        Target::Local(shell::Hit::Page("Focus", GLASS_PAGE))
    ));
}
#[test]
fn convert_finds_a_file_and_opens_its_tools() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("convert studio");
    assert_eq!(s.file_query(), "studio");
    s.accept(Found::Hits(s.revision, shell::find("studio", 2, true)));
    let file = |r: &Row| {
        matches!(
            r.target,
            Target::Local(shell::Hit::Item { folder: false, .. })
        )
    };
    s.pick = s.rows.iter().position(file).expect("a file");
    let names: Vec<_> = s.actions().iter().map(|a| a.0).collect();
    assert_eq!(names[..2], [FILE_TOOLS, REVEAL_FILE]);
    assert_eq!(names.iter().filter(|n| **n == "Open").count(), 1);
    // Every button of the pane stays on the glass.
    let v = draw(&ui, &s, &t)?;
    assert!(v.areas.iter().all(|(_, [_, y, _, h])| y + h <= H));
    // A heading, then its tools in the same place, then the tool.
    let path = PathBuf::from(r"C:\x\a.jpg");
    s.menu_at = Some([500, 100]);
    let offered = vec![Tool::Png, Tool::TurnLeft, Tool::TurnRight];
    s.offer(offered, vec![path.clone()], None);
    let menu = |s: &State| s.menu.as_ref().map(|m| (m.names.clone(), m.xy));
    assert_eq!(menu(&s), Some((vec!["Convert to PNG", "Turn"], [500, 100])));
    draw(&ui, &s, &t)?;
    assert_eq!(s.tool_row(MENU + 1), Some(None));
    let turns = vec!["Turn left", "Turn right"];
    assert_eq!(menu(&s), Some((turns, [500, 100])));
    assert_eq!(s.tool_row(MENU), Some(Some((Tool::TurnLeft, vec![path]))));
    assert!(s.menu.is_none() && s.tool_row(MENU).is_none());
    // Sums, units and other words are untouched; alone it says what to type.
    for q in ["convert 5 km to m", "converter", "studio"] {
        s.selected = true;
        s.edit(q);
        assert_eq!(s.file_query(), q);
        assert!(!s.rows.iter().any(|r| matches!(r.target, Target::Say(_))));
    }
    s.selected = true;
    s.edit("convert");
    assert!(s.rows.iter().any(|r| r.target == Target::Say(0)));
    // Switched off, nothing of it is left.
    s.tools_on = false;
    s.update();
    assert!(!s.rows.iter().any(|r| matches!(r.target, Target::Say(_))));
    s.edit(" studio");
    assert_eq!(s.file_query(), "convert studio");
    Ok(())
}
#[test]
fn a_trim_shows_both_ends_of_the_part() -> Result<()> {
    assert_eq!(
        [0, 47_500, 3_723_000].map(clock),
        ["0:00", "0:47.5", "1:02:03"]
    );
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.begin(Tool::Trim, vec![r"C:\none\a.mp4".into()]);
    let pictures = |s: &State| -> Result<usize> {
        let mut all = vec![draw(&ui, s, &t)?.tree];
        let mut n = 0;
        while let Some(node) = all.pop() {
            n += usize::from(matches!(node.paint(), Paint::Image { .. }));
            all.extend(node.children().to_vec());
        }
        Ok(n)
    };
    let before = pictures(&s)?;
    let (ask, found) = file_worker(true);
    // Nothing typed: the whole clip. What cannot be read asks for nothing.
    ask.send(s.wanted_stills().expect("the clip")).expect("ask");
    let late = found.recv().expect("stills");
    s.edit("0:1");
    assert!(s.wanted_stills().is_none());
    assert!(!s.accept(late), "older than what is typed");
    s.selected = true;
    s.edit("0:12-0:47.5");
    ask.send(s.wanted_stills().expect("the part")).expect("ask");
    assert!(s.accept(found.recv().expect("stills")));
    assert_eq!(pictures(&s)?, before + 2);
    // While the next text is typed the old ones stay; the next question starts without them.
    s.edit("5");
    assert_eq!(pictures(&s)?, before + 2);
    s.begin(Tool::JoinPdf, vec![]);
    assert!(s.wanted_stills().is_none() && pictures(&s)? == before);
    s.park();
    assert!(s.task.is_none());
    Ok(())
}
#[test]
fn a_clip_from_the_shelf_asks_for_its_ends_before_the_first_key() {
    let source = include_str!("search.rs");
    let live = &source[source.find("\npub fn run(watch").expect("run")..];
    let open = &live[live.find("let (looks, pictures)").expect("worker")..];
    let open = &open[..open.find("let mut dirty").expect("loop")];
    assert!(open.contains("s.wanted_stills()"), "no stills until a key");
}
#[test]
fn the_new_names_never_take_the_pick_from_make_it() {
    let mut s = sample();
    s.begin(
        Tool::Names,
        vec![r"C:\none\a.jpg".into(), r"C:\none\b.jpg".into()],
    );
    s.edit("Trip");
    assert_eq!(s.rows.len(), 3);
    s.hovered(Some(TOP + 1), [0.; 2], false);
    assert_eq!(s.pick, 0, "hover");
    s.navigate(40, false, false);
    assert_eq!(s.pick, 0, "Down");
    s.navigate(38, false, false);
    assert_eq!(s.pick, 0, "Up");
    s.context(1, [0., 0.]);
    assert_eq!(s.pick, 0, "right-click");
    assert_eq!(s.click_row(1), None);
    assert_eq!(s.actions(), [("Make it", "Enter")]);
    assert_eq!(s.click_row(0), Some(0));
}
#[test]
fn the_file_tools_menu_works_by_keyboard() {
    let mut s = sample();
    s.edit("studio");
    let path = PathBuf::from(r"C:\x\a.jpg");
    let offered = vec![Tool::Png, Tool::TurnLeft, Tool::TurnRight];
    s.offer(offered, vec![path.clone()], None);
    let mark = |s: &State| s.menu.as_ref().map(|m| m.hover);
    assert_eq!(s.menu_key(13), None, "nothing is marked yet");
    assert_eq!((s.menu_key(40), mark(&s)), (None, Some(Some(0))));
    assert_eq!((s.menu_key(38), mark(&s)), (None, Some(Some(1))));
    let turn = s.menu_key(13).expect("the marked row");
    assert_eq!((turn, s.tool_row(turn)), (MENU + 1, Some(None)));
    s.menu_key(40);
    s.menu_key(40);
    s.menu_key(40);
    let left = s.menu_key(13).expect("the marked row");
    assert_eq!(s.tool_row(left), Some(Some((Tool::TurnLeft, vec![path]))));
    s.context(0, [0., 0.]);
    assert!(s.menu.is_some());
    assert_eq!(
        (s.menu_key(9), mark(&s)),
        (None, None),
        "another key closes"
    );
}
#[test]
fn a_tool_that_asks_shows_only_its_own_rows() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.friday = true;
    s.edit("studio");
    let files = |n: usize| -> Vec<PathBuf> {
        (1..=n)
            .map(|i| format!(r"C:\none\IMG_{i}.jpg").into())
            .collect()
    };
    s.begin(Tool::Names, files(12));
    assert!(s.query.is_empty() && s.tall());
    assert!(matches!(
        s.rows[..],
        [Row {
            target: Target::Say(0),
            ..
        }]
    ));
    assert!(s.actions().is_empty() && !s.activate(0, true));
    s.edit("a/b");
    assert_eq!(s.rows.len(), 1);
    assert!(s.rows[0].target != Target::Make);
    s.selected = true;
    s.edit("define Lab");
    assert_eq!(s.rows.len(), 7);
    assert_eq!(s.rows[0].title, "Make 12 named copies");
    assert_eq!(s.rows[1].title, "IMG_1.jpg → define Lab 01.jpg");
    assert_eq!(s.rows[6].title, "+7 more");
    assert_eq!(s.actions(), [("Make it", "Enter")]);
    assert!(s.wanted_define().is_none());
    // No filter chips, by key or by click.
    s.navigate(9, false, false);
    let v = draw(&ui, &s, &t)?;
    assert!(s.chip == 0 && !v.targets.iter().any(|id| (10..16).contains(id)));
    // One with a warning needs a yes, and says why.
    s.begin(Tool::JoinPdf, files(2));
    assert!(s.rows.len() == 1 && s.rows[0].target == Target::Make);
    draw(&ui, &s, &t)?;
    s.park();
    assert!(s.task.is_none() && s.query.is_empty());
    s.edit("studio");
    assert!(s.rows.len() > 2, "an ordinary search again");
    Ok(())
}
#[test]
fn the_start_of_a_word_beats_the_middle_of_one() {
    let mut s = sample();
    s.index = Arc::new(Index::named_fixture(&[
        "Debuggable Package Manager",
        "Studio",
        "Tablet Notes",
        "The Black Board",
    ]));
    // Used most, and still only a match inside a word.
    s.usage = vec![40, 0, 0, 0];
    s.edit("bl");
    let top = |s: &State| s.rows[0].title.clone();
    assert_eq!(top(&s), "The Black Board");
    assert_eq!(ranked(&s.index, "bl", &s.usage), [3, 0, 2]);
    s.index = Arc::new(Index::named_fixture(&["Debuggable Package Manager"]));
    s.usage = vec![40];
    s.selected = true;
    s.edit("bl");
    assert_eq!(top(&s), "Bluetooth & devices");
    assert!(s.rows.iter().any(|r| matches!(r.target, Target::App(0))));
    // Files that come later leave it there.
    s.accept(Found::Hits(s.revision, vec![]));
    assert_eq!(top(&s), "Bluetooth & devices");
    // A name that starts so stands above one with it in a later word, whatever the use.
    let names = ["Office Set Tool", "Reset Helper", "Settings"];
    s.index = Arc::new(Index::named_fixture(&names));
    s.usage = vec![40, 40, 0];
    s.selected = true;
    s.edit("set");
    assert_eq!(ranked(&s.index, "set", &s.usage), [2, 0, 1]);
    assert_eq!(top(&s), "Settings");
    // A later word and the program's file both starting so counts as a start: use decides.
    // (The fixtures' programs are "Fixture000!App" and on.)
    s.index = Arc::new(Index::named_fixture(&["Google Fixer", "Fix Map"]));
    assert_eq!(ranked(&s.index, "fix", &[10, 0]), [0, 1]);
    // (a word starts behind any sign, not only a space)
    assert!(holds("Wi-Fi Tool", "fi") == Holds::Word && holds("Tool", "fi") == Holds::No);
}
#[test]
fn a_long_path_shows_the_end_being_typed() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit(&format!("C:\\{}", "Long folder name\\".repeat(20)));
    s.edit("end é");
    let end = draw(&ui, &s, &t)?;
    assert!((600..=61 + 662).contains(&end.caret), "{}", end.caret);
    let from = field_start(&ui, &s.query, s.caret, FIELD)?;
    assert!(from > 0 && s.query[from..].ends_with("end é"));
    let shown = |max| ui.label(&s.query[from..], 23., 400, max, false, 0);
    assert_eq!(
        shown(662)?.size().0,
        shown(8192)?.size().0,
        "nothing is cut"
    );
    // Back at the front the front shows; a short text never moves.
    s.navigate(36, false, false);
    assert_eq!(field_start(&ui, &s.query, s.caret, FIELD)?, 0);
    assert_eq!(draw(&ui, &s, &t)?.caret, 61);
    assert_eq!(field_start(&ui, "studio", 6, FIELD)?, 0);
    Ok(())
}
#[test]
fn the_actions_answer_the_pointer_and_keep_clear_of_the_rim() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.edit("studio");
    let v = draw(&ui, &s, &t)?;
    let rows: Vec<_> = (v.areas.iter())
        .filter(|(id, _)| (30..40).contains(id))
        .copied()
        .collect();
    assert_eq!(rows.len(), 5);
    assert!(rows.iter().all(|(_, [_, y, _, h])| y + h + 28 <= H));
    // One fill, exactly under the row the pointer is on; it glides with the pointer.
    let fill = |s: &State| -> Result<_> { Ok(draw(&ui, s, &t)?.tree.rect_of(ROW_PANE + 6)) };
    assert_eq!(fill(&s)?, None);
    for (id, _) in &rows[1..3] {
        assert!(s.hovered(Some(*id), [0.; 2], false) && !s.hovered(Some(*id), [0.; 2], false));
        let tree = draw(&ui, &s, &t)?.tree;
        assert!(fill(&s)?.is_some());
        assert_eq!(fill(&s)?, tree.rect_of(*id));
    }
    assert!(s.hovered(Some(11), [0.; 2], false), "a chip takes it over");
    assert_eq!(fill(&s)?, None);
    assert!(s.hovered(Some(31), [0.; 2], false) && s.hovered(None, [0.; 2], false));
    Ok(())
}
#[test]
fn a_menu_leaves_the_preview_and_the_rim_free() {
    let mut s = sample();
    s.edit("studio");
    let all = vec![Tool::Png, Tool::TurnLeft, Tool::TurnRight];
    s.offer(all, vec![PathBuf::from(r"C:\x\a.jpg")], None);
    let spot = |s: &State| {
        s.menu
            .as_ref()
            .map(|m| (m.xy, m.names.len() as u32 * 36 + 8))
    };
    let ([x, y], tall) = spot(&s).expect("the tools");
    assert!(x + 202 < 437, "left of the preview");
    assert_eq!(y + tall + 20, H);
    for at in [[0., 0.], [W as f32, H as f32]] {
        s.context(0, at);
        let ([x, y], tall) = spot(&s).expect("a menu");
        assert!(x >= 20 && y >= 20 && x + 202 + 20 <= W && y + tall + 20 <= H);
    }
}
/// The next `ms` of a hidden proof window, one picture (100 %, BGRA) per frame; the last one
/// goes to `GLASS_SHOTS\<name>.png` when that folder is set.
#[cfg(test)]
fn film(o: &mut glass_ui::diagnostics::Observer, ms: u64, name: &str) -> Result<Vec<Vec<u8>>> {
    let (start, mut out) = (std::time::Instant::now(), vec![]);
    let (mut w, mut h) = (0, 0);
    while start.elapsed() < Duration::from_millis(ms) {
        Input::pump(&mut [])?;
        glass_ui::flush_frame()?;
        o.inspect_fading(None, |wide, high, px| {
            (w, h) = (wide, high);
            out.push(px.to_vec())
        })?;
    }
    assert!(w == 0 || w == W, "{w}");
    if let (Some(dir), Some(last)) = (std::env::var_os("GLASS_SHOTS"), out.last()) {
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        glass_ui::diagnostics::png(&path, w, h, last.clone())?;
    }
    Ok(out)
}
#[test]
fn a_resting_pointer_never_takes_the_top_hit() {
    let mut s = sample();
    s.edit("s");
    let (rest, row) = ([300., 260.], |i: usize| Some(TOP + i));
    // The list grew under it: the first message only says where it stands.
    s.hovered(row(2), rest, true);
    assert_eq!(s.pick, 0);
    // Typing on, and late results, put other rows under it.
    s.edit("t");
    for i in [1, 3] {
        s.hovered(row(i), rest, true);
        assert_eq!(s.pick, 0);
    }
    // A hand on the mouse picks, also inside the row it already lay on.
    assert!(s.hovered(row(3), [301., 260.], false));
    assert_eq!(s.pick, 3);
    // The next letter is the top hit's again, until the next real move.
    s.edit("u");
    assert_eq!(s.pick, 0);
    s.hovered(row(2), [301., 260.], true);
    assert_eq!(s.pick, 0);
    // Gone and back in at another place: seen first, then followed.
    s.hovered(None, [301., 260.], false);
    s.hovered(row(2), [200., 260.], false);
    assert_eq!(s.pick, 0);
    s.hovered(row(2), [200., 261.], false);
    assert_eq!(s.pick, 2);
    // The loop hears every move, not only a change of row.
    let live = include_str!("search.rs");
    let live = &live[live.find("\npub fn run(watch").expect("run")..];
    let live = &live[..live.find("\nfn rounded(").expect("end")];
    let (fields, moves) = ("input.search_keys();", "input.report_moves(true);");
    assert_eq!(live.matches(fields).count(), live.matches(moves).count());
}
#[test]
fn the_row_that_opened_a_menu_is_not_left_lit() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0xe8ecf4, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let mut s = sample();
    s.edit("studio");
    let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
    let mut o = glass_ui::diagnostics::Observer::proof(&host)?;
    let mut now = |s: &State, name: &str| -> Result<Vec<u8>> {
        host.animate_tree(draw(&ui, s, &t)?.tree, m)?;
        film(&mut o, 450, name)?.pop().ok_or("a frame".into())
    };
    // The clear middle of the fifth action row.
    let lit = |px: &[u8]| px[((ACTIONS + 4 * ACTION + 15) * W + 640) as usize * 4..][..4].to_vec();
    let clear = lit(&now(&s, "menu-0")?);
    s.hovered(Some(34), [500., 480.], false);
    assert_ne!(lit(&now(&s, "menu-1")?), clear);
    s.context(0, [226., 300.]);
    now(&s, "menu-2")?;
    s.hovered(Some(MENU + 1), [300., 360.], false);
    assert_eq!(
        lit(&now(&s, "menu-3")?),
        clear,
        "the pointer is in the menu"
    );
    s.menu_key(27);
    assert_eq!(lit(&now(&s, "menu-4")?), clear, "closed");
    Ok(())
}
/// Another row at the same place, or a heading's height lower: the old picture and words fade
/// together, then the new ones come together, whatever else moves around them.
#[test]
fn a_row_changes_as_one_thing() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0xe8ecf4, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let row_area = |v: &View| (v.areas.iter()).find(|a| a.0 == TOP + 2).map(|a| a.1);
    for heading in [false, true] {
        let mut s = sample();
        s.edit("studio");
        let view = draw(&ui, &s, &t)?;
        let old = row_area(&view).ok_or("row")?;
        let mut host = ui.host(Kind::Panel, &view.tree, 100, false)?;
        let mut o = glass_ui::diagnostics::Observer::proof(&host)?;
        let first = film(&mut o, 300, "row-before")?.pop().ok_or("a frame")?;
        if heading {
            // What typing "se" after "s" did: the first Settings page where an app stood.
            let page = shell::Hit::Page("Sound settings", GLASS_PAGE);
            s.rows[2] = Row {
                target: Target::Local(page),
                title: "Sound settings".into(),
                note: String::new(),
                stale: false,
            };
        } else {
            s.rows.swap(2, 3);
        }
        let view = draw(&ui, &s, &t)?;
        let new = row_area(&view).ok_or("row")?;
        assert_eq!(heading, new != old);
        host.animate_tree(view.tree.clone(), m)?;
        follow_bar(&host)?;
        let way = film(&mut o, 600, "row-after")?;
        let last = way.last().ok_or("a frame")?;
        // How much of what rests in `x` of a row is drawn, 0 to 1 (against the empty glass).
        let ink = |px: &[u8], [left, top, _, _]: [u32; 4], x: &std::ops::Range<u32>| -> f32 {
            let mut sum = 0u32;
            for y in top + 4..top + 36 {
                let at = |x: u32| ((y * W + left + x) * 4) as usize;
                for x in x.clone() {
                    let far = px[at(x) + 1].abs_diff(px[at(4) + 1]);
                    sum += u32::from(far.saturating_sub(6));
                }
            }
            sum as f32
        };
        let shares = |px: &[u8], rest: &[u8], area| {
            [11..38, 48..300].map(|x| ink(px, area, &x) / ink(rest, area, &x))
        };
        // The emptiest frame parts the old row from the new one.
        let sum = |px: &Vec<u8>| shares(px, last, new).iter().sum::<f32>();
        let gap = (0..way.len())
            .min_by(|a, b| sum(&way[*a]).total_cmp(&sum(&way[*b])))
            .ok_or("a frame")?;
        assert!(
            sum(&way[gap]) < 0.5,
            "old and new together: {}",
            sum(&way[gap])
        );
        let mut fading = 0;
        for (i, px) in way.iter().enumerate() {
            let [icon, words] = match i < gap {
                true => shares(px, &first, old),
                false => shares(px, last, new),
            };
            assert!(
                (icon - words).abs() < 0.3,
                "{i}: icon {icon}, words {words}"
            );
            fading += usize::from((0.1..0.9).contains(&words));
        }
        assert!(
            fading > 1,
            "{fading} of {} frames, heading {heading}",
            way.len()
        );
    }
    Ok(())
}
/// While an arrow key is held the bar stands on the picked row after every step: it ran several
/// rows behind the preview and caught up once the key was let go.
#[test]
fn the_bar_keeps_up_with_a_held_arrow_key() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0xe8ecf4, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let mut s = sample();
    s.edit("studio");
    let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
    let mut o = glass_ui::diagnostics::Observer::proof(&host)?;
    film(&mut o, 300, "held-0")?;
    let mut shown = s.pick;
    for step in 1..8 {
        s.navigate(40, false, false);
        // A slow test PC must not turn the held key into single steps.
        s.jump = step > 1;
        let pace = s.pace(std::mem::replace(&mut shown, s.pick), m);
        assert_eq!(pace.instant, step > 1);
        let view = draw(&ui, &s, &t)?;
        host.animate_tree(view.tree.clone(), pace)?;
        follow_bar(&host)?;
        let way = film(&mut o, 80, &format!("held-{step}"))?;
        let id = TOP + s.slot(s.pick);
        let [x, y, ..] = (view.areas.iter().find(|a| a.0 == id)).ok_or("row")?.1;
        let px = way.last().ok_or("a frame")?;
        // Left of the icon, close to the row's top and bottom.
        let blue = [4, 36].map(|dy| {
            let at = (((y + dy) * W + x + 6) * 4) as usize;
            px[at] > px[at + 2].saturating_add(90)
        });
        assert!(step == 1 || blue == [true; 2], "step {step}: {blue:?}");
    }
    // Let go: whatever moves the pick next (mouse, wheel, late result) glides.
    s.navigate(40, false, false);
    s.jump = true;
    assert!(s.pace(shown, m).instant);
    assert!(!s.pace(shown, m).instant);
    Ok(())
}
/// Every line of a row's name is the resting picture without the bar or the one on it.
#[test]
fn a_name_turns_white_where_the_bar_is() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0xe8ecf4, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let mut s = sample();
    s.edit("studio");
    let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
    let mut o = glass_ui::diagnostics::Observer::proof(&host)?;
    let rows = [0, 3].map(|i| {
        let v = draw(&ui, &s, &t).expect("view");
        (v.areas.iter())
            .find_map(|a| (a.0 == TOP + i).then_some(a.1[1]))
            .expect("row")
    });
    let mut show = |pick: usize, ms: u64, name: &str| -> Result<Vec<Vec<u8>>> {
        s.pick = pick;
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        follow_bar(&host)?;
        film(&mut o, ms, name)
    };
    let still = |v: Vec<Vec<u8>>| v.into_iter().next_back().ok_or("a frame");
    let first = still(show(0, 700, "bar-0")?)?;
    let last = still(show(3, 700, "bar-3")?)?;
    // Back, then away again before it has landed.
    let mut way = show(0, 700, "bar-back")?;
    way.extend(show(3, 60, "bar-way")?);
    way.extend(show(0, 700, "bar-end")?);
    let line = |px: &[u8], y: u32| px[((y * W + 62) * 4) as usize..][..160 * 4].to_vec();
    let same = |a: &[u8], b: &[u8]| a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) < 14);
    let mut moving = 0;
    for frame in &way {
        for top in rows {
            // Lines like the first resting picture only, the last one only, and neither.
            let (mut a, mut b, mut odd) = (0, 0, 0);
            for y in top..top + 40 {
                let now = line(frame, y);
                match [&first, &last].map(|still| same(&now, &line(still, y))) {
                    [true, false] => a += 1,
                    [false, true] => b += 1,
                    [false, false] => odd += 1,
                    _ => {}
                }
            }
            // (the bar's own soft edge)
            assert!(odd <= 4, "{odd} lines of neither colour");
            moving += usize::from(a > 4 && b > 4);
        }
    }
    assert!(moving > 0, "seen on its way: {} frames", way.len());
    Ok(())
}
#[cfg(test)]
fn typed(s: &mut State, words: &str) {
    s.selected = true;
    s.edit(words);
}
#[test]
fn a_text_after_qr_makes_a_card_for_it() {
    let mut s = sample();
    typed(&mut s, "qr Meet at 5");
    assert!(s.rows[0].target == Target::Qr("Meet at 5".into()) && s.has_card());
    assert_eq!(s.actions(), [(SHOW_CODE, "Enter")]);
    assert!(s.card.is_none(), "nothing is made before Enter");
    assert_eq!(s.chord(false, false), Some(0));
    assert!(!s.activate(0, false), "Spotlight stays open");
    let left = s.card_left().expect("a code");
    assert!(left > Duration::from_secs(58) && left <= CARD_LIFE);
    // Shown, Enter or a click on Close turns the card back, and so does the first Esc.
    assert_eq!(s.actions(), [("Close", "Enter")]);
    assert!(!s.activate(0, false), "Spotlight stays open");
    assert!(s.card.is_some() && s.shown().is_none(), "on its way back");
    assert_eq!(s.actions(), [(SHOW_CODE, "Enter")]);
    assert!(!s.turn_back(), "the next Esc closes Spotlight");
    assert!(
        !s.activate(0, false) && s.shown().is_some(),
        "and once more"
    );
    assert!(s.turn_back() && !s.turn_back());
    let live = include_str!("search.rs");
    let live = &live[live.find("\npub fn run(watch").expect("run")..];
    let esc = "Event::Close | Event::Activate(ESC) if s.turn_back() => {}";
    let ends = "Event::Close | Event::Activate(ESC) => break,";
    assert!(live.find(esc).expect("the code") < live.find(ends).expect("the end"));
    // A minute later it goes by itself.
    s.show_code();
    if let Some(card) = &mut s.card {
        card.until = std::time::Instant::now();
    }
    assert_eq!(s.card_left(), Some(Duration::ZERO));
    // Another row, or another letter, covers it.
    s.cover();
    assert!(s.card.is_some());
    s.pick = 1;
    s.cover();
    assert!(s.card.is_none());
    s.pick = 0;
    s.show_code();
    s.edit("!");
    assert!(s.card.is_none());
    typed(&mut s, &format!("qr {}", "a".repeat(214)));
    assert_eq!(s.rows[0].note, "Too long for a code");
    assert!(s.actions().is_empty() && !s.has_card());
    typed(&mut s, "qr");
    assert!(s.rows.iter().any(|r| r.target == Target::Say(1)));
    assert!(s.rows.iter().all(|r| !matches!(r.target, Target::Qr(_))));
    // The row that reads a code off the screen keeps its place above.
    s.grab = true;
    typed(&mut s, "qr code");
    assert!(s.rows[0].target == Target::Command(Cmd::Qr));
    assert!(s.rows[1].target == Target::Qr("code".into()));
}
#[test]
fn a_link_and_an_answer_offer_their_code() {
    let mut s = sample();
    s.grab = true;
    for (words, text) in [
        (
            "github.com",
            spotlight::as_url("github.com").expect("a link"),
        ),
        ("6*7", "42".into()),
    ] {
        typed(&mut s, words);
        let at = s.actions().iter().position(|a| a.0 == AS_QR);
        assert!(!s.activate(at.expect("the action"), false), "{words}");
        assert!(s.rows[s.pick].target == Target::Qr(text), "{words}");
        assert!(s.card.is_some(), "{words}");
    }
    // A new app list does not take the code off the screen.
    s.refreshed();
    assert!(s.card.is_some());
    // From the Web filter too.
    s.chip = 5;
    typed(&mut s, "github.com");
    let at = s.actions().iter().position(|a| a.0 == AS_QR);
    s.activate(at.expect("the action"), false);
    assert!(s.chip == 0 && s.card.is_some());
}
#[test]
fn the_hotspots_code_is_made_only_for_a_click_on_show_code() {
    let mut s = sample();
    let never = || -> mpsc::Receiver<Reply> { panic!("the password is not asked for") };
    let said = |s: &mut State, reply| {
        let (tx, rx) = mpsc::channel();
        s.asked = Some(rx);
        tx.send(reply).expect("waits");
        assert!(s.hotspot_said());
    };
    typed(&mut s, "qr hotspot");
    assert!(s.rows[0].target == Target::Hotspot && s.wants_hotspot());
    assert!(s.actions().is_empty());
    s.uncover(|| true, never);
    // Off: said so, and nothing to click.
    said(&mut s, Reply::On(false));
    assert_eq!(s.rows[0].note, "Turn on Mobile hotspot first");
    assert!(s.actions().is_empty() && !s.wants_hotspot());
    s.uncover(|| true, never);
    // On: Enter and a click on the row leave it covered.
    typed(&mut s, "qr hotspot");
    said(&mut s, Reply::On(true));
    assert_eq!(s.actions(), [(SHOW_CODE, "Click")]);
    assert_eq!((s.chord(false, false), s.click_row(0)), (None, None));
    assert!(!s.activate(0, false) && s.card.is_none());
    // Not without keeping it out of recordings.
    s.uncover(|| false, never);
    assert!(s.card.is_none() && s.asked.is_none() && s.rows[0].stale);
    let code = || phone_qr::encode("WIFI:T:WPA;S:Test;P:not-a-real-one;;");
    let (tx, rx) = mpsc::channel();
    s.uncover(|| true, || rx);
    tx.send(Reply::Code(code())).expect("waits");
    assert!(s.hotspot_said() && s.card.is_some());
    assert_eq!(s.chord(false, false), Some(0), "Enter closes it now");
    // Windows gives no code: the line stays and nothing asks again.
    s.card = None;
    said(&mut s, Reply::Code(None));
    assert_eq!(s.rows[0].note, "Windows didn't give the code");
    assert!(!s.wants_hotspot() && s.actions() == [(SHOW_CODE, "Click")]);
    // Late, on another row: never shown.
    s.card = None;
    s.pick = 1;
    said(&mut s, Reply::Code(code()));
    assert!(s.card.is_none());
    s.pick = 0;
    said(&mut s, Reply::Code(code()));
    s.park();
    assert!(s.card.is_none() && s.asked.is_none());
}
#[test]
fn the_colour_row_keeps_the_last_colours() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.refresh_providers("spotlight_colors = FF3060;30C060;3060FF", false);
    for words in ["color", "colour", "pick color"] {
        typed(&mut s, words);
        assert!(s.rows[0].target == Target::Colour, "{words}");
    }
    let view = draw(&ui, &s, &t)?;
    let chips = view.targets.iter().filter(|id| COLOURS.contains(id));
    assert_eq!(chips.copied().collect::<Vec<_>>(), [40, 41, 42]);
    // The one under the pointer shows its value.
    s.hovered(Some(41), [1., 1.], false);
    assert_eq!(s.hover, Some(41));
    // Enter closes Spotlight and the loupe starts, once.
    assert!(!s.picker && s.activate(0, false) && std::mem::take(&mut s.picker));
    let mut host = ui.host(Kind::Panel, &view.tree, 100, false)?;
    let mut o = Observer::proof(&host)?;
    film(&mut o, 300, "colours")?;
    host.set_tree(draw(&ui, &s, &t)?.tree)?;
    film(&mut o, 300, "colours-value")?;
    Ok(())
}
/// Hidden window: the card turns over in place, and its back holds the white sheet.
#[test]
fn the_qr_card_turns_over_to_its_code() -> Result<()> {
    let ui = Ui::new_proof()?;
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    for (name, bg) in [("dark", 0x182233), ("light", 0xe8ecf4)] {
        let t = Theme::new(bg, 0, false);
        let mut s = sample();
        typed(&mut s, "qr https://example.com/a/longer/path/of/this/link");
        let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
        let mut o = Observer::proof(&host)?;
        // The code's edges between black and white, where the front has no words: a light
        // card is as white as the sheet, and only a code changes so often.
        let code = |px: &[u8]| -> usize {
            let edges = |y: u32| {
                let line = &px[((y * W + 489) * 4) as usize..][..(CARD_W * 4) as usize];
                let dark: Vec<bool> = line.chunks(4).map(|p| p[1] < 128).collect();
                dark.windows(2).filter(|w| w[0] != w[1]).count()
            };
            (330..360).map(edges).sum()
        };
        let front = film(&mut o, 400, &format!("qr-front-{name}"))?;
        assert!(code(front.last().expect("a frame")) < 40);
        s.show_code();
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        host.turn_over(CARD, SIDES, true, m)?;
        let turn = film(&mut o, 1200, &format!("qr-back-{name}"))?;
        let seen: Vec<usize> = turn.iter().map(|px| code(px)).collect();
        assert!(seen[0] < 40, "the front first: {seen:?}");
        assert!(*seen.last().expect("a frame") > 300, "{seen:?}");
        // Closed: it turns back in many frames, and nothing jumps when its back is taken away.
        assert!(s.turn_back());
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        let done = host.batched(|h| h.turn_over(CARD, SIDES, false, m))?;
        let turn = film(&mut o, 1200, &format!("qr-closed-{name}"))?;
        assert!(done.finished());
        let seen: Vec<usize> = turn.iter().map(|px| code(px)).collect();
        assert!(seen[0] > 300, "the code first: {seen:?}");
        assert!(turn.len() > 4 && *seen.last().expect("a frame") < 40);
        s.card.as_mut().ok_or("a card")?.back = Some(done);
        assert!(s.turned_back() && s.card.is_none());
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        let rest = turn.last().ok_or("a frame")?;
        for px in film(&mut o, 400, &format!("qr-again-{name}"))? {
            let far = px.iter().zip(rest).filter(|(a, b)| a.abs_diff(**b) > 24);
            assert!(far.count() < 40, "a jump at the end");
        }
    }
    Ok(())
}
#[test]
fn clean_starts_the_cleaning_mode_or_says_why_not() {
    let mut s = sample();
    for words in ["clean", "Cleaning", "cleaning mode"] {
        typed(&mut s, words);
        assert!(s.rows[0].target == Target::Command(Cmd::Clean), "{words}");
        assert!(s.rows[0].note.contains("Hold Esc"), "{words}");
    }
    assert_eq!(s.actions(), [("Run", "Enter")]);
    assert!(!s.activate(0, true) && !s.clean, "never in a fixture");
    assert!(!s.start_cleaning(Some("Not during a call")) && !s.clean);
    assert!(s.rows[0].stale && s.rows[0].note == "Not during a call");
    assert!(s.start_cleaning(None) && std::mem::take(&mut s.clean));
}
#[test]
fn a_citys_time_has_a_globe_and_other_answers_have_none() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    typed(&mut s, "time in tokyo");
    assert!(s.earth().is_some_and(|e| e.globe.moving()));
    let v = draw(&ui, &s, &t)?;
    // Its row names the city; what is copied is the time alone.
    let words = s.words(&s.rows[0]);
    assert!(words.starts_with(&s.rows[0].title) && words.ends_with(" in Tokyo"));
    assert!(!s.rows[0].title.contains("Tokyo"));
    assert_eq!(s.sign(&s.rows[0]), '\u{e823}');
    // It can be taken hold of, and lies on none of the words or actions.
    assert_eq!(v.tree.hit(629, 220, &v.targets), Some(EARTH));
    assert_eq!(v.targets.len(), v.areas.len());
    let first = v.areas.iter().find(|a| a.0 == 30).ok_or("an action")?.1;
    assert!(124 + EARTH_SIDE < EARTH_WORDS && EARTH_WORDS + 60 < first[1]);
    let mut actions = v.areas.iter().filter(|a| (30..40).contains(&a.0));
    assert!(actions.clone().count() == 2 && actions.all(|a| a.1[1] + a.1[3] <= 508));
    for words in ["6*7", "time in unknown", "studio"] {
        typed(&mut s, words);
        assert!(s.earth().is_none(), "{words}");
        assert!(s.turn_earth()?.is_none(), "{words}: nothing runs");
    }
    // Reduce motion: there at once.
    s.still = true;
    typed(&mut s, "time in london");
    assert!(s.earth().is_some() && s.turn_earth()?.is_none());
    s.park();
    assert!(s.earth.is_none(), "no picture is kept");
    Ok(())
}
/// Hidden window: the ball turns in many frames, then nothing is drawn any more; a drag turns it
/// away and it comes back.
#[test]
fn the_globe_turns_to_the_city_and_rests() -> Result<()> {
    let ui = Ui::new_proof()?;
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    for (name, bg) in [("dark", 0x182233), ("light", 0xe8ecf4)] {
        let t = Theme::new(bg, 0, false);
        let mut s = sample();
        let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
        typed(&mut s, "time in tokyo");
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        let mut o = Observer::proof(&host)?;
        let earth = |px: &[u8]| -> Vec<u8> {
            let rows = 124..124 + EARTH_SIDE;
            rows.flat_map(|y| {
                let at = ((y * W + 629 - EARTH_SIDE / 2) * 4) as usize;
                px[at..at + (EARTH_SIDE * 4) as usize].to_vec()
            })
            .collect()
        };
        let mut run = |s: &mut State, host: &mut glass_ui::Host| -> Result<usize> {
            let (mut turned, mut seen) = (0, vec![]);
            while let Some(picture) = s.turn_earth()? {
                host.replace(EARTH, picture)?;
                turned += 1;
                Input::pump(&mut [])?;
                glass_ui::flush_frame()?;
                o.inspect_fixture(None, |_, _, px| seen.push(earth(px)))?;
            }
            seen.dedup();
            // (a test build needs 50 ms and more for a frame)
            assert!(turned > 3 && seen.len() > 2, "{turned} {}", seen.len());
            film(&mut o, 500, &format!("globe-{name}"))?;
            let rest = film(&mut o, 400, "globe-rest")?;
            assert!(rest.is_empty(), "{} frames at rest", rest.len());
            Ok(turned)
        };
        run(&mut s, &mut host)?;
        let there = s.earth().ok_or("globe")?.still.clone();
        let globe = |s: &mut State| s.earth.as_mut().map(|e| e.globe.drag(0.9, 0.2));
        globe(&mut s).ok_or("globe")?;
        run(&mut s, &mut host)?;
        assert!(s.earth().ok_or("globe")?.still != there, "away");
        assert!(s.earth.as_mut().is_some_and(|e| e.globe.release()));
        run(&mut s, &mut host)?;
        assert!(s.earth().ok_or("globe")?.still == there, "and back");
        assert!(s.turn_earth()?.is_none());
    }
    // What one frame costs at this screen's 200 % (told, not judged: a test build is slow).
    let mut earth = Earth::new(Globe::new([35.7, 139.7], now(), false), 2.);
    let start = std::time::Instant::now();
    let frames = (0..60).take_while(|_| earth.turn(1. / 120.)).count();
    let each = start.elapsed().as_secs_f64() * 1000. / frames as f64;
    println!("globe frame at 200 %: {each:.2} ms");
    Ok(())
}
/// A date question answers on top, in a large row; the files and the web stay below.
#[test]
fn a_date_question_leads_and_enter_copies_it() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    typed(&mut s, "days until tomorrow");
    assert!(s.rows[0].target == Target::Day && s.rows[0].title.starts_with("1 day · "));
    assert_eq!(s.group(0), "Top hit");
    assert!(s.rows.iter().any(|r| r.target == Target::Web));
    assert_eq!(s.actions(), [("Copy answer", "Enter"), (AS_QR, "")]);
    assert!(!s.activate(0, true), "a preview copies nothing");
    let v = draw(&ui, &s, &t)?;
    let area = |v: &View, id| v.areas.iter().find(|a| a.0 == id).map(|a| a.1);
    assert_eq!(area(&v, TOP), Some([14, LIST + HEADING, 408, 64]));
    // The row under it starts below it, and every action is clear of the rim.
    s.rows.insert(
        1,
        Row::found(walk::samples(std::path::Path::new(r"C:\Fixture")).remove(0)),
    );
    let next = area(&draw(&ui, &s, &t)?, TOP + 1).ok_or("a row")?;
    assert!(next[1] >= LIST + HEADING + 65);
    // With a date alone nothing counts; other text has no such answer.
    typed(&mut s, "3 weeks from today");
    assert!(s.rows[0].target == Target::Day && s.count.is_none());
    for other in [
        "45",
        "6*7",
        "14 march.pdf",
        "3 weeks",
        "note days until christmas",
    ] {
        typed(&mut s, other);
        assert!(s.rows.iter().all(|r| r.target != Target::Day), "{other}");
        assert!(s.dated.is_none());
    }
    // Another filter asks for something else.
    typed(&mut s, "days until tomorrow");
    s.chip = 2;
    s.update();
    assert!(s.rows.iter().all(|r| r.target != Target::Day));
    Ok(())
}
/// The number rises to its end on screen in under half a second, then nothing runs.
#[test]
fn the_days_count_up_and_rest() -> Result<()> {
    let ui = Ui::new_proof()?;
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    for (name, bg) in [("dark", 0x182233), ("light", 0xe8ecf4)] {
        let t = Theme::new(bg, 0, false);
        let mut s = sample();
        typed(&mut s, "days since 1 jan 2000");
        let end = s.dated.as_ref().and_then(|d| d.count).ok_or("a count")?;
        assert_eq!(s.count.as_ref().map(|c| c.shown), Some(0));
        let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        follow_bar(&host)?;
        let mut o = Observer::proof(&host)?;
        let (start, mut seen) = (std::time::Instant::now(), vec![0]);
        while let Some(changed) = s.count_up() {
            if changed {
                s.show_count(&ui, &mut host, &t)?;
                seen.push(s.count.as_ref().map_or(0, |c| c.shown));
                if seen.len() == 6 {
                    film(&mut o, 40, &format!("day-counting-{name}"))?;
                }
            }
            glass_ui::flush_frame()?;
        }
        assert!(start.elapsed() < Duration::from_millis(1500));
        assert!(seen.len() > 5 && seen.is_sorted(), "{seen:?}");
        assert_eq!(seen.last(), Some(&end));
        film(&mut o, 400, &format!("day-{name}"))?;
        assert!(film(&mut o, 200, "day-rest")?.is_empty(), "it rests");
        // One more letter: the same answer stays as it stands.
        s.edit(" ");
        assert!(s.count_up().is_none());
        // Another answer counts on from the number on screen.
        s.edit("");
        typed(&mut s, "days since 1 jan 2001");
        assert!(
            s.count
                .as_ref()
                .is_some_and(|c| c.from == 0 || c.from == end)
        );
        typed(&mut s, "3 weeks from today");
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        film(&mut o, 500, &format!("day-date-{name}"))?;
        // Reduce motion: the end at once.
        s.still = true;
        typed(&mut s, "days since 1 jan 2000");
        assert!(s.count_up().is_none());
        assert_eq!(s.count.as_ref().map(|c| c.shown), Some(end));
    }
    Ok(())
}
/// Typed letter by letter, the answer stands from "mar" on and its number is never set back.
#[test]
fn a_date_answer_stays_while_its_name_is_typed() {
    for (start, rest) in [
        ("days until 14 mar", "ch"),
        ("weeks since 14 sep", "tember"),
        ("days until fri", "day"),
    ] {
        let mut s = sample();
        typed(&mut s, start);
        let title = s.rows[0].title.clone();
        let count = s.count.as_mut().expect("a count");
        count.shown = count.to;
        let end = count.to;
        for c in rest.chars() {
            s.edit(&c.to_string());
            assert!(s.rows[0].target == Target::Day, "{}", s.query);
            assert_eq!(s.rows[0].title, title, "{}", s.query);
            assert_eq!(s.count.as_ref().map(|c| c.shown), Some(end));
        }
        s.edit("x");
        assert!(s.rows.iter().all(|r| r.target != Target::Day));
    }
}
/// The bar on its way from a row to a taller one above: its square middle is never longer than its
/// round ends, and it never reaches below where it stood.
#[test]
fn the_bar_grows_as_one_round_shape() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0xe8ecf4, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let mut s = sample();
    typed(&mut s, "days until tomorrow");
    let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
    let mut o = Observer::proof(&host)?;
    // The first and last blue line of a column.
    let blue = |px: &[u8], x: u32| -> Option<(u32, u32)> {
        let mut lines = (LIST..500).filter(|y| {
            let at = ((y * W + x) * 4) as usize;
            px[at] > px[at + 2].saturating_add(90)
        });
        let first = lines.next()?;
        Some((first, lines.next_back().unwrap_or(first)))
    };
    let mut ends = vec![];
    for (step, pick) in [1, 0, 1].into_iter().enumerate() {
        s.pick = pick;
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        follow_bar(&host)?;
        let way = film(&mut o, 600, &format!("bar-grows-{step}"))?;
        let spans: Vec<_> = (way.iter())
            .filter_map(|px| Some([blue(px, 16)?, blue(px, 14 + 396)?]))
            .collect();
        let last = spans.last().ok_or("a bar")?[1];
        for [round, middle] in &spans {
            // (a column 2 in from the side misses 5 lines at each corner)
            let more = [round.0.abs_diff(middle.0), middle.1.abs_diff(round.1)];
            assert!(more.iter().all(|n| *n <= 7), "{step}: {round:?} {middle:?}");
            let floor = ends.last().map_or(500, |e: &(u32, u32)| e.1.max(last.1));
            assert!(middle.1 <= floor + 1, "{step}: {middle:?} below {floor}");
        }
        let heights: std::collections::HashSet<_> = spans.iter().map(|[_, (a, b)]| b - a).collect();
        assert!(step == 0 || heights.len() > 3, "seen growing: {heights:?}");
        ends.push(last);
    }
    Ok(())
}
/// B134: the file that answers late becomes the top hit: the bar fades over to it from the web
/// row, it never flies up across the empty list. The arrows still glide.
#[test]
fn the_bar_never_flies_up_from_the_web_row() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0xe8ecf4, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let mut s = sample();
    typed(&mut s, "gr_lonx");
    assert!(s.body() == 0 && s.rows[0].target == Target::Web);
    // (as the loop does at each opening)
    s.stood = s.stands();
    let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
    let mut o = Observer::proof(&host)?;
    follow_bar(&host)?;
    film(&mut o, 400, "web-before")?;
    let blue = |px: &[u8], y: u32| {
        let at = ((y * W + 16) * 4) as usize;
        px[at] > px[at + 2].saturating_add(90)
    };
    let web = BOTTOM - ROW;
    let file = shell::Hit::Item {
        path: r"C:\Fixture\gr_lonx.txt".into(),
        folder: false,
        modified: 1,
    };
    s.accept(Found::Hits(s.revision, vec![file]));
    s.stand_bar();
    assert_eq!((s.pick, s.bar), (0, 1));
    host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
    follow_bar(&host)?;
    let mut way = vec![];
    for i in 0..12 {
        way.append(&mut film(&mut o, 40, &format!("web-way-{i}"))?);
    }
    let last = way.last().ok_or("a frame")?;
    let top = (LIST..web).find(|&y| blue(last, y)).ok_or("the bar")?;
    let under = top + ROW;
    assert!(under < web, "{top} {under} {web}");
    for px in &way {
        let lit: Vec<u32> = (under..web).filter(|&y| blue(px, y)).collect();
        assert!(lit.is_empty(), "the bar is on its way up: {lit:?}");
    }
    // The old one leaves while the new one comes (glass-ui holds the arrival a moment, so they
    // are both faint in between): neither is cut.
    let faint = |px: &[u8], y: u32| {
        let at = ((y * W + 16) * 4) as usize;
        px[at] > px[at + 2].saturating_add(20)
    };
    let both = |px: &Vec<u8>| faint(px, top + ROW / 2) && faint(px, web + ROW / 2);
    assert!(way.iter().any(both), "crossed over");
    assert!(!blue(last, web + ROW / 2));
    s.navigate(40, false, false);
    s.stand_bar();
    assert_eq!((s.pick, s.bar), (1, 1), "the arrows keep the bar");
    host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
    follow_bar(&host)?;
    let way = film(&mut o, 500, "web-arrow")?;
    let between = |px: &Vec<u8>| (under..web).any(|y| blue(px, y));
    assert!(way.iter().any(between), "it still glides");
    Ok(())
}
/// Spotlight's tree through `retone`, light to dark: the plate fades over, it does not jump.
#[test]
fn the_panel_fades_to_the_other_tone() -> Result<()> {
    let ui = Ui::new_proof()?;
    let light = Theme::new(0xe8ecf4, 0, false);
    let dark = Theme::new(0x182233, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let mut s = sample();
    typed(&mut s, "studio");
    let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &light)?.tree, 100, false)?;
    let mut o = Observer::proof(&host)?;
    follow_bar(&host)?;
    let mut way = film(&mut o, 300, "tone-before")?;
    host.retone(draw(&ui, &s, &dark)?.tree, m)?;
    way.append(&mut film(&mut o, 300, "tone-after")?);
    // (bare plate, left of the filter chips)
    let at = ((100 * W + 8) * 4 + 1) as usize;
    let mut greys: Vec<u8> = way.iter().map(|px| px[at]).collect();
    greys.dedup();
    assert!(greys.len() > 2, "{greys:?}");
    assert!(greys.last() < greys.first(), "{greys:?}");
    Ok(())
}
/// Into a folder that is read a moment later, and back: the old names are gone before the new
/// ones can be read.
#[test]
fn a_folder_turn_never_shows_two_lists() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0xe8ecf4, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let mut s = sample();
    typed(&mut s, "studio");
    let folder = shell::Hit::Item {
        path: r"C:\Fixture\Studio archive".into(),
        folder: true,
        modified: 1,
    };
    s.accept(Found::Hits(s.revision, vec![folder]));
    s.pick = (s.rows.iter())
        .position(|r| r.title == "Studio archive")
        .ok_or("the folder")?;
    let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
    let mut o = Observer::proof(&host)?;
    follow_bar(&host)?;
    let first = film(&mut o, 300, "turn-before")?;
    let mut before = first.last().ok_or("a frame")?.clone();
    for way in [Way::In, Way::Out] {
        s.turn_page(way, &ui, &mut host, &t, m)?;
        let mut frames = vec![];
        if let Some(dir) = s.unread() {
            frames.append(&mut film(&mut o, 25, "turn-reads")?);
            s.reading = Some(walk::ask(dir, true));
            assert!(s.folder_read());
        }
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        follow_bar(&host)?;
        for i in 0..4 {
            frames.append(&mut film(&mut o, 50, &format!("turn-{way:?}-{i}"))?);
        }
        frames.append(&mut film(&mut o, 500, &format!("turn-{way:?}-end"))?);
        // The ink of the names, but not on the bar (it glides on through the turn).
        let ink = |px: &[u8]| -> u32 {
            let at = |x: u32, y: u32| px[((y * W + x) * 4 + 1) as usize];
            let blue = |y: u32| {
                let p = &px[((y * W + 16) * 4) as usize..][..3];
                p[0] > p[2].saturating_add(12)
            };
            (LIST..500)
                .filter(|&y| !(y - 2..=y + 2).any(blue))
                .flat_map(|y| (50..300).map(move |x| (x, y)))
                .map(|(x, y)| u32::from(at(4, y).saturating_sub(at(x, y)).saturating_sub(12)))
                .sum()
        };
        let last = frames.last().ok_or("a frame")?.clone();
        let least = frames.iter().map(|px| ink(px)).min().ok_or("a frame")?;
        let whole = ink(&before).min(ink(&last));

        assert!(least * 100 < whole * 30, "{way:?}: {least} of {whole}");
        before = last;
        (s.slide, s.left) = (None, None);
    }
    Ok(())
}
/// The words under the picture move down for the globe with the buttons, never through them.
#[test]
fn the_button_never_runs_through_the_words() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0xe8ecf4, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let mut s = sample();
    typed(&mut s, "time in toky");
    assert!(s.rows[0].target == Target::Web);
    let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
    let mut o = Observer::proof(&host)?;
    film(&mut o, 300, "words-before")?;
    for (words, name) in [
        ("time in tokyo", "words-down"),
        ("time in toky", "words-up"),
    ] {
        typed(&mut s, words);
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        follow_bar(&host)?;
        let mut way = vec![];
        for i in 0..3 {
            way.append(&mut film(&mut o, 40, &format!("{name}-{i}"))?);
        }
        way.append(&mut film(&mut o, 500, name)?);
        let mut tops = std::collections::HashSet::new();
        for px in &way {
            let at = |x: u32, y: u32| px[((y * W + x) * 4 + 1) as usize];
            // The first button's fill, left of its words.
            let Some(top) =
                (240..480).find(|&y| (y + 6..y + 20).all(|y| at(459, y).abs_diff(at(450, y)) > 4))
            else {
                continue;
            };
            tops.insert(top);
            let through = (top + 3..top + 27)
                .flat_map(|y| (560..700).map(move |x| (x, y)))
                .filter(|&(x, y)| at(459, y).abs_diff(at(x, y)) > 60);
            assert!(through.count() == 0, "{name}: words in the button at {top}");
        }
        assert!(tops.len() > 3, "seen moving: {tops:?}");
    }
    Ok(())
}
/// The faintest words of the list keep 4.5:1 over a black button and over white paper, wherever
/// the glass slider stands.
#[test]
fn small_words_read_over_any_page() {
    for tone in [0x182233, 0xe8ecf4] {
        for wash in [0, 0x3a6ea5] {
            let t = Theme::new(tone, wash, false);
            for g in 0..=100 {
                glass_sys::tint::force_liquid(Some(g));
                for page in [0xff000000, 0xffffffff] {
                    let ground = shade(&t).map_or(tinted(&t, page), |c| {
                        assert!(c >> 24 < 0xc0, "still glass");
                        glass_ui::over(c, tinted(&t, page))
                    });
                    for ink in [t.ink, t.muted] {
                        let c = contrast(ink, ground);
                        assert!(c >= 4.5, "{tone:x} {wash:x} at {g} on {page:x}: {c:.2}");
                    }
                }
            }
            glass_sys::tint::force_liquid(None);
        }
    }
}
/// The dim is the glass's own: it opens and closes with it, and no edge of it shows on the way.
#[test]
fn the_dim_grows_with_the_glass() -> Result<()> {
    let ui = Ui::new_proof()?;
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    for (name, bg) in [("dark", 0x182233), ("light", 0xe8ecf4)] {
        let t = Theme::new(bg, 0, false);
        assert!(shade(&t).is_some());
        let mut s = sample();
        // Over the bare desktop the glass has no dim.
        s.plain = true;
        assert!(draw(&ui, &s, &t)?.tree.rect_of(SHADE).is_none());
        s.plain = false;
        assert!(draw(&ui, &s, &t)?.tree.rect_of(SHADE).is_some());
        let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
        let mut o = Observer::proof(&host)?;
        film(&mut o, 300, "dim-0")?;
        for words in ["studio", ""] {
            typed(&mut s, words);
            host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
            follow_bar(&host)?;
            let mut way = film(&mut o, 60, &format!("dim-{name}-{}-way", words.len()))?;
            way.append(&mut film(
                &mut o,
                500,
                &format!("dim-{name}-{}", words.len()),
            )?);
            let mut ends = std::collections::HashSet::new();
            for px in &way {
                // (left of every row and line)
                let at = |y: u32| px[((y * W + 8) * 4 + 3) as usize];
                let end = (30..H).find(|y| at(*y) < 40).unwrap_or(H);
                ends.insert(end);
                for y in 30..end.saturating_sub(24) {
                    assert!(
                        at(y).abs_diff(at(30)) < 10,
                        "{name}: an edge at {y} of {end}"
                    );
                }
            }
            assert!(ends.len() > 3, "seen growing: {ends:?}");
        }
    }
    Ok(())
}
#[test]
fn the_new_commands_are_found_by_their_words() {
    let mut s = sample();
    for (words, cmd) in [
        ("camera mirror", Cmd::Mirror),
        ("teleprompter", Cmd::Prompter),
        ("pin", Cmd::Pin),
        ("text lens", Cmd::Lens),
        ("scrolling screenshot", Cmd::ScrollShot),
    ] {
        s.selected = true;
        s.edit(words);
        assert!(
            s.rows.iter().any(|r| r.target == Target::Command(cmd)),
            "{words}"
        );
    }
    s.selected = true;
    s.edit("teleprompter");
    assert_eq!(s.actions(), [("Run", "Enter"), (EDIT_SCRIPT, AT_FOLDER)]);
    // A preview starts nothing.
    for words in ["teleprompter", "text lens"] {
        s.selected = true;
        s.edit(words);
        assert!(!s.activate(0, true) && !s.lens);
    }
    s.selected = true;
    s.edit("pin a piece");
    assert!(s.rows[0].target == Target::Command(Cmd::Pin));
    assert!(!s.activate(0, true) && !s.pin);
}
/// The loop as it is written, without the tests that stand in this file.
#[cfg(test)]
fn run_text() -> &'static str {
    let live = include_str!("search.rs");
    let live = &live[live.find("\npub fn run(watch").expect("run")..];
    &live[..live.find("\nfn rounded(").expect("end")]
}
/// The picker comes as Spotlight goes, with the focus given back; no empty 300 ms between.
#[test]
fn the_pin_picker_starts_before_the_close() {
    let live = run_text();
    let live = &live[live.find("drop(focus);").expect("focus")..];
    let start = live.find("crate::pin::start()").expect("started here");
    assert!(start < live.find("close(&mut host").expect("close"));
    let old = concat!("once_closed(crate::pin", "::start)");
    assert!(!include_str!("search.rs").contains(old));
}
/// B135: the tone is asked again while Spotlight is open, and put on without movement.
#[test]
fn the_tone_behind_is_followed_while_open() {
    let live = run_text();
    let ask = live.find(concat!("host.tone_", "behind(")).expect("asked");
    assert!(ask < live.find(concat!("host.re", "tone(")).expect("put on"));
}
/// Every row that opens Glass Settings keeps the fading Spotlight out of that window's glass.
#[test]
fn rows_of_glass_settings_are_marked_before_they_run() {
    let page = |uri| Target::Local(shell::Hit::Page("Dock", uri));
    assert!(Target::Setting("glass_liquid", "Appearance", ' ').opens_glass_settings());
    assert!(page(GLASS_PAGE).opens_glass_settings());
    assert!(!page("ms-settings:bluetooth").opens_glass_settings());
    assert!(!Target::Web.opens_glass_settings());
    let live = run_text();
    let mark = live.find("opens_glass_settings()").expect("marked");
    assert!(mark < live.find("s.activate(a, fixture)").expect("run"));
}
/// A paste into a program with higher rights says so; it is never dropped in silence.
#[test]
fn a_paste_that_windows_would_drop_is_told() {
    let live = run_text();
    let ask = live.find("takes_input(front)").expect("asked");
    let paste = live.find("island_actions::paste(front)").expect("paste");
    let say = live.find("crate::pill::say_admin_paste").expect("told");
    assert!(ask < paste && paste < say);
}
#[test]
fn a_late_answer_keeps_the_order_and_the_pick() {
    let file = shell::Hit::Item {
        path: r"C:\Fixture\blur.rs".into(),
        folder: false,
        modified: 1,
    };
    let page = |t: &Target| matches!(t, Target::Local(shell::Hit::Page(..)));
    let option = |t: &Target| matches!(t, Target::Setting(..));
    // ("menus" only guesses a Glass page, "Menu Bar")
    for (words, both) in [("blur", false), ("blu", true), ("menus", false)] {
        let mut s = sample();
        s.options = true;
        s.edit(words);
        let before = s.targets();
        assert_eq!(before.iter().any(page), both, "{words}: a guess is noise");
        assert!(before.iter().any(option), "{words}");
        if words == "blur" {
            assert!(matches!(before[0], Target::Setting("glass_liquid", ..)));
        }
        assert_eq!(s.pick, 0);
        s.accept(Found::Hits(s.revision, vec![file.clone()]));
        let shown = before.iter().filter(|t| !t.tail()).count();
        assert!(s.targets()[..shown] == before[..shown], "{words}: moved");
        assert_eq!(s.pick, 0, "{words}");
        assert!(s.rows[shown].target == Target::Local(file.clone()));
        assert!(s.rows[shown + 1..].iter().all(|r| r.target.tail()));
    }
}
#[test]
fn space_is_offered_only_when_it_looks() {
    let mut s = sample();
    s.edit("zzfile");
    let hit = shell::Hit::Item {
        path: r"C:\Fixture\zzfile.png".into(),
        folder: false,
        modified: 0,
    };
    s.accept(Found::Hits(s.revision, vec![hit]));
    let hint = |s: &State| s.actions().iter().find(|a| a.0 == LOOK).map(|a| a.1);
    s.pick = 0;
    assert!(hint(&s) == Some("") && !s.space_looks());
    s.navigate(40, false, false);
    s.navigate(38, false, false);
    assert!(hint(&s) == Some("Space") && s.space_looks());
    s.edit(".");
    s.pick = s
        .rows
        .iter()
        .position(|r| r.title == "zzfile.png")
        .expect("still there");
    assert!(hint(&s) == Some("") && !s.space_looks());
}
#[test]
fn an_options_page_name_is_whole_and_clear_of_the_option() -> Result<()> {
    let ui = Ui::new_proof()?;
    for name in settings_window::page_names() {
        let [cut, whole] = [NOTE_PAGE, 600].map(|room| ui.label(name, 11., 400, room, false, 0));
        assert_eq!(cut?.size(), whole?.size(), "{name}");
    }
    let t = Theme::new(0x182233, 0, false);
    let mut s = sample();
    s.options = true;
    s.edit("lyrics");
    let v = draw(&ui, &s, &t)?;
    let mut seen = 0;
    for (i, row) in s.rows.iter().enumerate() {
        if !matches!(row.target, Target::Setting(..)) {
            continue;
        }
        seen += 1;
        let on = v.row(s.slot(i)).ok_or("a row on screen")?;
        let of = |p| v.tree.rect_of(part(on, p));
        let (words, page) = (
            of(Part::Words).ok_or("words")?,
            of(Part::Age).ok_or("page")?,
        );
        let whole = ui.label(&row.note, 11., 400, 600, false, 0)?.size().0;
        assert_eq!(page[2], whole, "{}", row.note);
        assert!(
            words[0] + words[2] < page[0],
            "{}: {words:?} {page:?}",
            row.title
        );
    }
    assert!(seen > 0);
    Ok(())
}
/// Another kind of row: its title waits until the last one has gone from the same place.
#[test]
fn two_titles_never_stand_on_each_other() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(0xe8ecf4, 0, false);
    let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
    let mut s = sample();
    s.options = true;
    typed(&mut s, "studio");
    let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
    let mut o = Observer::proof(&host)?;
    let ink = |px: &[u8]| -> u32 {
        let at = |x: u32, y: u32| px[((y * W + x) * 4 + 1) as usize];
        (246..272)
            .flat_map(|y| (470..790).map(move |x| (x, y)))
            .map(|(x, y)| u32::from(at(450, y).saturating_sub(at(x, y)).saturating_sub(12)))
            .sum()
    };
    let before = film(&mut o, 400, "titles-0")?;
    let mut before = ink(before.last().ok_or("a frame")?);
    for words in ["zzqq", "days until tomorrow", "studio"] {
        typed(&mut s, words);
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        follow_bar(&host)?;
        let mut way = film(&mut o, 60, &format!("titles-{words}-way"))?;
        way.append(&mut film(&mut o, 500, &format!("titles-{words}"))?);
        let end = ink(way.last().ok_or("a frame")?);
        let least = way.iter().map(|px| ink(px)).min().ok_or("a frame")?;
        let whole = before.min(end);
        assert!(
            whole > 0 && least * 100 < whole * 30,
            "{words}: {least} of {whole}"
        );
        before = end;
    }
    Ok(())
}
#[test]
fn glass_options_stand_above_the_web_row_and_say_their_page() {
    let mut s = sample();
    s.options = true;
    s.edit("blur");
    let at = |s: &State, f: fn(&Target) -> bool| s.rows.iter().position(|r| f(&r.target));
    let option = at(&s, |t| matches!(t, Target::Setting("glass_liquid", ..))).expect("option");
    let row = &s.rows[option];
    assert_eq!(
        (row.note.as_str(), row.group()),
        ("Appearance", "Glass settings")
    );
    assert!(option < at(&s, |t| *t == Target::Web).expect("web"));
    s.pick = option;
    assert_eq!(s.actions(), [("Open in Settings", "Enter")]);
    assert!(!s.activate(0, true));
    // Two letters are not enough, and a preview without the switch has none.
    let settings = |s: &State| {
        s.rows
            .iter()
            .any(|r| matches!(r.target, Target::Setting(..)))
    };
    s.selected = true;
    s.edit("bl");
    assert!(!settings(&s));
    s.options = false;
    s.selected = true;
    s.edit("blur");
    assert!(!settings(&s));
}
