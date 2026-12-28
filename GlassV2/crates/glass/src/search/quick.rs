//! Spotlight's look (Space on a file): text and code read in place, and "Lift the subject" on
//! a picture. Both are the Dock's (`dock::text`, `dock::lift`); here are Spotlight's places.
use super::*;
use dock::{lift, text};

/// The reader's keys (`text::KEYS` of them), and the card that holds it.
pub(super) const READ: usize = 1 << 48;
const CARD_KEY: usize = LIFT - 1;
/// The lifted layers (`lift::KEYS` of them) and their "Copy" pill.
pub(super) const LIFT: usize = 1 << 49;
pub(super) const COPY_PIECE: usize = LIFT + 8;
const ROOM: [u32; 2] = [776, 380];
/// Where the text's frame starts in the window.
const TOP_Y: u32 = 112;
/// How the text itself leaves (`text::Reader::body` gives its frame this exit): the name and
/// the facts go with it.
const GOES: Appear = Appear {
    curve: Curve::Out,
    ..Appear::EXIT
};
/// What glass-ui makes an arrival wait for such an exit (`handoff`: 0.75 of it).
const HOLD: f32 = 90.;
/// The keys of `file`'s text: another file has its own, so one leaves as the other comes.
pub(super) fn read_key(file: &std::path::Path) -> usize {
    READ + (content_key(0, 0, &file.to_string_lossy()) >> 10) * text::KEYS
}

