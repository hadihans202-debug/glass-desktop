//! Walking into a folder: Right on a folder's row shows what is inside, newest first; typing
//! narrows it; Left (or Backspace) on an empty field goes back. Names stay in memory only.
use super::*;

/// Rows of one folder in the list; typing finds the rest.
const SHOWN: usize = 500;
/// Folders that are read at once: one on a server that is off can hang for long.
const READERS: usize = 4;
/// The rows go out of the way, and the others follow them in.
const GOES: f32 = 72.;
const COMES: f32 = 96.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Way {
    In,
    Out,
}
/// Which part of the slide the next picture sets off: a row's exit is read from the picture
/// before, its entrance from the new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Slide {
    Leave(Way),
    Come(Way),
}
impl Slide {
    pub(super) fn leaving(at: Option<Self>) -> Appear {
        let far = match at {
            Some(Self::Leave(Way::In)) => -GOES,
            Some(Self::Leave(Way::Out)) => GOES,
            _ => return QUICK,
        };
        Appear {
            ms: 150.,
            offset: [far, 0.],
            ..Appear::EXIT
        }
    }
    pub(super) fn entering(at: Option<Self>) -> Appear {
        let far = match at {
            Some(Self::Come(Way::In)) => COMES,
            Some(Self::Come(Way::Out)) => -COMES,
            _ => return SWAP,
        };
        Appear {
            ms: 260.,
            offset: [far, 0.],
            scale: 1.,
            curve: Curve::Enter,
            ..Appear::ENTER
        }
    }
}
/// What was on screen before, to stand there again after Left.
struct Came {
    query: String,
    caret: usize,
    chip: usize,
    rows: Vec<Row>,
    pick: usize,
    top: usize,
    navigated: bool,
    /// The apps or windows its rows count by have changed since.
    stale: bool,
}
pub(super) struct Walk {
    dir: PathBuf,
    name: String,
    /// None while it is read; an error if Windows refused.
    items: Option<std::result::Result<Vec<shell::Hit>, ()>>,
    came: Came,
}
pub(super) type Listing = std::result::Result<Vec<shell::Hit>, ()>;

