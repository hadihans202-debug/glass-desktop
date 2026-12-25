//! Desktop stacks: desktop files as piles by kind on the desktop layer. A pile fans
//! its files out along the Dock's Mac-style arc. Names never reach logs or pictures.
use crate::{Act, BLUE, Frame, Look, Result, rect, text};
use glass_ui::{Node, Paint, Role, Ui};

/// Display order; anything else is "Other", folders are "Folders".
const KINDS: [(&str, &[&str]); 7] = [
    (
        "Images",
        &[
            "jpg", "jpeg", "jfif", "png", "gif", "bmp", "webp", "heic", "heif", "avif", "tif",
            "tiff", "svg", "ico", "raw", "dng", "cr2", "nef", "arw",
        ],
    ),
    (
        "Documents",
        &[
            "pdf", "doc", "docx", "dot", "dotx", "xls", "xlsx", "xlsm", "csv", "ppt", "pptx",
            "odt", "ods", "odp", "rtf", "txt", "md", "epub", "one", "xps",
        ],
    ),
    (
        "Videos",
        &[
            "mp4", "mkv", "mov", "avi", "wmv", "webm", "m4v", "flv", "mpg", "mpeg", "3gp", "ts",
        ],
    ),
    (
        "Audio",
        &[
            "mp3", "wav", "flac", "aac", "m4a", "ogg", "opus", "wma", "aiff", "mid",
        ],
    ),
    (
        "Archives",
        &[
            "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso", "cab",
        ],
    ),
    (
        "Installers",
        &["exe", "msi", "msix", "msixbundle", "appx", "appxbundle"],
    ),
    ("Shortcuts", &["lnk", "url", "website", "appref-ms"]),
];
const ORDER: [&str; 9] = [
    "Images",
    "Documents",
    "Videos",
    "Audio",
    "Archives",
    "Installers",
    "Shortcuts",
    "Folders",
    "Other",
];
/// Files fanned out of a pile; the rest is one "more" row.
pub const MAX: usize = 10;
pub const WIDTH: u32 = 660;
const CELL: [u32; 2] = [88, 96];
const ROW: u32 = 46;

#[derive(Clone)]
pub struct File {
    pub name: String,
    pub folder: bool,
    pub time: u64,
    /// None in fixtures: nothing can be opened, moved or deleted.
    pub path: Option<std::path::PathBuf>,
    /// The shell's thumbnail at the fan icon's pixel size (live files only).
    pub thumb: Option<glass_sys::pilot_data::Image>,
}

