//! Clipboard history in Spotlight: "clip" lists what was copied, newest first, with its own
//! chips; Enter pastes into the app before Spotlight. The store is
//! `glass_sys::file_tools::clips`. Nothing here is logged, printed or saved.
use super::*;
pub(super) use glass_sys::file_tools::clips::{self, Clip, Item};

/// The chips while clips show, in place of the search filters.
pub(super) const CHIPS: [&str; 6] = ["All", "Text", "Links", "Colours", "Pictures", "Files"];
/// The "Paste as" chips of a text: this and 0 to 3.
pub(super) const PASTE_AS: usize = 1 << 50;
const AS: [&str; 4] = ["Plain", "UPPER", "lower", "One line"];
pub(super) const PASTE: &str = "Paste";
pub(super) const COPY_CLIP: &str = "Copy";
pub(super) const OPEN_LINK: &str = "Open link";
pub(super) const WRITE_EMAIL: &str = "Write email";
pub(super) const COPY_RGB: &str = "Copy RGB";
pub(super) const COPY_HSL: &str = "Copy HSL";
pub(super) const REMOVE: &str = "Remove";
pub(super) const CLEAR: &str = "Clear all";
pub(super) const SURE: &str = "Clear all? Click again";
pub(super) const WINDOWS_HISTORY: &str = "Open Windows' own history";
const BUSY: &str = "The clipboard is busy. Try again.";

/// The filter after "clip", "clipboard" or "paste"; None for other words ("clipper").
pub(super) fn asked(query: &str) -> Option<&str> {
    let q = query.trim_start();
    let (word, rest) = q.split_once(char::is_whitespace).unwrap_or((q, ""));
    ["clip", "clipboard", "paste"]
        .iter()
        .any(|w| word.eq_ignore_ascii_case(w))
        .then(|| match rest.trim() {
            // "clipboard history", the old command's name, lists everything.
            r if r.eq_ignore_ascii_case("history") => "",
            r => r,
        })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Link,
    Email,
    Colour(u32),
    Picture,
    Files,
}
fn kind(clip: &Clip) -> Kind {
    let text = match clip {
        Clip::Picture { .. } => return Kind::Picture,
        Clip::Files(_) => return Kind::Files,
        Clip::Text(text) => text.trim(),
    };
    let one_word = !text.contains(char::is_whitespace);
    let lower = text.to_ascii_lowercase();
    if let Some(rgb) = colour(text) {
        Kind::Colour(rgb)
    } else if one_word && (lower.starts_with("https://") || lower.starts_with("http://")) {
        Kind::Link
    } else if is_email(text) {
        Kind::Email
    } else {
        Kind::Text
    }
}
/// "#1a2b3c".
fn colour(text: &str) -> Option<u32> {
    let hex = text.strip_prefix('#').filter(|h| h.len() == 6)?;
    cards::colours(hex).first().copied()
}
/// Only the letters an address is made of: it is handed to the mail program.
fn is_email(text: &str) -> bool {
    let fine = |c: char| c.is_ascii_alphanumeric() || "._+-".contains(c);
    text.split_once('@').is_some_and(|(name, host)| {
        !name.is_empty()
            && name.chars().all(fine)
            && host.split('.').count() > 1
            && host
                .split('.')
                .all(|p| !p.is_empty() && p.chars().all(fine))
    })
}
fn rgb(c: u32) -> String {
    format!("rgb({}, {}, {})", c >> 16 & 255, c >> 8 & 255, c & 255)
}
fn hsl(c: u32) -> String {
    let [r, g, b] = [16, 8, 0].map(|s| f64::from(c >> s & 255) / 255.);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2., max - min);
    let (mut h, mut s) = (0., 0.);
    if d > 0. {
        s = d / (1. - (2. * l - 1.).abs());
        h = 60.
            * if max == r {
                ((g - b) / d).rem_euclid(6.)
            } else if max == g {
                (b - r) / d + 2.
            } else {
                (r - g) / d + 4.
            };
    }
    format!("hsl({h:.0}, {:.0}%, {:.0}%)", s * 100., l * 100.)
}
/// The words "Paste as" chip `i` puts back.
fn paste_as(text: &str, i: usize) -> String {
    match i {
        1 => text.to_uppercase(),
        2 => text.to_lowercase(),
        3 => text.split_whitespace().collect::<Vec<_>>().join(" "),
        _ => text.to_owned(),
    }
}
fn file_name(path: &std::path::Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}
/// A row's words.
fn title(clip: &Clip) -> String {
    match clip {
        Clip::Text(t) => {
            let line = t.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            line.trim().chars().take(80).collect()
        }
        Clip::Picture { size, .. } => format!("Picture {} × {}", size.0, size.1),
        Clip::Files(f) => match &f[..] {
            [one] => file_name(one),
            f => format!("{} files", f.len()),
        },
    }
}
fn age(item: &Item) -> String {
    match item.at.elapsed().as_secs() {
        0..60 => "Now".into(),
        s @ 60..3600 => format!("{} min", s / 60),
        s => format!("{} h", s / 3600),
    }
}
/// Whether chip `chip` and the typed filter keep this item.
fn keeps(clip: &Clip, chip: usize, filter: &str) -> bool {
    let kind = kind(clip);
    let of_chip = match chip {
        1 => matches!(kind, Kind::Text | Kind::Email),
        2 => kind == Kind::Link,
        3 => matches!(kind, Kind::Colour(_)),
        4 => kind == Kind::Picture,
        5 => kind == Kind::Files,
        _ => true,
    };
    let filter = filter.to_lowercase();
    of_chip
        && (filter.is_empty()
            || match clip {
                Clip::Text(t) => t.to_lowercase().contains(&filter),
                Clip::Picture { .. } => "picture".contains(&filter),
                Clip::Files(f) => f
                    .iter()
                    .any(|p| file_name(p).to_lowercase().contains(&filter)),
            })
}

