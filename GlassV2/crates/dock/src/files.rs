//! Files dragged over the Dock: the Trash takes them, and an app that says it opens every one of
//! them lights up, takes them and hops once. Folders are kept in the Dock, wherever else on it they
//! are dropped. The rest shows the "no drop" cursor.
use super::*;
use glass_sys::desktop::dock::{Carries, Carry, Drops, Tile, open_in, openers_of, recycle};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

/// What other threads answer: the running drag's number and the tiles that open it, and the
/// tiles whose app took a drop.
#[derive(Default)]
struct Answers {
    drag: u64,
    openers: Vec<usize>,
    took: Vec<usize>,
}
/// Shared by the Dock's scene and its window's drag hook (same thread).
#[derive(Default)]
pub(super) struct Files {
    /// "Open files dropped on an app" (Settings > Dock).
    pub on: Cell<bool>,
    /// The Trash tile on screen (physical [x, y, w, h]).
    trash: Cell<Option<[i32; 4]>>,
    /// Set by a drop on it: the next tick squashes the Trash.
    pub binned: Cell<bool>,
    /// The app tiles on screen.
    tiles: RefCell<Vec<(usize, [i32; 4], Tile)>>,
    /// The box round all tiles.
    dock: Cell<Option<[i32; 4]>>,
    /// Where a drag of files is over the Dock.
    over: Cell<Option<[i32; 2]>>,
    /// What the running drag holds, if it is all folders.
    folders: RefCell<Vec<Key>>,
    /// Folders dropped, for the Dock's loop to keep.
    kept: RefCell<Vec<Key>>,
    answers: Arc<Mutex<Answers>>,
}
/// More than this in one drag is no wish for tiles.
const FOLDERS: usize = 8;
/// The pins for a drag that holds only folders; empty for any other.
fn folders_of(files: &[PathBuf]) -> Vec<Key> {
    if files.len() > FOLDERS {
        return vec![];
    }
    (files.iter())
        .map(|f| {
            // (the pin is the path in small letters: it must still be that folder)
            f.is_dir()
                .then(|| folder_key(f))
                .flatten()
                .filter(|k| matches!(k, Key::Folder(p) if std::path::Path::new(p).is_dir()))
        })
        .collect::<Option<_>>()
        .unwrap_or_default()
}
fn held(answers: &Mutex<Answers>) -> std::sync::MutexGuard<'_, Answers> {
    answers.lock().unwrap_or_else(PoisonError::into_inner)
}
impl Files {
    /// The tiles as they lie now.
    pub fn place(&self, slots: &[Slot], targets: &HashMap<usize, [i32; 4]>) {
        self.trash.set(
            slots
                .iter()
                .find(|s| s.item.key == Key::Fixed(glass_core::dock::Fixed::Trash))
                .and_then(|s| targets.get(&s.id).copied()),
        );
        let rects = slots.iter().filter_map(|s| targets.get(&s.id).copied());
        self.dock.set(away::spot(rects, 0));
        *self.tiles.borrow_mut() = slots
            .iter()
            .filter_map(|s| {
                let Key::App(identity) = &s.item.key else {
                    return None;
                };
                let w = &s.item.windows;
                let tile = Tile {
                    identity: identity.clone(),
                    exe: (w.first().map(|w| w.path.clone())).filter(|p| !p.is_empty()),
                    aumid: w.iter().find_map(|w| w.aumid.clone()),
                    pids: w.iter().map(|w| w.pid).collect(),
                };
                Some((s.id, *targets.get(&s.id)?, tile))
            })
            .collect();
    }
    /// A drag of files is over the Dock: it stays out.
    pub fn busy(&self) -> bool {
        self.over.get().is_some()
    }
    /// The app under the drag, once it is known to open the files.
    pub fn lit(&self) -> Option<usize> {
        let at = self.over.get()?;
        let answers = held(&self.answers);
        (self.tiles.borrow().iter())
            .find(|(id, tile, _)| inside(at, *tile) && answers.openers.contains(id))
            .map(|t| t.0)
    }
    /// The tiles whose app took a drop since the last look.
    pub fn took(&self) -> Vec<usize> {
        std::mem::take(&mut held(&self.answers).took)
    }
    /// The folders dropped on the Dock since the last look.
    pub fn kept(&self) -> Vec<Key> {
        self.kept.take()
    }
    /// The drag holds folders and is over the Dock. An app under it does not count: none opens one.
    fn takes(&self, at: [i32; 2]) -> bool {
        !self.folders.borrow().is_empty() && self.dock.get().is_some_and(|r| inside(at, r))
    }
    /// Another drag, or none: a late answer to the last one counts no more.
    fn next(&self, over: Option<[i32; 2]>) -> u64 {
        self.over.set(over);
        self.folders.take();
        let mut a = held(&self.answers);
        a.openers.clear();
        a.drag += 1;
        a.drag
    }
    /// True: the files are taken at this point of the screen.
    fn carry(&self, at: [i32; 2], carry: Carry) -> bool {
        let bin = self.trash.get().is_some_and(|r| inside(at, r));
        match carry {
            Carry::Enter(files) => {
                let drag = self.next(Some(at));
                self.folders.replace(folders_of(&files));
                if self.on.get() {
                    let tiles = self.tiles.borrow();
                    let tiles = tiles.iter().map(|(id, _, t)| (*id, t.clone())).collect();
                    let (answers, wake) = (self.answers.clone(), preview::wake());
                    openers_of(files, tiles, move |ids| {
                        let mut a = held(&answers);
                        if a.drag == drag {
                            a.openers = ids;
                            drop(a);
                            wake();
                        }
                    });
                }
                bin || self.takes(at)
            }
            Carry::Over => {
                self.over.set(Some(at));
                bin || self.lit().is_some() || self.takes(at)
            }
            Carry::Leave => {
                self.next(None);
                false
            }
            Carry::Drop(files) => {
                self.over.set(Some(at));
                let lit = self.lit().filter(|_| self.on.get());
                let keep = !bin && lit.is_none() && self.takes(at);
                let folders = self.folders.take();
                self.next(None);
                if bin {
                    self.binned.set(true);
                    recycle(files);
                } else if let Some(id) = lit
                    && let Some((_, _, tile)) = self.tiles.borrow().iter().find(|t| t.0 == id)
                {
                    let (answers, wake) = (self.answers.clone(), preview::wake());
                    open_in(tile.clone(), files, move || {
                        held(&answers).took.push(id);
                        wake();
                    });
                } else if keep {
                    self.kept.borrow_mut().extend(folders);
                    preview::wake()();
                }
                bin || lit.is_some() || keep
            }
        }
    }
}
/// How the Dock's window hears of files; let go before the window.
#[allow(dead_code, reason = "held for its Drop")]
pub(super) enum Hold {
    Ole(Carries),
    /// An elevated Dock gets no drag from File Explorer, only its drop: the Trash still works.
    Plain(Drops),
}
// shortcut: a file dragged out of the Dock's own stack opens in the app it is dropped on, but the
// app does not light up (that drag holds this thread's loop); drag on a worker if it is missed.
pub(super) fn accept(host: &Host, files: &Rc<Files>) -> Option<Hold> {
    let f = files.clone();
    if let Ok(c) = Carries::accept(host.hwnd(), move |at, c| f.carry(at, c)) {
        return Some(Hold::Ole(c));
    }
    let f = files.clone();
    let plain = Drops::accept(host.hwnd(), move |at, files| {
        if f.trash.get().is_some_and(|r| inside(at, r)) {
            f.binned.set(true);
            recycle(files)
        }
    });
    plain.ok().map(Hold::Plain)
}