pub fn kind_of(name: &str, folder: bool) -> &'static str {
    if folder {
        return "Folders";
    }
    let ext = name
        .rsplit_once('.')
        .map_or("", |(_, e)| e)
        .to_ascii_lowercase();
    KINDS
        .iter()
        .find(|(_, list)| list.contains(&ext.as_str()))
        .map_or("Other", |k| k.0)
}
/// Piles in display order, newest first in each; shortcuts only when asked (they're apps).
pub fn group(files: &[File], shortcuts: bool) -> Vec<(&'static str, Vec<usize>)> {
    let mut piles: Vec<(&'static str, Vec<usize>)> = ORDER
        .iter()
        .filter(|k| shortcuts || **k != "Shortcuts")
        .map(|k| (*k, vec![]))
        .collect();
    for (i, f) in files.iter().enumerate() {
        let k = kind_of(&f.name, f.folder);
        if let Some(p) = piles.iter_mut().find(|p| p.0 == k) {
            p.1.push(i)
        }
    }
    piles.retain(|p| !p.1.is_empty());
    for p in &mut piles {
        p.1.sort_by(|a, b| files[*b].time.cmp(&files[*a].time))
    }
    piles
}
pub fn colour(kind: &str) -> u32 {
    let own = match kind {
        "Images" => 0xffbf5af2,
        "Documents" => 0xff0a84ff,
        "Videos" => 0xffff453a,
        "Audio" => 0xffff375f,
        "Archives" => 0xffac8e68,
        "Installers" => 0xff5e5ce6,
        "Shortcuts" => 0xff64a0ff,
        "Folders" => 0xff32ade6,
        _ => 0xff8e8e93,
    };
    glass_sys::tint::hue(own, 0xff8e8e93)
}
#[test]
fn mono_piles_and_badges_are_grey() -> Result<()> {
    use glass_sys::tint;
    tint::force_switches(Some(tint::MONO));
    for kind in ["Images", "Documents", "Videos", "Audio", "Folders", "Other"] {
        assert_eq!(colour(kind), 0xff8e8e93, "{kind}");
    }
    let ui = glass_ui::Ui::new_proof()?;
    let badge = crate::badge(&ui, 'x', 0xff0a84ff, 32, 1)?;
    assert!(matches!(
        badge.paint(),
        glass_ui::Paint::Rect {
            argb: 0xff8e8e93,
            ..
        }
    ));
    tint::force_switches(None);
    assert_eq!(colour("Images"), 0xffbf5af2);
    Ok(())
}
pub fn glyph(kind: &str) -> char {
    match kind {
        "Images" => '\u{e91b}',
        "Documents" => '\u{e8a5}',
        "Videos" => '\u{e714}',
        "Audio" => '\u{e8d6}',
        "Archives" => '\u{e7b8}',
        "Installers" => '\u{ecaa}',
        "Shortcuts" => '\u{e71b}',
        "Folders" => '\u{e8b7}',
        _ => '\u{e7c3}',
    }
}
/// The Dock fan's arc (0, 4, 16, 36 DIP for four rows) stretched over n rows.
pub fn fan_offset(j: usize, n: usize) -> u32 {
    if n < 2 {
        return 0;
    }
    let (j, last) = (j.min(n - 1) as u32, (n - 1) as u32);
    (36 * j * j + last * last / 2) / (last * last)
}
/// Piles fill the right-hand column top-down, then the next column to its left (Mac).
pub fn pile_at(i: usize, height: u32) -> [u32; 2] {
    let per = ((height.saturating_sub(16)) / CELL[1]).max(1) as usize;
    let (col, row) = ((i / per) as u32, (i % per) as u32);
    [WIDTH - 16 - CELL[0] * (col + 1), 16 + row * CELL[1]]
}
pub fn fixture() -> Vec<File> {
    let names = [
        "Beach 01.jpg",
        "Beach 02.jpg",
        "Beach 03.jpg",
        "Sunset.png",
        "Mountains.heic",
        "Poster.webp",
        "Sketch.png",
        "Plan.svg",
        "Garden.jpg",
        "Lake.jpg",
        "Snow.jpg",
        "City.jpg",
        "Budget.xlsx",
        "Notes.md",
        "Report.pdf",
        "Clip.mp4",
        "Song.flac",
        "Backup.zip",
        "Setup.msi",
        "Editor.lnk",
        "Projects",
        "Readme",
    ];
    names
        .iter()
        .enumerate()
        .map(|(i, n)| File {
            name: (*n).into(),
            folder: *n == "Projects",
            time: 1000 - i as u64,
            path: None,
            thumb: None,
        })
        .collect()
}
/// The owner's Desktop and the Public Desktop. Live mode only.
pub fn read() -> Vec<File> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
    let mut out = vec![];
    for id in [&FOLDERID_Desktop, &FOLDERID_PublicDesktop] {
        // SAFETY: the shell returns a COM string that is freed right after copying.
        let Some(dir) = (unsafe {
            SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None)
                .ok()
                .and_then(|p| {
                    let s = p.to_string().ok();
                    CoTaskMemFree(Some(p.0.cast()));
                    s
                })
        }) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(m) = e.metadata() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if m.file_attributes() & 6 != 0 || name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            out.push(File {
                name,
                folder: m.is_dir(),
                time: m.creation_time().max(m.last_write_time()),
                path: Some(e.path()),
                thumb: None,
            })
        }
    }
    // Scan everything, keep the newest: directory order says nothing about age.
    out.sort_by_key(|f| std::cmp::Reverse(f.time));
    out.truncate(KEEP);
    out
}
/// Newest files kept for stacks (the fan shows at most MAX per kind).
pub const KEEP: usize = 2000;
/// Thumbnails kept in memory between reads.
const THUMBS: usize = 160;