/// Reads `dir` on a thread of its own, which may be left behind.
pub(super) fn ask(dir: PathBuf, fixture: bool) -> mpsc::Receiver<Listing> {
    use std::sync::atomic::{AtomicUsize, Ordering::AcqRel};
    static READING: AtomicUsize = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();
    if fixture {
        let _ = tx.send(Ok(samples(&dir)));
        return rx;
    }
    if READING.fetch_add(1, AcqRel) >= READERS {
        READING.fetch_sub(1, AcqRel);
        let _ = tx.send(Err(()));
        return rx;
    }
    let wake = preview::wake();
    std::thread::spawn(move || {
        let found = shell::inside(&dir).map_err(drop);
        READING.fetch_sub(1, AcqRel);
        let _ = tx.send(found);
        wake();
    });
    rx
}
/// A preview never touches the disk.
pub(super) fn samples(dir: &std::path::Path) -> Vec<shell::Hit> {
    let day = 86400;
    [
        ("Poster final.png", false, 0),
        ("Drafts", true, day),
        ("Budget.xlsx", false, 2 * day),
        ("Meeting notes.txt", false, 9 * day),
        ("Old posters", true, 40 * day),
    ]
    .into_iter()
    .map(|(name, folder, age)| shell::Hit::Item {
        path: dir.join(name),
        folder,
        modified: now() - age,
    })
    .collect()
}
impl State {
    pub(super) fn inside(&self) -> bool {
        !self.walk.is_empty()
    }
    fn picked_folder(&self) -> Option<PathBuf> {
        match &self
            .rows
            .get(self.pick)
            .filter(|_| self.task.is_none())?
            .target
        {
            Target::Local(shell::Hit::Item {
                path, folder: true, ..
            }) => Some(path.clone()),
            _ => None,
        }
    }
    /// Which way an arrow or Backspace goes, when it has no letter left to pass or take. A key
    /// that is held stops at the end of the text.
    pub(super) fn way_of(&mut self, key: u16, plain: bool) -> Option<Way> {
        if !matches!(key, 8 | 37 | 39) {
            return None;
        }
        let now = std::time::Instant::now();
        let held = (self.keyed.replace(now)).is_some_and(|at| now - at < HELD);
        if held || !plain {
            return None;
        }
        let empty = self.query.is_empty();
        match key {
            39 if self.caret == self.query.len() && (empty || !self.selected) => {
                self.picked_folder().map(|_| Way::In)
            }
            8 | 37 if empty && self.inside() && self.task.is_none() => Some(Way::Out),
            _ => None,
        }
    }
    /// Into the picked folder, or back out of this one.
    pub(super) fn walk_on(&mut self, way: Way) {
        self.reading = None;
        match way {
            Way::In => {
                let Some(dir) = self.picked_folder() else {
                    return;
                };
                let name = match dir.file_name() {
                    Some(name) => name.to_string_lossy().into_owned(),
                    // (a drive)
                    None => dir.to_string_lossy().into_owned(),
                };
                let came = Came {
                    query: std::mem::take(&mut self.query),
                    caret: std::mem::take(&mut self.caret),
                    chip: self.chip,
                    rows: std::mem::take(&mut self.rows),
                    pick: self.pick,
                    top: self.top,
                    navigated: self.navigated,
                    stale: false,
                };
                self.walk.push(Walk {
                    dir,
                    name,
                    items: None,
                    came,
                });
                self.selected = false;
                self.update();
            }
            Way::Out => {
                let Some(Walk { came, .. }) = self.walk.pop() else {
                    return;
                };
                (self.query, self.caret, self.chip) = (came.query, came.caret, came.chip);
                self.selected = false;
                self.rows.clear();
                // A new revision: the files are looked for again behind these rows.
                self.update();
                if !came.stale {
                    self.rows = came.rows;
                    (self.pick, self.top) = (came.pick, came.top);
                    self.navigated = came.navigated;
                }
            }
        }
    }
    /// Out of every folder at once.
    pub(super) fn leave_folders(&mut self) {
        self.walk.clear();
        (self.reading, self.way, self.keyed) = (None, None, None);
    }
    /// New apps: other rows, unless a folder is open.
    pub(super) fn refreshed(&mut self) {
        self.outdate();
        // (A code on screen stays: a phone may be on its way to it.)
        if !self.inside() && self.card.is_none() {
            self.update();
        }
    }
    /// New apps or windows: the rows kept under a folder count by the old ones.
    pub(super) fn outdate(&mut self) {
        self.walk.iter_mut().for_each(|w| w.came.stale = true);
    }
    /// The folder still to be read.
    pub(super) fn unread(&self) -> Option<PathBuf> {
        let walk = self.walk.last()?;
        (walk.items.is_none() && self.reading.is_none()).then(|| walk.dir.clone())
    }
    /// Takes the folder's content once it is there. True: draw again.
    pub(super) fn folder_read(&mut self) -> bool {
        let found = match self.reading.as_ref().map(mpsc::Receiver::try_recv) {
            Some(Ok(found)) => found,
            Some(Err(mpsc::TryRecvError::Disconnected)) => Err(()),
            _ => return false,
        };
        self.reading = None;
        if let Some(walk) = self.walk.last_mut() {
            walk.items = Some(found);
        }
        self.update();
        true
    }
    /// The folder's rows for the typed text.
    pub(super) fn folder_rows(&self) -> Vec<Row> {
        let Some(Walk {
            items: Some(Ok(items)),
            ..
        }) = self.walk.last()
        else {
            return vec![];
        };
        let term = self.query.trim().to_lowercase();
        (items.iter())
            .filter(|h| term.is_empty() || h.name().to_lowercase().contains(&term))
            .take(SHOWN)
            .map(|h| Row::found(h.clone()))
            .collect()
    }
    /// Why the folder shows no row; None: it is still read.
    pub(super) fn folder_line(&self) -> Option<&'static str> {
        match &self.walk.last()?.items {
            None => None,
            Some(Err(())) => Some("Can't open this folder"),
            Some(Ok(items)) if items.is_empty() => Some("Empty folder"),
            Some(Ok(_)) => Some("No results"),
        }
    }
    /// "Studio archive › Drafts", for the chip in the field.
    pub(super) fn crumb(&self) -> Option<String> {
        let names: Vec<&str> = self.walk.iter().map(|w| w.name.as_str()).collect();
        let last = names.len().saturating_sub(2);
        (!names.is_empty()).then(|| names[last..].join(" › "))
    }
    /// The line in the filters' place.
    pub(super) fn folder_words(&self) -> String {
        // In a look the arrows go through the files, not the folders: only the count.
        if self.look {
            return match self.walk.last().and_then(|w| w.items.as_ref()) {
                Some(Ok(items)) if items.len() == 1 => "1 item".into(),
                Some(Ok(items)) => {
                    format!("{} items", glass_sys::dates::grouped(items.len() as i64))
                }
                _ => String::new(),
            };
        }
        match self.walk.last().and_then(|w| w.items.as_ref()) {
            Some(Ok(items)) if items.len() == 1 => "1 item    ← goes back".into(),
            Some(Ok(items)) => {
                format!(
                    "{} items    → goes into a folder, ← goes back",
                    glass_sys::dates::grouped(items.len() as i64)
                )
            }
            _ => "← goes back".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder(name: &str) -> shell::Hit {
        shell::Hit::Item {
            path: PathBuf::from(r"C:\Fixture").join(name),
            folder: true,
            modified: 1,
        }
    }
    /// "studio" typed, its files there, the folder picked.
    fn on_a_folder() -> State {
        let mut s = sample();
        typed(&mut s, "studio");
        let g = s.revision;
        s.accept(Found::Hits(g, vec![folder("Studio archive")]));
        s.pick = (s.rows.iter())
            .position(|r| r.title == "Studio archive")
            .expect("the folder");
        s
    }
    /// One key, as the loop runs it; the clock forgets the key before.
    fn press(s: &mut State, key: u16) -> bool {
        s.keyed = None;
        s.navigate(key, false, false);
        let Some(way) = s.way.take() else {
            return false;
        };
        s.walk_on(way);
        true
    }
    fn read(s: &mut State) {
        let dir = s.unread().expect("a folder to read");
        s.reading = Some(ask(dir, true));
        assert!(s.unread().is_none(), "asked once");
        assert!(s.folder_read());
    }
    fn titles(s: &State) -> Vec<&str> {
        s.rows.iter().map(|r| r.title.as_str()).collect()
    }
    #[test]
    fn right_goes_in_typing_narrows_and_left_comes_back() {
        let mut s = on_a_folder();
        let (before, pick) = (s.targets(), s.pick);
        assert!(press(&mut s, 39));
        assert_eq!(s.crumb().as_deref(), Some("Studio archive"));
        assert!(s.query.is_empty() && s.tall());
        // Until it is read: no row, nothing said by mistake, and typing works.
        assert!(s.rows.is_empty() && s.empty_line().is_none());
        s.edit("po");
        assert_eq!(s.query, "po");
        read(&mut s);
        assert_eq!(titles(&s), ["Poster final.png", "Old posters"]);
        assert_eq!(s.rows[1].note, "Folder");
        assert!(s.rows[1].icon() != s.rows[0].icon());
        // Left has a letter to pass, Backspace one to take.
        assert!(!press(&mut s, 37) && s.caret == 1);
        assert!(!press(&mut s, 8) && s.query == "o");
        s.navigate(35, false, false);
        assert!(!press(&mut s, 8) && s.query.is_empty());
        assert_eq!(s.rows.len(), 5, "all of it again");
        // Deeper, and back twice.
        s.pick = 1;
        assert!(press(&mut s, 39));
        read(&mut s);
        assert_eq!(s.crumb().as_deref(), Some("Studio archive › Drafts"));
        assert!(press(&mut s, 37));
        assert_eq!((s.pick, s.rows.len()), (1, 5), "as it was left");
        assert!(press(&mut s, 8));
        assert!(!s.inside() && s.query == "studio" && s.caret == 6);
        assert!(s.targets() == before && s.pick == pick);
        // Outside, the keys are the field's own again.
        assert!(!press(&mut s, 37) && s.caret == 5);
    }
    #[test]
    fn the_arrows_keep_moving_the_caret_while_there_is_text() {
        let mut s = on_a_folder();
        s.caret = 3;
        assert!(!press(&mut s, 39) && s.caret == 4);
        s.caret = 6;
        // Held to the end of the text, it stops there.
        s.navigate(39, false, false);
        s.way = None;
        s.navigate(39, false, false);
        assert_eq!(s.way, None);
        // Not a folder: nothing to go into.
        s.pick = 0;
        assert!(!press(&mut s, 39));
        // Nor with Ctrl or Shift.
        let mut s = on_a_folder();
        s.navigate(39, true, false);
        assert_eq!(s.way, None);
    }
    #[test]
    fn a_folder_that_cannot_be_read_or_is_empty_says_so() {
        for (found, line) in [
            (Err(()), "Can't open this folder"),
            (Ok(vec![]), "Empty folder"),
        ] {
            let mut s = on_a_folder();
            assert!(press(&mut s, 39));
            let (tx, rx) = mpsc::channel();
            s.reading = Some(rx);
            assert!(!s.folder_read(), "still at it");
            tx.send(found).expect("waits");
            assert!(s.folder_read());
            assert_eq!(s.empty_line(), Some(line));
        }
        let mut s = on_a_folder();
        assert!(press(&mut s, 39));
        read(&mut s);
        s.edit("zzz");
        assert_eq!(s.empty_line(), Some("No results"));
        // Gone back before the answer came: it belongs to nobody.
        let mut s = on_a_folder();
        assert!(press(&mut s, 39));
        s.reading = Some(ask(PathBuf::new(), true));
        assert!(press(&mut s, 37) && !s.folder_read());
    }
    #[test]
    fn inside_only_the_folder_answers() {
        let mut s = on_a_folder();
        assert!(press(&mut s, 39));
        read(&mut s);
        for words in [
            "6*7",
            "days until christmas",
            "github.com",
            "restart",
            r"C:\x",
        ] {
            typed(&mut s, words);
            assert!(s.rows.is_empty(), "{words}");
        }
        typed(&mut s, "drafts");
        assert_eq!(titles(&s), ["Drafts"]);
        assert_eq!(s.actions()[0], ("Open", "Enter"));
        assert!(s.actions().iter().any(|a| a.0 == INSIDE));
        // New apps while inside: the rows outside are made again, not counted by the old list.
        s.index = Arc::new(Index::named_fixture(&["Studio"]));
        s.refreshed();
        assert_eq!(titles(&s), ["Drafts"]);
        s.selected = true;
        s.edit("");
        assert!(press(&mut s, 37));
        let apps = s.rows.iter().filter(|r| matches!(r.target, Target::App(_)));
        assert_eq!(apps.count(), 1);
        // Parked: no name stays.
        let mut s = on_a_folder();
        assert!(press(&mut s, 39));
        read(&mut s);
        s.park();
        assert!(!s.inside() && s.rows.is_empty() && s.reading.is_none());
    }
    #[test]
    fn a_big_folder_scrolls_and_every_row_is_its_own() -> Result<()> {
        let mut s = on_a_folder();
        assert!(press(&mut s, 39));
        let many = (0..700).map(|i| shell::Hit::Item {
            path: format!(r"C:\Fixture\file {i:03}.txt").into(),
            folder: false,
            modified: 1,
        });
        s.walk[0].items = Some(Ok(many.collect()));
        s.update();
        assert_eq!(s.rows.len(), SHOWN);
        for i in [0, 89, 90, 95, 499] {
            assert_eq!(s.unslot(s.slot(i)), i);
        }
        s.pick = 95;
        s.follow();
        let ui = Ui::new_proof()?;
        let v = draw(&ui, &s, &Theme::new(0x182233, 0, false))?;
        assert!(v.areas.iter().any(|a| a.0 == TOP + 95));
        assert_eq!(s.click_row(95), Some(0));
        assert_eq!(s.pick, 95);
        typed(&mut s, "file 650");
        assert_eq!(titles(&s), ["file 650.txt"], "found though not listed");
        Ok(())
    }
    #[test]
    fn the_bar_waits_for_a_folder_that_is_read() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0x182233, 0, false);
        let mut s = on_a_folder();
        assert!(press(&mut s, 39));
        let bar = |s: &State| draw(&ui, s, &t).map(|v| v.tree.rect_of(4));
        let waits = bar(&s)?.ok_or("a bar")?;
        assert_eq!(waits[1], LIST + HEADING);
        read(&mut s);
        assert_eq!(bar(&s)?, Some(waits), "where the first row comes");
        for found in [Ok(vec![]), Err(())] {
            s.walk[0].items = Some(found);
            s.update();
            assert_eq!(bar(&s)?, None);
        }
        Ok(())
    }
    #[test]
    fn the_picked_row_slides_only_a_little() {
        let mut s = on_a_folder();
        assert!(press(&mut s, 39));
        read(&mut s);
        for (way, far) in [(Way::In, COMES), (Way::Out, -COMES)] {
            s.slide = Some(Slide::Come(way));
            let own = s.comes_at(s.pick);
            assert_eq!(own.offset[0], 10. * far.signum());
            assert!(own.ms > 0.);
            assert_eq!(s.comes_at(s.pick + 1).offset[0], far);
        }
    }
    /// Back out of a folder: the typed words come when the folder's chip has gone, also when a
    /// late answer draws again right away.
    #[test]
    fn the_words_wait_for_the_chip_to_go() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0xe8ecf4, 0, false);
        let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
        let mut s = on_a_folder();
        let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
        let mut o = Observer::proof(&host)?;
        follow_bar(&host)?;
        s.turn_page(Way::In, &ui, &mut host, &t, m)?;
        read(&mut s);
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        let inside = film(&mut o, 500, "chip-in")?;
        s.turn_page(Way::Out, &ui, &mut host, &t, m)?;
        for _ in 0..2 {
            host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
            (s.slide, s.left) = (None, None);
        }
        let mut way = film(&mut o, 60, "chip-out-way")?;
        way.append(&mut film(&mut o, 500, "chip-out")?);
        let at = |px: &[u8], x: u32, y: u32| px[((y * W + x) * 4 + 1) as usize];
        // The chip's fill right of the words, and the words' tops above the chip's small ones.
        let chip = |px: &[u8]| u32::from(at(px, 165, 23).abs_diff(at(px, 300, 23)));
        let words = |px: &[u8]| -> u32 {
            (20..27)
                .flat_map(|y| (60..120).map(move |x| (x, y)))
                .map(|(x, y)| u32::from(at(px, 165, y).saturating_sub(at(px, x, y))))
                .map(|d| d.saturating_sub(40))
                .sum()
        };
        let (full, end) = (
            chip(inside.last().ok_or("a frame")?),
            words(way.last().ok_or("a frame")?),
        );
        assert!(full > 4 && end > 500, "{full} {end}");
        let both = |px: &&Vec<u8>| chip(px) * 3 > full && words(px) * 4 > end;
        assert_eq!(way.iter().filter(both).count(), 0);
        // Typing on: the next letter is there at once, with no fade.
        s.edit("t");
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        let mut inks: Vec<u32> = film(&mut o, 300, "chip-typing")?
            .iter()
            .map(|px| words(px))
            .collect();
        inks.dedup();
        assert!(inks.len() <= 2, "{inks:?}");
        Ok(())
    }
    /// B139: deeper into a folder the chip widens; the cursor glides with the words, never
    /// through them.
    #[test]
    fn the_cursor_moves_with_the_words() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0xe8ecf4, 0, false);
        let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
        let mut s = on_a_folder();
        let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
        let mut o = Observer::proof(&host)?;
        follow_bar(&host)?;
        s.turn_page(Way::In, &ui, &mut host, &t, m)?;
        read(&mut s);
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        let first = film(&mut o, 500, "cursor-first")?;
        (s.slide, s.left, s.pick) = (None, None, 1);
        s.turn_page(Way::In, &ui, &mut host, &t, m)?;
        read(&mut s);
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        let mut way = vec![];
        for i in 0..8 {
            way.append(&mut film(&mut o, 40, &format!("cursor-way-{i}"))?);
        }
        way.append(&mut film(&mut o, 300, "cursor-rest")?);
        // The cursor is the bluest column of the field (between pixels it is fainter).
        let at = |px: &[u8], x: u32, y: u32| {
            let i = ((y * W + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2]]
        };
        let cursor = |px: &[u8]| {
            let blue = |&x: &u32| -> i32 {
                (24..44)
                    .map(|y| at(px, x, y))
                    .map(|p| i32::from(p[0]) - i32::from(p[2]))
                    .sum()
            };
            (60..600).max_by_key(blue).unwrap_or(0)
        };
        let from = cursor(first.last().ok_or("a frame")?);
        let rest = way.last().ok_or("a frame")?;
        let to = cursor(rest);
        assert!(to > from + 20, "the chip got wider: {from} {to}");
        let places: Vec<u32> = way.iter().map(|px| cursor(px)).collect();
        assert!(
            places.iter().any(|x| *x > from + 2 && *x + 2 < to),
            "moved, not jumped: {from} {to} {places:?}"
        );
        // No letter on its left, on any frame. (The plate is what rests there.)
        for (px, x) in way.iter().zip(&places) {
            for (left, y) in (3..10).flat_map(|d| (24..44).map(move |y| (x - d, y))) {
                let (now, plate) = (at(px, left, y), at(rest, to - 6, y));
                assert!(
                    (0..3).all(|i| now[i].abs_diff(plate[i]) <= 60),
                    "a letter left of the cursor at {x}: {left},{y} {now:?}"
                );
            }
        }
        Ok(())
    }
    /// Hidden window: the old rows go left while they fade and the folder's come in from the
    /// right; back, it is the other way round. The rest stays, and nothing runs after it.
    #[test]
    fn the_list_slides_in_and_back() -> Result<()> {
        let ui = Ui::new_proof()?;
        let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
        for (name, bg) in [("dark", 0x182233), ("light", 0xe8ecf4)] {
            let t = Theme::new(bg, 0, false);
            let mut s = on_a_folder();
            let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
            follow_bar(&host)?;
            let mut o = Observer::proof(&host)?;
            film(&mut o, 300, &format!("walk-before-{name}"))?;
            for way in [Way::In, Way::Out] {
                s.slide = Some(Slide::Leave(way));
                host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
                s.walk_on(way);
                if way == Way::In {
                    read(&mut s);
                }
                s.slide = Some(Slide::Come(way));
                let view = draw(&ui, &s, &t)?;
                host.animate_tree(view.tree.clone(), m)?;
                follow_bar(&host)?;
                let mut frames = vec![];
                for (i, ms) in [60, 60, 60, 60, 500].into_iter().enumerate() {
                    let name = format!("walk-{way:?}-{name}-{i}");
                    frames.append(&mut film(&mut o, ms, &name)?);
                }
                // Where the words of row 3 start (it is not on the bar): the first column that
                // differs from the plate, over the frames.
                let [_, y, ..] = (view.areas.iter())
                    .find(|a| a.0 == TOP + 2)
                    .ok_or("a row")?
                    .1;
                let left = |px: &[u8]| -> Option<u32> {
                    (16..430).find(|x| {
                        (y + 12..y + 28).any(|y| {
                            let at = |x: u32| ((y * W + x) * 4 + 1) as usize;
                            px[at(*x)].abs_diff(px[at(8)]) > 90
                        })
                    })
                };
                let rest = left(frames.last().ok_or("a frame")?).ok_or("words at rest")?;
                let seen: Vec<u32> = frames.iter().filter_map(|f| left(f)).collect();
                let beyond = |x: &u32| match way {
                    Way::In => *x > rest + 3,
                    Way::Out => *x + 3 < rest,
                };
                assert!(
                    seen.iter().any(beyond),
                    "{way:?} {name}: {seen:?}, rest {rest}"
                );
                assert!(film(&mut o, 300, "walk-rest")?.is_empty(), "it rests");
                s.slide = None;
            }
        }
        Ok(())
    }
    /// B115: in a look Left does not leave the folder under it.
    #[test]
    fn a_look_keeps_its_folder() {
        let mut s = on_a_folder();
        assert!(press(&mut s, 39));
        read(&mut s);
        assert!(s.inside() && s.query.is_empty());
        s.keyed = None;
        s.look = true;
        s.navigate(37, false, false);
        assert!(s.way.is_none() && s.inside());
        assert!(!s.folder_words().contains('←'));
    }
}