#[cfg(test)]
impl Files {
    /// A drag at `at` that these tiles open.
    pub fn pretend(&self, at: Option<[i32; 2]>, openers: &[usize]) {
        self.next(at);
        held(&self.answers).openers = openers.to_vec();
    }
    pub fn pretend_took(&self, id: usize) {
        held(&self.answers).took.push(id);
    }
}
#[test]
fn only_an_app_that_opens_the_files_takes_them() {
    let f = Files::default();
    let app = |id: &str| Tile {
        identity: Identity::App(id.into()),
        exe: None,
        aumid: None,
        pids: vec![],
    };
    f.on.set(true);
    *f.tiles.borrow_mut() = vec![
        (16, [0, 0, 40, 40], app("one")),
        (32, [50, 0, 40, 40], app("two")),
    ];
    assert!(!f.carry([10, 10], Carry::Enter(vec![])), "not known yet");
    let drag = held(&f.answers).drag;
    held(&f.answers).openers = vec![16];
    assert!(f.carry([10, 10], Carry::Over) && f.lit() == Some(16) && f.busy());
    assert!(!f.carry([60, 10], Carry::Over) && f.lit().is_none());
    assert!(!f.carry([45, 10], Carry::Over), "between two tiles");
    // Gone: dark, and the number moved on, so a late answer is dropped.
    f.carry([0; 2], Carry::Leave);
    assert!(f.lit().is_none() && !f.busy() && held(&f.answers).drag != drag);
    f.pretend(Some([10, 10]), &[16]);
    assert!(f.carry([10, 10], Carry::Drop(vec![])) && !f.busy());
    // The Trash takes any file, with the switch off too; an app takes none then.
    f.on.set(false);
    f.trash.set(Some([100, 0, 40, 40]));
    assert!(f.carry([110, 10], Carry::Enter(vec![])));
    f.pretend(Some([10, 10]), &[16]);
    assert!(!f.carry([10, 10], Carry::Drop(vec![])));
    assert!(f.carry([110, 10], Carry::Drop(vec![])) && f.binned.take());
}
#[test]
fn a_folder_dropped_on_the_dock_is_kept() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("Dock-Folder-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("one.txt");
    std::fs::write(&file, "")?;
    // (`on` stays off: no worker asks the PC's apps)
    let f = Files::default();
    let one = Tile {
        identity: Identity::App("one".into()),
        exe: None,
        aumid: None,
        pids: vec![],
    };
    *f.tiles.borrow_mut() = vec![(16, [0, 0, 40, 40], one)];
    f.trash.set(Some([100, 0, 40, 40]));
    f.dock.set(Some([0, 0, 140, 40]));
    let (app, gap, trash, out) = ([10, 10], [60, 10], [110, 10], [60, 50]);
    let over = |files: &[PathBuf]| {
        let first = f.carry(gap, Carry::Enter(files.to_vec()));
        (
            first,
            [gap, app, trash, out].map(|at| f.carry(at, Carry::Over)),
        )
    };
    let folder = [dir.clone()];
    assert_eq!(over(&folder), (true, [true, true, true, false]));
    let trash_only = (false, [false, false, true, false]);
    assert_eq!(over(&[dir.clone(), file]), trash_only);
    assert_eq!(over(&vec![dir.clone(); FOLDERS + 1]), trash_only);
    assert_eq!(over(&[]), trash_only);
    // Windows does not know a capital dotted I by its small letters: its tile would be dead.
    let dotted = dir.join("\u{130}ki");
    std::fs::create_dir_all(&dotted)?;
    assert_eq!(over(&[dotted]), trash_only);
    // Never a drop at the Trash here: it would really go to the Recycle Bin.
    over(&folder);
    assert!(!f.carry(out, Carry::Drop(folder.to_vec())) && f.kept().is_empty());
    over(&folder);
    assert!(f.carry(gap, Carry::Drop(folder.to_vec())) && !f.busy());
    let want = dir.to_string_lossy().to_lowercase();
    let kept = f.kept();
    assert!(matches!(&kept[..], [Key::Folder(p)] if *p == want));
    assert!(f.kept().is_empty() && !f.binned.get());
    over(&folder);
    f.carry([0; 2], Carry::Leave);
    assert!(f.folders.borrow().is_empty() && !f.carry(gap, Carry::Over));
    std::fs::remove_dir_all(&dir)
}
#[test]
fn the_app_under_a_drag_glows_and_grows_and_goes_dark() -> Result<()> {
    let app = |p: &str| Item {
        key: Key::App(Identity::Exe(p.into())),
        pinned: true,
        windows: vec![],
    };
    let ui = Ui::new_proof()?;
    let slots = Cache::default().slots(
        [r"c:\test\one.exe", r"c:\test\two.exe", r"c:\test\three.exe"]
            .map(app)
            .into(),
        &HashMap::new(),
    );
    for reduced in [false, true] {
        let motion = Motion::resolve(
            Preset::Default,
            "layout",
            |k| (k == "reduce_motion" && reduced).then_some("1"),
            true,
            false,
            false,
        );
        let style = (48, Default::default(), 0x182233);
        let edge = Edge::Bottom;
        let mut s = Scene::present(&ui, None, slots.clone(), style, edge, motion, true)?;
        let mut shot = glass_ui::diagnostics::Observer::proof(&s.host)?;
        let (id, scale) = (s.keys[1], s.host.scale());
        let [x, y, w, h] = s.targets[&id];
        // One DIP inside the tile's left side at half its height: beside the art, on the glow.
        let probe = [x - s.origin[0] + scale as i32, y - s.origin[1] + h / 2];
        let mut run = |s: &mut Scene, ms| -> Result<i32> {
            let (start, mut seen) = (std::time::Instant::now(), 0);
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                s.tick(motion, true, edge)?;
                glass_ui::flush_frame()?;
                shot.inspect_fixture(None, |wide, _, px| {
                    let at = ((probe[1] as u32 * wide + probe[0] as u32) * 4) as usize;
                    seen = px[at..at + 3].iter().map(|v| i32::from(*v)).sum();
                })?;
            }
            Ok(seen)
        };
        let dark = run(&mut s, 400)?;
        s.files.pretend(Some([x + w / 2, y + h / 2]), &[id]);
        let lit = run(&mut s, 500)?;
        assert!(lit > dark + 60, "{reduced}: {dark} -> {lit}");
        assert_eq!(s.fx.strength(), if reduced { 0. } else { 1. });
        // A redraw in the middle of the drag leaves it lit, and it still goes dark after.
        let mut s = Scene::present(&ui, Some(s), slots.clone(), style, edge, motion, true)?;
        assert_eq!(s.lit, Some(id));
        s.files.pretend(None, &[]);
        let after = run(&mut s, 700)?;
        assert!((after - dark).abs() < 12, "{reduced}: {dark} -> {after}");
        assert_eq!((s.fx.strength(), s.lit), (0., None));
        // The app took the files: it hops, unless motion is reduced.
        s.files.pretend_took(id);
        s.tick(motion, true, edge)?;
        assert_eq!(s.fx.launching(), !reduced);
    }
    Ok(())
}