/// Closing stacks must wake the worker even when no more files change.
/// The stop event travels through the same queue as directory notifications.
pub struct Updates {
    files: std::sync::mpsc::Receiver<Vec<File>>,
    signal: std::sync::mpsc::Sender<Signal>,
}
enum Signal {
    Refresh,
    Stop,
}
impl Updates {
    pub fn try_recv(&self) -> std::result::Result<Vec<File>, std::sync::mpsc::TryRecvError> {
        self.files.try_recv()
    }
}
impl Drop for Updates {
    fn drop(&mut self) {
        let _ = self.signal.send(Signal::Stop);
    }
}
fn refresh(changed: &std::sync::mpsc::Receiver<Signal>) -> bool {
    if !matches!(changed.recv(), Ok(Signal::Refresh)) {
        return false;
    }
    // Coalesce copies for 400 ms. Never swallow shutdown while draining a burst.
    std::thread::sleep(std::time::Duration::from_millis(400));
    !changed
        .try_iter()
        .any(|signal| matches!(signal, Signal::Stop))
}

#[test]
fn closing_stacks_wakes_idle_and_debouncing_workers() {
    for copying in [false, true] {
        let (signal, changed) = std::sync::mpsc::channel();
        let watcher = signal.clone();
        let updates = Updates {
            files: std::sync::mpsc::channel().1,
            signal,
        };
        if copying {
            watcher.send(Signal::Refresh).expect("file change");
        }
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(refresh(&changed));
        });
        drop(updates);
        assert_eq!(
            wait.recv_timeout(std::time::Duration::from_secs(2)),
            Ok(false)
        );
    }
}

/// Live Desktop: read on a worker, again 400 ms after the Desktop folders change,
/// with shell thumbnails (fan icon size, `px`) for the files a fan can show.
pub fn watch(px: u32, wake: impl Fn() + Send + 'static) -> Updates {
    use std::{collections::HashMap, sync::mpsc::channel};
    let (tx, rx) = channel();
    let (signal, changed) = channel();
    let poke = signal.clone();
    std::thread::spawn(move || {
        let Ok(_com) = glass_sys::status::Worker::new() else {
            return;
        };
        let _watches: Vec<_> = [crate::files::desktop_dir().ok(), public_desktop()]
            .into_iter()
            .flatten()
            .filter_map(|d| {
                let poke = poke.clone();
                glass_sys::preview::Changes::names(&d, move || {
                    let _ = poke.send(Signal::Refresh);
                })
                .ok()
            })
            .collect();
        let mut cache: HashMap<(std::path::PathBuf, u64), glass_sys::pilot_data::Image> =
            HashMap::new();
        loop {
            let mut files = read();
            let mut wanted = HashMap::new();
            for (_, list) in group(&files, true) {
                for &i in list.iter().take(MAX) {
                    if let Some(p) = &files[i].path {
                        let key = (p.clone(), files[i].time);
                        let img = cache.get(&key).cloned().or_else(|| {
                            glass_sys::pilot_data::file_preview(p, px.clamp(16, 256)).ok()
                        });
                        if let Some(img) = img {
                            files[i].thumb = Some(img.clone());
                            wanted.insert(key, img);
                        }
                    }
                }
            }
            // Capped: only what a fan can show right now survives.
            cache = wanted.into_iter().take(THUMBS).collect();
            if tx.send(files).is_err() {
                return;
            }
            wake();
            if !refresh(&changed) {
                return;
            }
        }
    });
    Updates { files: rx, signal }
}
fn public_desktop() -> Option<std::path::PathBuf> {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
    // SAFETY: the shell returns a COM string that is freed right after copying.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_PublicDesktop, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(Into::into)
    }
}

fn tile(ui: &Ui, kind: &str, size: u32, key: usize) -> Result<Node> {
    let g = ui
        .symbol(glyph(kind), size as f32 * 0.46, 0xffffffff)?
        .keyed(key + 1);
    let (w, h) = g.size();
    Ok(rect(size, size, colour(kind), size as f32 * 0.24)?
        .keyed(key)
        .with_children(vec![(
            (size - w.min(size)) / 2,
            (size - h.min(size)) / 2,
            g,
        )])?)
}
/// Fade a colour for piles behind an open fan.
fn dimmed(argb: u32, dim: bool) -> u32 {
    if dim {
        argb & 0xffffff | ((argb >> 24) * 38 / 100) << 24
    } else {
        argb
    }
}
fn pill(ui: &Ui, look: Look, s: &str, max: u32, on: bool, dim: bool, key: usize) -> Result<Node> {
    let ink = if on {
        0xffffffff
    } else {
        dimmed(look.ink(), dim)
    };
    let label = text(ui, s, 12., 500, max, ink)?.keyed(key + 1);
    let (w, h) = label.size();
    let plate = if on {
        rect(w + 20, 26, BLUE, 13.)?.keyed(key)
    } else if dim {
        rect(w + 20, 26, dimmed(look.tile(), true), 13.)?.keyed(key)
    } else {
        look.plate(w + 20, 26, 13., key)?
    };
    Ok(plate.with_children(vec![(10, (26 - h.min(26)) / 2, label)])?)
}
/// Logical offset from a fan row (right edge, top) back to its pile.
pub fn home(row: [u32; 4], pile: [u32; 2]) -> [f32; 2] {
    [
        (pile[0] + CELL[0] / 2) as f32 - (row[0] + row[2]) as f32,
        pile[1] as f32 - row[1] as f32,
    ]
}