impl State {
    pub(super) fn clip(&self, id: u64) -> Option<&Item> {
        self.held.iter().find(|i| i.id == id)
    }
    /// The picked row's item.
    pub(super) fn picked_clip(&self) -> Option<&Item> {
        match self.rows.get(self.pick)?.target {
            Target::Clip(id) => self.clip(id),
            _ => None,
        }
    }
    /// Whether the words ask for the history. Entering and leaving it starts at "All".
    pub(super) fn clip_mode(&mut self) -> bool {
        let now =
            self.clips_on && self.task.is_none() && !self.inside() && asked(&self.query).is_some();
        if now != self.clipping {
            self.clipping = now;
            self.chip = 0;
            if !now {
                self.held.clear();
            }
        }
        now
    }
    /// The clip rows, then apps that match the words, then Windows' own history.
    pub(super) fn clip_rows(&mut self) {
        if self.live {
            self.held = clips::list();
        }
        let filter = asked(&self.query).unwrap_or_default();
        let rows = self
            .held
            .iter()
            .filter(|i| keeps(&i.clip, self.chip, filter))
            .map(|i| Row {
                target: Target::Clip(i.id),
                title: title(&i.clip),
                note: age(i),
                stale: false,
            });
        let mut rows: Vec<Row> = rows.collect();
        for i in ranked(&self.index, self.query.trim(), &self.usage)
            .into_iter()
            .take(3)
        {
            rows.push(Row {
                target: Target::App(i),
                title: self.index.apps()[i].name.clone(),
                note: "Application".into(),
                stale: false,
            });
        }
        rows.push(Row {
            target: Target::Command(Cmd::Clipboard),
            title: WINDOWS_HISTORY.into(),
            note: "Command".into(),
            stale: false,
        });
        self.rows = rows;
    }
    /// A clip row's sign in the list.
    pub(super) fn clip_sign(&self, id: u64) -> char {
        match self.clip(id).map(|i| kind(&i.clip)) {
            Some(Kind::Link) => '\u{e71b}',
            Some(Kind::Email) => '\u{e715}',
            Some(Kind::Picture) => '\u{e8b9}',
            Some(Kind::Files) => '\u{e8a5}',
            _ => '\u{e77f}',
        }
    }
    /// A colour's chip or a picture's thumbnail in place of the sign.
    pub(super) fn clip_face(&self, id: u64) -> Result<Option<Node>> {
        let Some(item) = self.clip(id) else {
            return Ok(None);
        };
        Ok(match (&item.clip, kind(&item.clip)) {
            (_, Kind::Colour(c)) => Some(Node::leaf(
                22,
                22,
                Paint::Rect {
                    argb: 0xff000000 | c,
                    radius: 11.,
                    border: Some(0x99ffffff),
                },
            )?),
            (Clip::Picture { thumb, .. }, _) => Some(picture(thumb, 32, 24)?),
            _ => None,
        })
    }
    pub(super) fn clip_actions(&self, id: u64) -> Vec<(&'static str, &'static str)> {
        let Some(item) = self.clip(id) else {
            return vec![];
        };
        let kind = kind(&item.clip);
        let mut v = vec![(PASTE, "Enter")];
        match kind {
            Kind::Colour(_) => v.extend([(COPY_RGB, ""), (COPY_HSL, "")]),
            _ => v.push((COPY_CLIP, "Ctrl + C")),
        }
        match kind {
            Kind::Link => v.push((OPEN_LINK, "")),
            Kind::Email => v.push((WRITE_EMAIL, "")),
            Kind::Files => v.push((REVEAL_FILE, AT_FOLDER)),
            _ => {}
        }
        v.push((REMOVE, ""));
        v.push((if self.armed { SURE } else { CLEAR }, ""));
        v
    }
    /// Puts something on the clipboard on a worker; `paste` then closes and pastes it.
    fn put(&mut self, id: u64, words: Option<String>, paste: bool) {
        if !self.live || self.pasting.is_some() {
            return;
        }
        let (tell, done) = mpsc::channel();
        let wake = preview::wake();
        std::thread::spawn(move || {
            let Ok(_com) = glass_sys::status::Worker::new() else {
                return;
            };
            let ok = match words {
                Some(words) => clips::put_text(&words),
                None => clips::put_back(id),
            };
            let _ = tell.send(ok);
            wake()
        });
        self.pasting = Some((done, paste));
    }
    /// The worker's answer. True: Spotlight closes and the paste follows. A failed put says so
    /// in the row and Spotlight stays.
    pub(super) fn pasted(&mut self, changed: &mut bool) -> bool {
        let Some((done, paste)) = &self.pasting else {
            return false;
        };
        let (ok, paste) = match done.try_recv() {
            Ok(ok) => (ok, *paste),
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(_) => (false, *paste),
        };
        self.pasting = None;
        if !ok {
            if let Some(row) = self.rows.get_mut(self.pick) {
                (row.note, row.stale) = (BUSY.into(), true);
                *changed = true;
            }
            return false;
        }
        self.paste = paste;
        paste
    }
    /// Ctrl+C on a row.
    pub(super) fn copy_clip(&mut self) {
        if let Some(id) = self.picked_clip().map(|i| i.id) {
            self.put(id, None, false);
        }
    }
    /// "Paste as" chip `i`.
    pub(super) fn paste_clip_as(&mut self, i: usize) {
        let Some(item) = self.picked_clip() else {
            return;
        };
        let (id, Clip::Text(text)) = (item.id, &item.clip) else {
            return;
        };
        let words = paste_as(text, i);
        self.put(id, Some(words), true);
    }
    /// An action of a clip row. True: Spotlight closes.
    pub(super) fn clip_action(&mut self, id: u64, name: &str, fixture: bool) -> bool {
        let Some(item) = self.clip(id).cloned() else {
            return false;
        };
        match (name, &item.clip, kind(&item.clip)) {
            (PASTE, ..) => self.put(id, None, true),
            (COPY_CLIP, ..) => self.put(id, None, false),
            (COPY_RGB, _, Kind::Colour(c)) => self.put(id, Some(rgb(c)), false),
            (COPY_HSL, _, Kind::Colour(c)) => self.put(id, Some(hsl(c)), false),
            (OPEN_LINK, Clip::Text(t), Kind::Link) => return !fixture && shell::open_url(t.trim()),
            (WRITE_EMAIL, Clip::Text(t), Kind::Email) => return !fixture && mail(t.trim()),
            (REVEAL_FILE, Clip::Files(files), _) => {
                return !fixture
                    && files.first().is_some_and(|path| {
                        shell::Hit::Item {
                            path: path.clone(),
                            folder: false,
                            modified: 0,
                        }
                        .open(true)
                    });
            }
            (REMOVE, ..) => {
                clips::remove(id);
                self.held.retain(|i| i.id != id);
                let pick = self.pick;
                self.update();
                self.pick = pick.min(self.rows.len().saturating_sub(1));
            }
            (CLEAR, ..) => self.armed = true,
            (SURE, ..) => {
                clips::clear();
                self.held.clear();
                self.update();
            }
            _ => {}
        }
        false
    }
    /// The whole item in the preview pane, in the window's places.
    pub(super) fn clip_pane(
        &self,
        ui: &Ui,
        t: &Theme,
        targets: &mut Vec<usize>,
        areas: &mut Vec<(usize, [u32; 4])>,
    ) -> Result<Option<Vec<(u32, u32, Node)>>> {
        let Some(item) = self.picked_clip() else {
            return Ok(None);
        };
        let key = |i: usize| content_key(PASTE_AS, 8 + i, &item.id.to_string());
        let line = |v: &str, argb| ui.label(v, 13., 400, 332, false, argb);
        let mut out = vec![];
        match (&item.clip, kind(&item.clip)) {
            (_, Kind::Colour(c)) => {
                let chip = Node::leaf(
                    96,
                    96,
                    Paint::Rect {
                        argb: 0xff000000 | c,
                        radius: 24.,
                        border: Some(0x99ffffff),
                    },
                )?;
                out.push((581, 134, chip.keyed(key(0))));
                for (i, v) in [cards::hex(c), rgb(c), hsl(c)].iter().enumerate() {
                    let n = line(v, t.ink)?;
                    let x = 629 - n.size().0.min(332) / 2;
                    out.push((x, 246 + i as u32 * 22, n.keyed(key(1 + i))));
                }
            }
            (Clip::Text(text), _) => {
                let lines = text.lines().count();
                for (i, v) in text.lines().take(9).enumerate() {
                    let mut v: String = v.replace('\t', "    ").chars().take(52).collect();
                    if i == 8 && lines > 9 {
                        v = "…".into();
                    }
                    if !v.trim().is_empty() {
                        out.push((463, 128 + i as u32 * 19, line(&v, t.ink)?.keyed(key(i))));
                    }
                }
                for (i, name) in AS.iter().enumerate() {
                    let x = 463 + i as u32 * 84;
                    let words = ui.label(name, 12., 600, 76, false, t.ink)?;
                    let chip = rect(80, 24, 12., t.control)?
                        .keyed(PASTE_AS + i)
                        .accessible(&format!("Paste as {name}"), glass_ui::Role::Button)
                        .with_children(vec![(40 - words.size().0.min(76) / 2, 4, words)])?;
                    targets.push(PASTE_AS + i);
                    areas.push((PASTE_AS + i, [x, 301, 80, 24]));
                    out.push((x, 301, chip));
                }
            }
            (Clip::Picture { thumb, .. }, _) => {
                // The thumbnail until the worker has the larger one.
                let image = self.picture.as_ref().unwrap_or(thumb);
                let node = picture(image, 332, 180)?.keyed(key(0));
                out.push((629 - node.size().0 / 2, 224 - node.size().1 / 2, node));
            }
            (Clip::Files(files), _) => {
                for (i, path) in files.iter().take(8).enumerate() {
                    let mut name = file_name(path);
                    if i == 7 && files.len() > 8 {
                        name = format!("+{} more", files.len() - 7);
                    }
                    out.push((463, 134 + i as u32 * 22, line(&name, t.ink)?.keyed(key(i))));
                }
            }
        }
        if let Some(row) = self.rows.get(self.pick).filter(|r| r.stale) {
            let n = ui.label(&row.note, 12., 500, 334, false, t.ink)?;
            out.push((629 - n.size().0.min(334) / 2, 284, n.keyed(key(20))));
        }
        Ok(Some(out))
    }
}
/// `image` fitted into `w` by `h`.
fn picture(image: &glass_sys::pilot_data::Image, w: u32, h: u32) -> Result<Node> {
    let scale = (w as f32 / image.width as f32).min(h as f32 / image.height as f32);
    let side = |v: u32| (v as f32 * scale).round().max(1.) as u32;
    Ok(Node::leaf(
        side(image.width),
        side(image.height),
        Paint::Image {
            width: image.width,
            height: image.height,
            bgra: image.pixels.clone(),
        },
    )?)
}
/// The mail program, with a new message to this address.
fn mail(address: &str) -> bool {
    let Some(root) = std::env::var_os("SystemRoot") else {
        return false;
    };
    is_email(address)
        && std::process::Command::new(std::path::Path::new(&root).join(r"System32\rundll32.exe"))
            .arg("url.dll,FileProtocolHandler")
            .arg(format!("mailto:{address}"))
            .spawn()
            .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: u64, t: &str) -> Item {
        Item {
            id,
            clip: Clip::Text(t.into()),
            at: std::time::Instant::now(),
        }
    }
    fn history() -> State {
        let mut s = sample();
        s.clips_on = true;
        s.held = vec![
            text(4, "https://example.com/a"),
            text(3, "#1A2B3C"),
            text(2, "someone@example.com"),
            text(1, "first line\nsecond line"),
        ];
        s.edit("clip");
        s
    }

    #[test]
    fn only_the_words_ask_for_the_history() {
        assert_eq!(asked("clip"), Some(""));
        assert_eq!(asked("Clipboard history"), Some(""));
        assert_eq!(asked("Clipboard  red "), Some("red"));
        assert_eq!(asked("paste in"), Some("in"));
        assert_eq!(asked("clipper"), None);
        assert_eq!(asked("copy clip"), None);
    }
    #[test]
    fn each_item_gets_its_own_actions_and_words() {
        let names = |s: &State| s.actions().iter().map(|a| a.0).collect::<Vec<_>>();
        let mut s = history();
        assert_eq!(names(&s), [PASTE, COPY_CLIP, OPEN_LINK, REMOVE, CLEAR]);
        s.pick = 1;
        assert_eq!(names(&s), [PASTE, COPY_RGB, COPY_HSL, REMOVE, CLEAR]);
        assert_eq!(
            (rgb(0x1a2b3c), hsl(0xff0000)),
            ("rgb(26, 43, 60)".into(), "hsl(0, 100%, 50%)".into())
        );
        s.pick = 2;
        assert!(names(&s).contains(&WRITE_EMAIL));
        assert!(!is_email("a@b") && !is_email("a b@c.de") && !is_email("a@c.de?body=x"));
        let two = "One  two\n Three";
        assert_eq!(paste_as(two, 0), two);
        assert_eq!(paste_as(two, 1), "ONE  TWO\n THREE");
        assert_eq!(paste_as(two, 2), "one  two\n three");
        assert_eq!(paste_as(two, 3), "One two Three");
    }
    #[test]
    fn chips_and_words_filter_and_a_late_result_adds_nothing() {
        let mut s = history();
        let clips = |s: &State| {
            s.rows
                .iter()
                .filter(|r| matches!(r.target, Target::Clip(_)))
                .count()
        };
        assert_eq!(clips(&s), 4);
        assert_eq!(
            s.rows.last().map(|r| r.title.as_str()),
            Some(WINDOWS_HISTORY)
        );
        assert_eq!(s.rows[0].group(), "Clipboard");
        for want in [1, 2, 3, 4, 5, 0] {
            s.navigate(9, false, false);
            assert_eq!(s.chip, want);
        }
        s.chip = 2;
        s.update();
        assert_eq!(clips(&s), 1);
        assert!(s.wanted_icons().is_empty() && s.wanted_define().is_none());
        let hit = shell::Hit::Item {
            path: "clip.png".into(),
            folder: false,
            modified: 1,
        };
        let rows = s.rows.len();
        assert!(!s.accept(Found::Hits(s.revision, vec![hit])));
        assert_eq!(s.rows.len(), rows);
        s.chip = 0;
        s.selected = true;
        s.edit("clip second");
        assert_eq!(clips(&s), 1);
        // Leaving clip mode lets the copies go; off, the word is the old command.
        s.selected = true;
        s.edit("studio");
        assert!(s.held.is_empty() && s.chip == 0);
        let mut off = sample();
        off.edit("clip");
        assert!(
            off.rows
                .iter()
                .all(|r| !matches!(r.target, Target::Clip(_)))
        );
        assert_eq!(off.rows[0].title, "Clipboard History");
    }
    #[test]
    fn remove_and_clear_ask_and_a_fixture_pastes_nothing() {
        let mut s = history();
        let at = |s: &State, name| s.actions().iter().position(|a| a.0 == name);
        assert!(!s.activate(0, true) && s.pasting.is_none() && !s.paste);
        let remove = at(&s, REMOVE).expect("remove");
        s.activate(remove, true);
        assert_eq!(s.held.len(), 3);
        let clear = at(&s, CLEAR).expect("clear");
        s.activate(clear, true);
        assert_eq!(s.held.len(), 3, "it asks first");
        let sure = at(&s, SURE).expect("sure");
        s.activate(sure, true);
        assert!(s.held.is_empty());
    }
    #[test]
    fn every_clip_row_chip_and_action_takes_its_click() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0x182233, 0, false);
        let mut s = history();
        for pick in 0..4 {
            s.pick = pick;
            let v = draw(&ui, &s, &t)?;
            assert_eq!(v.areas.len(), v.targets.len());
            for &(id, [x, y, w, h]) in &v.areas[..v.areas.len() - 1] {
                let hit = v
                    .tree
                    .hit((x + w / 2) as i32, (y + h / 2) as i32, &v.targets);
                assert_eq!(hit, Some(id), "pick {pick}");
            }
            assert!(v.areas.iter().any(|a| a.0 == 15), "six chips");
        }
        Ok(())
    }
    #[test]
    fn nothing_copied_reaches_a_file_or_a_log() {
        let source = include_str!("clips.rs");
        let code = &source[..source.find("#[cfg(test)]").expect("tests")];
        for word in ["fs::", "File::", "log_error", "println", "eprintln"] {
            assert!(!code.contains(word), "{word}");
        }
    }
}