impl State {
    /// The text in the look, once it is one (an unknown kind: only when it proved to be text).
    pub(super) fn reading_text(&self) -> Option<&text::Reader> {
        self.reader.as_ref().filter(|r| self.look && r.expects())
    }
    /// The reader fits the file looked at, or there is none.
    pub(super) fn follow_text(
        &mut self,
        ui: &Ui,
        host: &glass_ui::Host,
        input: &mut Input,
    ) -> Result<()> {
        let path = (self.look && self.menu.is_none())
            .then(|| self.file())
            .flatten()
            .filter(|p| text::reads(p));
        if self.reader.as_ref().map(text::Reader::file) != path {
            self.reader = path.map(|p| text::Reader::new(ui, p, ROOM)).transpose()?;
            input.viewport(host, 0, None)?;
        }
        Ok(())
    }
    /// The text was read, or scrolled far enough for other lines.
    pub(super) fn text_poll(&mut self, input: &mut Input, scale: f32) -> Result<bool> {
        match &mut self.reader {
            Some(r) => r.poll(input, scale),
            None => Ok(false),
        }
    }
    /// After a tree: the wheel and the keys go to the text.
    pub(super) fn attach_text(&self, host: &glass_ui::Host, input: &mut Input) -> Result<()> {
        match self.reading_text().filter(|r| r.ready()) {
            Some(r) => r.attach(host, input, TOP_Y, read_key(r.file())),
            None => Ok(()),
        }
    }
    pub(super) fn scroll_text(
        &self,
        input: &mut Input,
        to: text::Go,
        scale: f32,
        m: Motion,
    ) -> Result<()> {
        match &self.reader {
            Some(r) => r.go(input, to, scale, m),
            None => Ok(()),
        }
    }
    /// The next or the last file in the list, the look staying open.
    pub(super) fn look_next(&mut self, by: isize) {
        let file = |r: &Row| {
            matches!(
                r.target,
                Target::Local(shell::Hit::Item { folder: false, .. })
            )
        };
        let n = self.rows.len() as isize;
        let next = (1..n)
            .map(|i| (self.pick as isize + by * i).rem_euclid(n) as usize)
            .find(|&i| file(&self.rows[i]));
        if let Some(next) = next {
            self.pick = next;
            self.navigated = true;
        }
    }
    /// The card that takes the list's place while text is looked at.
    pub(super) fn text_card(
        &self,
        ui: &Ui,
        t: &Theme,
        targets: &mut Vec<usize>,
        areas: &mut Vec<(usize, [u32; 4])>,
    ) -> Result<Option<(u32, u32, Node)>> {
        let (Some(r), Some(path)) = (self.reading_text(), self.file()) else {
            return Ok(None);
        };
        let tone = if t.light { Tone::Light } else { Tone::Dark };
        let (x, top, w) = (24, 72, ROOM[0]);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // Its own keys for each file: name, text and facts leave and come as one.
        let key = read_key(r.file());
        let comes = |delay| Appear {
            scale: 1.,
            delay,
            ..Appear::ENTER
        };
        let name = ui
            .label(&name, 17., 600, 440, false, t.ink)?
            .keyed(key + text::KEYS - 1)
            .entering(comes(0.))
            .leaving(GOES);
        let hint = "Space to close    ← → files    ↑ ↓ scroll";
        let hint = ui.label(hint, 12., 500, 300, false, t.muted)?;
        let mut parts = vec![(0, 6, name), (w - hint.size().0.min(w), 10, hint)];
        if r.ready() {
            let body = r.body(ui, key, tone)?.entering(comes(r.held(HOLD)));
            parts.push((0, TOP_Y - top, body));
            let id = text::Reader::target(key);
            targets.push(id);
            areas.push((id, [x, TOP_Y, w, ROOM[1]]));
        }
        if let Some(facts) = r.facts() {
            let facts = ui
                .label(&facts, 12., 500, w, false, t.muted)?
                .keyed(key + text::KEYS - 2)
                .entering(comes(r.held(HOLD)))
                .leaving(GOES);
            parts.push((
                (w - facts.size().0.min(w)) / 2,
                TOP_Y - top + ROOM[1] + 8,
                facts,
            ));
        }
        let card = Node::leaf(w, H - top - 8, Paint::Empty)?
            .keyed(CARD_KEY)
            // It grows out of the pane on the right, over where the list was: it starts as
            // wide as the pane's picture, on the picture's middle.
            .entering(Appear {
                offset: [
                    622. - (x + w / 2) as f32,
                    250. - (top + (H - top - 8) / 2) as f32,
                ],
                scale: 346. / w as f32,
                ms: 300.,
                ..Appear::ENTER
            })
            .leaving(QUICK)
            .with_children(parts)?;
        Ok(Some((x, top, card)))
    }
    /// The pane's picture under a lift: the glow and the piece over it, and what is said.
    pub(super) fn lift_layers(
        &self,
        ui: &Ui,
        t: &Theme,
        [x, y, w, h]: [u32; 4],
        targets: &mut Vec<usize>,
        areas: &mut Vec<(usize, [u32; 4])>,
    ) -> Result<Vec<(u32, u32, Node)>> {
        let mut out = vec![];
        if !self.file().is_some_and(lift::lifts) {
            return Ok(out);
        }
        // The picture takes the hold.
        targets.push(PICTURE);
        if let Some(layers) = self.lift.layers([w, h], LIFT)? {
            out.push((x - lift::MARGIN, y - lift::MARGIN, layers));
        }
        let below = y + h - 28;
        if let Some(words) = self.lift.pill() {
            let label = ui.label(words, 12., 600, 120, false, t.ink)?;
            let wide = label.size().0 + 28;
            let pill = rect(wide, 24, 12., t.tint())?
                .material(Material {
                    active: true,
                    wash: t.wash,
                    squircle: true,
                    frosted: t.frosted,
                })
                .keyed(COPY_PIECE)
                .accessible(words, glass_ui::Role::Button)
                .with_children(vec![(14, 4, label)])?;
            let at = [x + w / 2 - wide / 2, below];
            targets.push(COPY_PIECE);
            areas.push((COPY_PIECE, [at[0], at[1], wide, 24]));
            out.push((at[0], at[1], pill));
        } else if let Some(words) = self.lift.words() {
            let label = ui.label(words, 12., 600, 300, false, t.ink)?;
            out.push((x + w / 2 - label.size().0.min(300) / 2, below, label));
        }
        areas.push((PICTURE, [x, y, w, h]));
        Ok(out)
    }
    /// A pointer event on the lifted picture. True: it is used up.
    pub(super) fn lift_event(
        &mut self,
        event: Event,
        spot: Option<[u32; 4]>,
        at: [f32; 2],
        host: &mut glass_ui::Host,
        m: Motion,
        changed: &mut bool,
    ) -> Result<bool> {
        let Some([x, y, w, h]) = spot.filter(|_| self.look) else {
            return Ok(false);
        };
        let part = [(at[0] - x as f32) / w as f32, (at[1] - y as f32) / h as f32];
        match event {
            Event::Press(PICTURE) if self.lift.up() => {
                if self.lift.on_piece(part) {
                    self.lift.grab();
                } else {
                    *changed |= self.lift.sink(host, LIFT, PICTURE, m)?;
                }
            }
            Event::Press(PICTURE) => {
                if let Some(path) = self.file().map(std::path::Path::to_path_buf) {
                    self.lift.press(&path, part, [w, h]);
                }
            }
            Event::Press(COPY_PIECE) => host.press(COPY_PIECE, true, 0.94, m)?,
            Event::Release(COPY_PIECE) => host.press(COPY_PIECE, false, 1., m)?,
            Event::Activate(COPY_PIECE) => {
                host.press(COPY_PIECE, false, 1., m)?;
                self.lift.copy();
                *changed = true;
            }
            Event::Drag(PICTURE, x, y) => {
                if self.lift.pulled([x as f32, y as f32]) {
                    self.lift.follow(host, m)?;
                }
            }
            Event::Activate(PICTURE) | Event::Release(PICTURE) => {
                self.lift.release();
                self.lift.rest(host, m)?;
            }
            // (also a key's own event: it goes on)
            Event::Cancel => {
                self.lift.release();
                self.lift.rest(host, m)?;
                return Ok(false);
            }
            Event::Close | Event::Activate(ESC) if self.lift.up() => {
                *changed |= self.lift.sink(host, LIFT, PICTURE, m)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
    /// The look goes on to another file, or ends.
    pub(super) fn set_down(&mut self, host: &mut glass_ui::Host, m: Motion) -> Result<()> {
        if self.lift.used() {
            if host.layer(PICTURE).is_ok() {
                host.ease(PICTURE, "Opacity", 1., 150., Curve::Out, m)?;
            }
            self.lift = lift::Lift::default();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    fn file(name: &str) -> Temp {
        let path = std::env::temp_dir().join(format!("glass-look-{}-{name}", std::process::id()));
        std::fs::write(&path, "fn main() {}\n").expect("temp file");
        Temp(path)
    }
    fn found(paths: &[&Temp]) -> State {
        let mut s = sample();
        s.chip = 2;
        s.edit("glass-look");
        let hits = paths.iter().map(|p| shell::Hit::Item {
            path: p.0.clone(),
            folder: false,
            modified: 1,
        });
        s.accept(Found::Hits(s.revision, hits.collect()));
        s.pick = 0;
        s.look = true;
        s
    }

    #[test]
    fn text_takes_the_lists_place_and_the_arrows_go_on_to_the_next_file() -> Result<()> {
        let (a, b) = (file("a.rs"), file("b.rs"));
        let mut s = found(&[&a, &b]);
        let ui = Ui::new_proof()?;
        let t = Theme::new(0x182233, 0, false);
        s.reader = Some(text::Reader::new(&ui, &a.0, ROOM)?);
        assert!(s.reading_text().is_some(), "a known name is text at once");
        let v = draw(&ui, &s, &t)?;
        assert!(v.areas.iter().all(|a| a.0 < TOP || a.0 >= READ), "no rows");
        let mut input = Input::default();
        let start = std::time::Instant::now();
        while !s.reading_text().is_some_and(text::Reader::ready) {
            assert!(start.elapsed() < Duration::from_secs(5), "read");
            s.text_poll(&mut input, 1.)?;
            std::thread::sleep(Duration::from_millis(5));
        }
        let v = draw(&ui, &s, &t)?;
        let id = text::Reader::target(read_key(&a.0));
        assert_eq!(
            v.tree.hit(400, 300, &v.targets),
            Some(id),
            "the text takes the pointer"
        );
        s.look_next(1);
        assert_eq!(s.pick, 1);
        s.look_next(1);
        assert_eq!(s.pick, 0, "round again, past the web row");
        s.park();
        assert!(s.reader.is_none() && !s.look);
        Ok(())
    }
    fn wait(s: &mut State) -> Result<()> {
        let mut input = Input::default();
        let start = std::time::Instant::now();
        while !s.reading_text().is_some_and(text::Reader::ready) {
            assert!(start.elapsed() < Duration::from_secs(5), "read");
            s.text_poll(&mut input, 1.)?;
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
    #[test]
    fn the_next_file_has_its_own_words() -> Result<()> {
        let (a, b) = (file("a.rs"), file("b.rs"));
        let mut s = found(&[&a, &b]);
        let ui = Ui::new_proof()?;
        let t = Theme::new(0x182233, 0, false);
        s.reader = Some(text::Reader::new(&ui, &a.0, ROOM)?);
        wait(&mut s)?;
        let first = draw(&ui, &s, &t)?.tree;
        s.look_next(1);
        s.reader = Some(text::Reader::new(&ui, &b.0, ROOM)?);
        wait(&mut s)?;
        let second = draw(&ui, &s, &t)?.tree;
        // The text and the name.
        for part in [0, text::KEYS - 1] {
            let [a, b] = [read_key(&a.0) + part, read_key(&b.0) + part];
            assert!(first.rect_of(a).is_some() && first.rect_of(b).is_none());
            assert!(second.rect_of(b).is_some() && second.rect_of(a).is_none());
        }
        Ok(())
    }
    /// B137: the new name never stands over the old file's text, and it fades in.
    #[test]
    fn the_name_and_the_text_change_together() -> Result<()> {
        let a = file("a.rs");
        let b = file("a-much-longer-name-than-the-first-one.rs");
        let ink_line = "let wwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwwww = 1;\n";
        std::fs::write(&a.0, ink_line).expect("write");
        std::fs::write(&b.0, format!("{}{ink_line}", "\n".repeat(7))).expect("write");
        let mut s = found(&[&a, &b]);
        let ui = Ui::new_proof()?;
        let t = Theme::new(0xe8ecf4, 0, false);
        let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
        let wide = |f: &Temp| -> Result<u32> {
            let name = f.0.file_name().unwrap_or_default().to_string_lossy();
            Ok(ui.label(&name, 17., 600, 440, false, t.ink)?.size().0)
        };
        let (from, to) = (24 + wide(&a)? + 4, 24 + wide(&b)?);
        assert!(to > from + 60);
        s.reader = Some(text::Reader::new(&ui, &a.0, ROOM)?);
        wait(&mut s)?;
        let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
        let mut o = Observer::proof(&host)?;
        let first = film(&mut o, 300, "look-before")?.pop().ok_or("a frame")?;
        s.look_next(1);
        s.reader = Some(text::Reader::new(&ui, &b.0, ROOM)?);
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        wait(&mut s)?;
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        let way = film(&mut o, 500, "look-next")?;
        let last = way.last().ok_or("a frame")?;
        // What is drawn in a box, against the bare plate left of it.
        let ink = |px: &[u8], x: std::ops::Range<u32>, y: std::ops::Range<u32>| -> f32 {
            let at = |x: u32, y: u32| px[((y * W + x) * 4 + 1) as usize];
            y.flat_map(|y| x.clone().map(move |x| (x, y)))
                .map(|(x, y)| f32::from(at(x, y).abs_diff(at(12, y)).saturating_sub(6)))
                .sum()
        };
        let name = |px: &[u8]| ink(px, from..to, 78..102);
        // The first line, right of the line numbers.
        let line = |px: &[u8]| ink(px, 100..500, TOP_Y..TOP_Y + 22);
        let (new, old) = (name(last), line(&first));
        assert!(new > 1000. && old > 1000., "{new} {old}");
        let shares: Vec<(f32, f32)> = way
            .iter()
            .map(|px| (name(px) / new, line(px) / old))
            .collect();
        assert!(
            shares.iter().all(|(n, o)| *n <= 0.5 || *o <= 0.5),
            "new name over old text: {shares:?}"
        );
        assert!(
            shares.iter().any(|(n, _)| (0.1..0.9).contains(n)),
            "the name fades in: {shares:?}"
        );
        Ok(())
    }
    /// The text keeps its own exit (the one the name and the facts copy): none is set here.
    #[test]
    fn the_text_keeps_its_own_exit() {
        let source: String = include_str!("quick.rs").split_whitespace().collect();
        let body = concat!("r.body(ui,key,tone)?.entering(comes(", "r.held(HOLD)))");
        let after = source.split(body).nth(1).expect("the text");
        assert!(!after.starts_with(".leaving("));
    }
    #[test]
    fn a_picture_in_the_look_takes_a_hold() -> Result<()> {
        let a = file("a.png");
        let mut s = found(&[&a]);
        s.picture = Some(sample_image());
        let ui = Ui::new_proof()?;
        let t = Theme::new(0x182233, 0, false);
        let v = draw(&ui, &s, &t)?;
        let [x, y, w, h] = v.spot.ok_or("the picture's place")?;
        assert_eq!(
            v.tree
                .hit((x + w / 2) as i32, (y + h / 2) as i32, &v.targets),
            Some(PICTURE)
        );
        assert!(v.areas.contains(&(PICTURE, [x, y, w, h])));
        assert_eq!(v.tree.rect_of(PICTURE), v.spot, "the piece lies on it");
        // A picture of the full height fits too.
        s.picture = Some(glass_sys::pilot_data::Image {
            width: 346,
            height: 248,
            pixels: vec![255; 346 * 248 * 4].into(),
        });
        let v = draw(&ui, &s, &t)?;
        assert_eq!(v.tree.rect_of(PICTURE), v.spot);
        // Text files have no hold.
        let b = file("b.rs");
        let mut s = found(&[&b]);
        s.picture = Some(sample_image());
        assert!(draw(&ui, &s, &t)?.targets.iter().all(|i| *i != PICTURE));
        Ok(())
    }
    /// B115: Left and Right go on from a picture too.
    #[test]
    fn arrows_go_on_from_a_picture_in_the_look() {
        let (a, b, c) = (file("a.rs"), file("a.png"), file("b.rs"));
        let mut s = found(&[&a, &b, &c]);
        (s.look, s.pick) = (true, 1);
        s.navigate(39, false, false);
        assert!(s.pick == 2 && s.look);
        s.navigate(37, false, false);
        assert_eq!(s.pick, 1);
    }
    /// B108: a text scroll redraws nothing by itself (the event loop has no window to test).
    #[test]
    fn a_text_scroll_does_not_redraw_the_panel() {
        let source: String = include_str!("../search.rs").split_whitespace().collect();
        let scroll = "s.scroll_text(&mutinput,go,host.scale(),m)?;";
        let after: Vec<&str> = source.split(scroll).skip(1).collect();
        assert_eq!(after.len(), 2);
        for rest in after {
            let rest = rest.trim_start_matches('}');
            assert!(
                rest.contains("if!dirty{continue;}") && rest.find("if!dirty") < Some(200),
                "{:.80}",
                rest
            );
        }
    }
}