/// Piles down the right edge, wrapping left. Piles never move; `open` fans that
/// pile out into the free space left of every pile, and dims the others.
pub fn render(
    ui: &Ui,
    look: Look,
    files: &[File],
    piles: &[(&'static str, Vec<usize>)],
    open: Option<usize>,
    hover: Option<usize>,
    height: u32,
) -> Result<Frame> {
    render_note(ui, look, files, piles, open, hover, height, None)
}
/// `note`: a short line left of the piles (below an open fan), e.g. a failed move.
#[allow(clippy::too_many_arguments)]
pub fn render_note(
    ui: &Ui,
    look: Look,
    files: &[File],
    piles: &[(&'static str, Vec<usize>)],
    open: Option<usize>,
    hover: Option<usize>,
    height: u32,
    note: Option<&str>,
) -> Result<Frame> {
    let mut below = 8;
    let mut parts = vec![];
    let mut hits = vec![];
    let mut left = WIDTH;
    for (p, (kind, list)) in piles.iter().enumerate() {
        let key = 100 + p * 10;
        let [x, y] = pile_at(p, height);
        if x < CELL[0] || y + CELL[1] > height {
            break;
        }
        let dim = open.is_some_and(|o| o != p);
        let on = hover == Some(key) || open == Some(p);
        let mut kids = vec![];
        let cards = list.len().min(3) as u32;
        for c in (0..cards).rev() {
            // Back cards peek up and to the right, lighter: a pile, not a slab.
            let n = if c == 0 && !dim {
                tile(ui, kind, 50, key + 1)?
            } else if c == 0 {
                let g = ui
                    .symbol(glyph(kind), 23., dimmed(0xffffffff, true))?
                    .keyed(key + 2);
                rect(50, 50, dimmed(colour(kind), true), 12.)?
                    .keyed(key + 1)
                    .with_children(vec![crate::center(0, 0, 50, 50, g)])?
            } else {
                let a = (0xff - 0x48 * c) << 24;
                rect(50, 50, dimmed(colour(kind) & 0xffffff | a, dim), 12.)?
                    .keyed(key + 3 + c as usize)
            };
            kids.push(((CELL[0] - 50) / 2 + 4 * c, 8 + 6 - 4 * c, n));
        }
        let one = list.len() == 1;
        let label = format!(
            "{} {}",
            list.len(),
            if one {
                kind.strip_suffix('s').unwrap_or(kind)
            } else {
                kind
            }
        );
        let name = pill(ui, look, &label, CELL[0] + 24, false, dim, key + 7)?;
        let (w, _) = name.size();
        let cell = rect(CELL[0], CELL[1], if on { look.tile() } else { 0 }, 14.)?
            .keyed(key)
            .accessible(&label, Role::Button)
            .with_children(kids)?;
        parts.push((x, y, cell));
        // The pill may be wider than the cell: centre it on the pile, inside the host.
        let nx = (x + CELL[0] / 2)
            .saturating_sub(w / 2)
            .min(WIDTH.saturating_sub(w));
        parts.push((nx, y + 66, name));
        left = left.min(x).min(nx);
        hits.push((key, [x, y, CELL[0], CELL[1]], Act::Pile(p)));
    }
    if let Some(p) = open
        && let Some((kind, list)) = piles.get(p)
    {
        let shown = list.len().min(MAX);
        let more = list.len() - shown;
        let n = shown + usize::from(more > 0);
        let [_, py] = pile_at(p, height);
        let top = py.min(height.saturating_sub(n as u32 * ROW + 16)).max(8);
        for j in 0..n {
            let key = 1000 + j * 10;
            let on = hover == Some(key);
            let (label, icon) = if j < shown {
                let icon = match &files[list[j]].thumb {
                    Some(img) => {
                        let m = img.width.max(img.height).max(1);
                        let (w, h) = ((38 * img.width / m).max(1), (38 * img.height / m).max(1));
                        Node::leaf(38, 38, Paint::Empty)?
                            .keyed(key + 5)
                            .with_children(vec![(
                                (38 - w) / 2,
                                (38 - h) / 2,
                                Node::leaf(
                                    w,
                                    h,
                                    Paint::Image {
                                        width: img.width,
                                        height: img.height,
                                        bgra: img.pixels.clone(),
                                    },
                                )?
                                .keyed(key + 6),
                            )])?
                    }
                    None => tile(ui, kind, 38, key + 5)?,
                };
                (files[list[j]].name.clone(), Some(icon))
            } else {
                (format!("{more} more in File Explorer"), None)
            };
            let name = pill(ui, look, &label, 210, on, false, key + 2)?;
            let (nw, _) = name.size();
            let w = nw + 8 + 40;
            let mut kids = vec![(0, (ROW - 26) / 2, name)];
            if let Some(icon) = icon {
                kids.push((nw + 8, (ROW - 38) / 2, icon));
            }
            let inner = Node::leaf(w, ROW, Paint::Empty)?
                .keyed(key + 1)
                .with_children(kids)?;
            let x = left.saturating_sub(12 + w + fan_offset(j, n));
            let y = top + j as u32 * ROW;
            if y + ROW > height {
                break;
            }
            below = y + ROW + 8;
            parts.push((
                x,
                y,
                Node::leaf(w, ROW, Paint::Empty)?
                    .keyed(key)
                    .accessible(&label, Role::Button)
                    .with_children(vec![(0, 0, inner)])?,
            ));
            hits.push((
                key,
                [x, y, w, ROW],
                if j < shown {
                    Act::File(list[j])
                } else {
                    Act::More
                },
            ));
        }
    }
    if let Some(note) = note {
        let n = pill(ui, look, note, 260, false, false, 900)?;
        let (w, h) = n.size();
        parts.push((
            left.saturating_sub(12 + w),
            below.min(height.saturating_sub(h + 8)),
            n,
        ));
    }
    let tree = Node::leaf(WIDTH, height, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(parts)?;
    Ok(Frame { tree, hits })
}

/// Fan rows spring out of their pile and back into it, interruptibly (the same
/// spring channels retarget from the on-screen position and speed).
pub struct Fan {
    rows: Vec<(usize, glass_ui::Transform, [f32; 2])>,
    closing: Option<std::time::Instant>,
}
/// After a close starts, rebuild without rows once the spring has landed.
pub const FOLD_MS: u64 = 360;
impl Fan {
    /// Call right after the tree with the new rows is set, before the next commit.
    pub fn open(
        host: &glass_ui::Host,
        frame: &Frame,
        pile: [u32; 2],
        m: glass_ui::Motion,
    ) -> Result<Self> {
        let s = host.scale();
        let mut rows = vec![];
        for (j, h) in frame.hits.iter().filter(|h| h.0 >= 1000).enumerate() {
            let [dx, dy] = home(h.1, pile).map(|v| v * s);
            let id = h.0 + 1;
            if !m.instant && !m.fade {
                host.layer(id)?.SetOffset(windows_numerics::Vector3::new(
                    dx.round(),
                    dy.round(),
                    0.,
                ))?;
                host.seed(id, 0.6, 0.)?;
            }
            let mut t = host.anchored(id, [1., 0.5])?;
            t.target([0., 0.], [1., 1.], m)?;
            host.stagger(id, j, false, m)?;
            rows.push((id, t, [dx, dy]));
        }
        Ok(Self {
            rows,
            closing: None,
        })
    }
    /// Spring every row back into the pile; it fades only as it lands.
    pub fn close(&mut self, host: &glass_ui::Host, m: glass_ui::Motion) -> Result<()> {
        self.closing = Some(std::time::Instant::now());
        if m.instant || m.fade {
            return Ok(());
        }
        // A row that already left (moved to the Recycle Bin) is skipped.
        for (id, t, home) in &mut self.rows {
            if t.target(*home, [0.6, 0.6], m).is_ok() {
                let _ = crate::fx::fade_late(host, *id, FOLD_MS as f32, m);
            }
        }
        Ok(())
    }
    /// Reverse a close in flight: rows turn around from where they are.
    pub fn reopen(&mut self, host: &glass_ui::Host, m: glass_ui::Motion) -> Result<()> {
        self.closing = None;
        for (id, t, _) in &mut self.rows {
            if t.target([0., 0.], [1., 1.], m).is_ok() {
                let _ = crate::fx::fade_in(host, *id, m);
            }
        }
        Ok(())
    }
    pub fn rows(&self) -> usize {
        self.rows.len()
    }
    pub fn closing(&self) -> bool {
        self.closing.is_some()
    }
    /// The close has landed (or reduced motion): drop the rows now.
    pub fn folded(&self, m: glass_ui::Motion) -> bool {
        self.closing.is_some_and(|t| {
            m.instant || m.fade || t.elapsed() >= std::time::Duration::from_millis(FOLD_MS)
        })
    }
}

#[test]
fn kinds_piles_and_arc() {
    for (name, folder, kind) in [
        ("a.JPG", false, "Images"),
        ("r.pdf", false, "Documents"),
        ("m.mkv", false, "Videos"),
        ("b.tar.gz", false, "Archives"),
        ("setup.msi", false, "Installers"),
        ("App.lnk", false, "Shortcuts"),
        ("Photos.zip", true, "Folders"),
        ("README", false, "Other"),
        (".png", false, "Images"),
    ] {
        assert_eq!(kind_of(name, folder), kind, "{name}");
    }
    let f = |name: &str, time, folder| File {
        name: name.into(),
        folder,
        time,
        path: None,
        thumb: None,
    };
    let files = [
        f("n.xyz", 1, false),
        f("a.lnk", 2, false),
        f("Work", 3, true),
        f("b.pdf", 4, false),
        f("c.png", 5, false),
        f("d.png", 9, false),
    ];
    let piles = group(&files, false);
    let summary: Vec<_> = piles.iter().map(|(k, v)| (*k, v.clone())).collect();
    assert_eq!(
        summary,
        [
            ("Images", vec![5, 4]),
            ("Documents", vec![3]),
            ("Folders", vec![2]),
            ("Other", vec![0])
        ]
    );
    assert!(group(&files, true).iter().any(|p| p.0 == "Shortcuts"));
    assert_eq!(
        (0..4).map(|j| fan_offset(j, 4)).collect::<Vec<_>>(),
        [0, 4, 16, 36]
    );
    assert_eq!(fan_offset(9, 10), 36);
    assert!((1..10).all(|j| fan_offset(j, 10) >= fan_offset(j - 1, 10)));
    assert_eq!(fan_offset(0, 1), 0);
    // Nine kinds on a short screen wrap into a second column instead of vanishing.
    assert_eq!(pile_at(0, 500), [WIDTH - 104, 16]);
    assert_eq!(pile_at(5, 500), [WIDTH - 192, 16]);
    assert!((0..9).all(|i| pile_at(i, 500)[1] + CELL[1] <= 500));
}
#[test]
fn piles_stay_put_and_fan_never_covers_them() -> Result<()> {
    let ui = Ui::new()?;
    let look = Look::new(|_| None, 0xf0e8d8);
    let files = fixture();
    let piles = group(&files, false);
    let closed = render(&ui, look, &files, &piles, None, None, 520)?;
    let pile_rects = |f: &Frame| -> Vec<[u32; 4]> {
        f.hits.iter().filter(|h| h.0 < 1000).map(|h| h.1).collect()
    };
    for open in 0..piles.len() {
        let f = render(&ui, look, &files, &piles, Some(open), None, 520)?;
        assert_eq!(pile_rects(&f), pile_rects(&closed), "piles moved");
        let rows: Vec<_> = f.hits.iter().filter(|h| h.0 >= 1000).collect();
        assert!(!rows.is_empty());
        // Every row sits left of every pile and its (possibly wider) label.
        for r in &rows {
            for p in pile_rects(&f) {
                assert!(r.1[0] + r.1[2] + 12 <= p[0], "row over pile");
            }
        }
    }
    Ok(())
}
