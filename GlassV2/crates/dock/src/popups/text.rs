//! Quick Look for text and code: the file's own words, on the glass of the look that owns them
//! (the Dock's stacks and Spotlight). Only the lines in view are drawn; the text goes with it.
use super::*;
use glass_sys::file_tools::{Item, Kind as FileKind};
use glass_sys::text_look::{self, Class, Line, Text, Why, wide};

/// One line's height, its letters' size, and the room at both sides (DIP).
const ROW: u32 = 18;
const SIZE: f32 = 13.;
const SIDE: u32 = 4;
/// Letters kept free at the left for the line numbers of code.
const GUTTER: usize = 6;
/// Lines drawn above and below what is in view.
const MORE: usize = 20;
/// The keys it uses from the one it is given: the frame, its long content, then the lines.
const CONTENT: usize = 1;
const LINES: usize = 2;
pub const KEYS: usize = 4096;
/// A held key comes again faster than this, and first after less than `FIRST`.
// shortcut: Windows' two slowest repeat rates are slower; there a held Space closes the look.
const AGAIN: Duration = Duration::from_millis(120);
const FIRST: Duration = Duration::from_millis(1100);

/// Where the text goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Go {
    Wheel(i16),
    /// Lines down (up when below 0).
    Lines(i32),
    Pages(i32),
    /// To the start (false) or the end.
    End(bool),
}
/// What a key does in a text: the arrows go a few lines.
pub fn key(vk: u16) -> Option<Go> {
    Some(match vk {
        38 => Go::Lines(-3),
        40 => Go::Lines(3),
        33 => Go::Pages(-1),
        34 => Go::Pages(1),
        35 => Go::End(true),
        36 => Go::End(false),
        _ => return None,
    })
}
/// Whether to look for text in this file: a known ending, or one that says nothing.
pub fn reads(file: &Path) -> bool {
    file.is_absolute() && (text_look::known(file) || Item::new(file, false).kind == FileKind::Other)
}
pub struct Reader {
    file: PathBuf,
    answer: mpsc::Receiver<std::result::Result<Text, Why>>,
    text: Option<Text>,
    why: Option<Why>,
    /// The room for the text (DIP) and one letter's width in it.
    room: [u32; 2],
    letter: f32,
    /// The first line in view when the lines were drawn last.
    first: usize,
    since: Instant,
    /// When a Space was seen last, and one that may be a held key's first repeat.
    space: Instant,
    maybe: Option<Instant>,
}
fn letter(ui: &Ui) -> Result<f32> {
    let width =
        |n: usize| -> Result<u32> { Ok(ui.mono(&"M".repeat(n), SIZE, 8192, u32::MAX)?.size().0) };
    Ok((width(200)? - width(100)?) as f32 / 100.)
}
fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{} KB", bytes.div_ceil(1024)),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.),
    }
}
/// Quiet colours for code on dark and on light glass.
fn ink(class: Class, tone: Tone) -> u32 {
    let (dark, light) = match class {
        Class::Plain => (0xffffffff, Tone::Light.ink()),
        Class::Word => (0xffd0b4ff, 0xff6a24b0),
        Class::Quote => (0xffa9e6a4, 0xff19602a),
        Class::Number => (0xffffc98f, 0xff874200),
        Class::Comment => (0xffb4bdca, 0xff525b68),
    };
    if tone == Tone::Dark { dark } else { light }
}
/// The lines drawn while line `first` is the topmost in view.
fn window(first: usize, all: usize, height: u32) -> std::ops::Range<usize> {
    let end = first + (height / ROW) as usize + 1 + MORE;
    first.saturating_sub(MORE).min(all)..end.min(all)
}
impl Reader {
    /// Starts to read `file` for a body of `room` DIP; the thread that calls this is woken.
    pub fn new(ui: &Ui, file: &Path, room: [u32; 2]) -> Result<Self> {
        let letter = letter(ui)?;
        let columns = ((room[0] - 2 * SIDE) as f32 / letter) as usize - GUTTER;
        let (tell, answer) = mpsc::channel();
        let (path, wake) = (file.to_path_buf(), preview::wake());
        glass_sys::named("dock-text", move || {
            let _ = tell.send(text_look::read(&path, columns));
            wake()
        });
        Ok(Self {
            file: file.into(),
            answer,
            text: None,
            why: None,
            room,
            letter,
            first: 0,
            since: Instant::now(),
            space: Instant::now(),
            maybe: None,
        })
    }
    pub fn file(&self) -> &Path {
        &self.file
    }
    /// The text is there: draw `body`.
    pub fn ready(&self) -> bool {
        self.text.is_some()
    }
    /// There is text, or by its name there will be in a moment.
    pub fn expects(&self) -> bool {
        self.ready() || self.why.is_none() && text_look::known(&self.file)
    }
    /// A ".ts" that holds a film, not a program.
    pub fn film(&self) -> bool {
        let ts = self
            .file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("ts"));
        ts && self.why == Some(Why::NotText)
    }
    /// How long (ms) what is read still waits for the card that opens.
    pub(super) fn delay(&self) -> f32 {
        self.held(220.)
    }
    /// What is left (ms) of the first `ms` since the file was asked for.
    pub fn held(&self, ms: f32) -> f32 {
        (ms - self.since.elapsed().as_secs_f32() * 1000.).max(0.)
    }
    /// "Rust, 214 lines, 8 KB".
    pub fn facts(&self) -> Option<String> {
        let t = self.text.as_ref()?;
        let lines = match t.total {
            1 => "1 line".into(),
            n if t.cut => format!("the first {n} lines"),
            n => format!("{n} lines"),
        };
        Some(format!("{}, {lines}, {}", t.kind, size(t.bytes)))
    }
    /// Takes the answer, and notes how far the text was scrolled. True: draw the look again.
    pub fn poll(&mut self, input: &mut Input, scale: f32) -> Result<bool> {
        if self.text.is_none() && self.why.is_none() {
            match self.answer.try_recv() {
                Ok(Ok(text)) => self.text = Some(text),
                Ok(Err(why)) => self.why = Some(why),
                Err(mpsc::TryRecvError::Empty) => return Ok(false),
                Err(_) => self.why = Some(Why::Unreadable),
            }
            return Ok(true);
        }
        let Some(scroll) = input.scroller().filter(|s| s.changed()) else {
            return Ok(false);
        };
        let first = (scroll.position()?.max(0.) / scale) as usize / ROW as usize;
        let far = first.abs_diff(self.first) >= MORE / 2;
        if far {
            self.first = first;
        }
        Ok(far)
    }
    /// The text in its frame, `room` large; lines come and go in it as it is scrolled.
    pub fn body(&self, ui: &Ui, key: usize, tone: Tone) -> Result<Node> {
        let [w, h] = self.room;
        let (lines, cut) = (self.text.as_ref()).map_or((&[][..], false), |t| (&t.lines, t.cut));
        let height = (lines.len() as u32 + u32::from(cut)) * ROW;
        let mut rows = vec![];
        for i in window(self.first, lines.len(), h) {
            let still = |n: Node| n.entering(Appear::NONE).leaving(Appear::NONE);
            let row = still(self.line(ui, &lines[i], tone)?.keyed(key + LINES + i));
            rows.push((0, i as u32 * ROW, row));
        }
        let quiet = ink(Class::Comment, tone);
        if cut {
            let words = ui.label("Open the file to see the rest", 12., 500, w, false, quiet)?;
            let x = (w - words.size().0) / 2;
            rows.push((x, height - ROW, words));
        } else if lines.is_empty() && self.ready() {
            let words = ui.label("This file is empty", 13., 500, w, false, quiet)?;
            let (lw, lh) = words.size();
            rows.push(((w - lw) / 2, (h - lh) / 2, words));
        }
        Ok(Node::tall(w, height.max(h))?
            .keyed(key + CONTENT)
            .with_children(rows)?
            .viewport(h)?
            .keyed(key)
            .entering(Appear {
                scale: 1.,
                ..Appear::ENTER
            })
            .leaving(QUICK))
    }
    fn line(&self, ui: &Ui, line: &Line, tone: Tone) -> Result<Node> {
        let w = self.room[0];
        let mut parts = vec![];
        let mut put = |x: f32, text: &str, argb: u32| -> Result<()> {
            let x = x.round() as u32;
            if !text.trim().is_empty() && x < w {
                let label = ui.mono(text, SIZE, w - x, argb)?;
                let y = ROW.saturating_sub(label.size().1) / 2;
                parts.push((x, y, label));
            }
            Ok(())
        };
        let left = SIDE as f32 + GUTTER as f32 * self.letter;
        if let Some(n) = line.number {
            let n = n.to_string();
            let free = (GUTTER - 2).saturating_sub(n.len()) as f32;
            put(
                SIDE as f32 + free * self.letter,
                &n,
                ink(Class::Comment, tone),
            )?;
        }
        let code = self.text.as_ref().is_some_and(|t| t.code);
        let left = if code { left } else { left / 2. };
        if line.text.chars().any(|c| wide(c) != 1) {
            // Letters of double width are not on the grid: the line in one piece.
            put(left, &line.text, ink(Class::Plain, tone))?;
        } else {
            let mut at = 0;
            for (run, class) in &line.runs {
                let text = &line.text[run.clone()];
                let blank = text.len() - text.trim_start().len();
                let x = left + (at + blank) as f32 * self.letter;
                put(x, &text[blank..], ink(*class, tone))?;
                at += text.chars().count();
            }
        }
        Ok(Node::leaf(w, ROW, Paint::Empty)?.with_children(parts)?)
    }
    /// After each tree with `body` in it, whose top lies `top` DIP down the window: the wheel,
    /// the pointer and `go` belong to the text. (Tell `Input::viewport` None when it goes.)
    pub fn attach(&self, host: &Host, input: &mut Input, top: u32, key: usize) -> Result<()> {
        // (lines melt at an edge with more beyond it)
        input.soft_edges(16.);
        Ok(input.viewport(host, top, Some((key, key + CONTENT)))?)
    }
    /// The layer that answers the pointer in the text.
    pub fn target(key: usize) -> usize {
        key + CONTENT
    }
    pub fn go(&self, input: &mut Input, to: Go, scale: f32, motion: Motion) -> Result<()> {
        let page = (self.room[1] - 2 * ROW) as f32;
        let Some(scroll) = input.scroller() else {
            return Ok(());
        };
        match to {
            Go::Wheel(d) => scroll
                .wheel(d.into(), d % 120 != 0, scale, motion)
                .map(drop),
            Go::Lines(n) => (scroll.scroll_by(n as f32 * ROW as f32 * scale, motion)).map(drop),
            Go::Pages(n) => scroll.scroll_by(n as f32 * page * scale, motion).map(drop),
            Go::End(end) => {
                let to = if end { scroll.limit() } else { 0. };
                scroll.reveal_to(to, motion)
            }
        }?;
        Ok(())
    }
    /// A Space that says nothing about being held: true closes the look at once. One that may be
    /// the held key's first repeat waits for `spaced`.
    pub(super) fn space(&mut self, now: Instant) -> bool {
        let gap = now.duration_since(self.space);
        self.space = now;
        self.maybe = (AGAIN..FIRST).contains(&gap).then_some(now);
        gap >= FIRST
    }
    /// No repeat followed it: it was a second press.
    pub(super) fn spaced(&mut self, now: Instant) -> bool {
        let due = self.maybe.is_some_and(|t| now.duration_since(t) >= AGAIN);
        if due {
            self.maybe = None;
        }
        due
    }
    pub(super) fn wait(&self) -> Duration {
        self.maybe
            .map_or(IDLE, |t| AGAIN.saturating_sub(t.elapsed()))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const KEY: usize = 5000;
    const ROOM: [u32; 2] = [640, 360];
    /// A file of its own that goes with the test.
    pub(in super::super) struct Temp(pub PathBuf);
    impl Temp {
        pub(in super::super) fn new(name: &str, text: &[u8]) -> Self {
            let path =
                std::env::temp_dir().join(format!("dock-text-{}-{name}", std::process::id()));
            std::fs::write(&path, text).expect("temp file");
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    impl Reader {
        pub(in super::super) fn answered(&self) -> bool {
            self.text.is_some() || self.why.is_some()
        }
        /// The worker's answer, waited for.
        pub(in super::super) fn wait_for(&mut self) {
            match self.answer.recv().expect("an answer") {
                Ok(text) => self.text = Some(text),
                Err(why) => self.why = Some(why),
            }
        }
    }
    fn reader(ui: &Ui, name: &str, text: &str) -> Result<Reader> {
        let file = Temp::new(name, text.as_bytes());
        let mut r = Reader::new(ui, &file.0, ROOM)?;
        r.wait_for();
        Ok(r)
    }
    fn still() -> Motion {
        Motion::resolve(Preset::Default, "layout", |_| None, false, false, false)
    }
    fn shown(host: &Host) -> Vec<usize> {
        (0..2100)
            .filter(|i| host.layer(KEY + LINES + i).is_ok())
            .collect()
    }

    #[test]
    fn what_is_read_and_what_keeps_its_old_look() -> Result<()> {
        for (name, yes) in [
            (r"C:\a\b.rs", true),
            (r"C:\a\readme", true),
            (r"C:\a\b.xyz", true),
            (r"C:\a\b.png", false),
            (r"C:\a\b.pdf", false),
            (r"C:\a\b.docx", false),
            ("b.rs", false),
        ] {
            assert_eq!(reads(Path::new(name)), yes, "{name}");
        }
        let ui = Ui::new_proof()?;
        let code = reader(&ui, "a.ts", "let a = 1;\n")?;
        assert!(code.ready() && !code.film());
        assert_eq!(
            code.facts().as_deref(),
            Some("TypeScript, 1 line, 11 bytes")
        );
        let mut film = vec![0u8; 400];
        (film[0], film[188]) = (0x47, 0x47);
        let file = Temp::new("b.ts", &film);
        let mut r = Reader::new(&ui, &file.0, ROOM)?;
        assert!(r.expects(), "a known name opens as text at once");
        r.wait_for();
        assert!(r.film() && !r.ready() && !r.expects());
        // The wait counts from when the file was asked for, and never goes below nothing.
        r.since = Instant::now() - Duration::from_millis(100);
        assert!(r.held(90.) == 0. && (1. ..=120.).contains(&r.delay()));
        // An unknown one only once it proved to be text.
        let mut r = reader(&ui, "c.unknown", "words")?;
        assert!(r.expects());
        (r.text, r.why) = (None, None);
        assert!(!r.expects());
        assert_eq!(
            reader(&ui, "d.txt", "")?.facts().as_deref(),
            Some("Text, 0 lines, 0 bytes")
        );
        assert_eq!(
            (size(1025), size(3 << 20)),
            ("2 KB".into(), "3.0 MB".into())
        );
        Ok(())
    }
    #[test]
    fn a_long_file_draws_only_what_is_near() -> Result<()> {
        for first in 0..2000 {
            let rows = window(first, 2000, ROOM[1]);
            assert!(rows.len() < 80 && rows.contains(&first));
            let last = (first + ROOM[1] as usize / ROW as usize).min(1999);
            assert!(rows.contains(&last));
        }
        assert_eq!((window(0, 0, 360), window(0, 3, 360)), (0..0, 0..3));
        let ui = Ui::new_proof()?;
        let text: String = (1..=2500)
            .map(|n| format!("let line_{n} = {n};\n"))
            .collect();
        let mut r = reader(&ui, "long.rs", &text)?;
        assert_eq!(
            r.text.as_ref().map(|t| (t.lines.len(), t.cut)),
            Some((2000, true))
        );
        assert!(
            r.facts()
                .ok_or("facts")?
                .starts_with("Rust, the first 2000 lines")
        );
        let mut host = ui.host(Kind::Popup, &r.body(&ui, KEY, Tone::Dark)?, 100, false)?;
        let mut input = Input::default();
        r.attach(&host, &mut input, 0, KEY)?;
        let pass = |r: &mut Reader, host: &mut Host, input: &mut Input| -> Result<()> {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(500) {
                Input::pump(&mut [])?;
                if r.poll(input, 1.)? {
                    host.animate_tree(r.body(&ui, KEY, Tone::Dark)?, still())?;
                    r.attach(host, input, 0, KEY)?;
                }
                Input::wait(host, Duration::from_millis(10))?;
            }
            Ok(())
        };
        assert_eq!(shown(&host), (0..41).collect::<Vec<_>>());
        r.go(&mut input, Go::End(true), 1., still())?;
        pass(&mut r, &mut host, &mut input)?;
        let end = shown(&host);
        assert_eq!(end.last(), Some(&1999));
        assert!(end.len() < 80 && end[0] > 1900, "{end:?}");
        r.go(&mut input, Go::Pages(-1), 1., still())?;
        pass(&mut r, &mut host, &mut input)?;
        let at = input.scroller().ok_or("a scroller")?.position()?;
        assert_eq!(
            at,
            (2001 * ROW - ROOM[1]) as f32 - (ROOM[1] - 2 * ROW) as f32
        );
        r.go(&mut input, Go::End(false), 1., still())?;
        pass(&mut r, &mut host, &mut input)?;
        assert_eq!(
            shown(&host),
            (0..41).collect::<Vec<_>>(),
            "no layer is left over"
        );
        Ok(())
    }
    #[test]
    fn code_stands_on_its_grid() -> Result<()> {
        let ui = Ui::new_proof()?;
        let r = reader(&ui, "grid.rs", "\tfn main() { \"a\" }\n漢字 = 1\nplain")?;
        let line = |i: usize| r.line(&ui, &r.text.as_ref().expect("text").lines[i], Tone::Dark);
        let at = |n: &Node| {
            n.children()
                .iter()
                .map(|c| c.origin().0)
                .collect::<Vec<_>>()
        };
        let x = |c: usize| (SIDE as f32 + (GUTTER + c) as f32 * r.letter).round() as u32;
        // The number, "fn" at column 4, "main() { " at 7, the quote at 16.
        let first = at(&line(0)?);
        assert_eq!(first[1..4], [x(4), x(7), x(16)]);
        assert_eq!(line(1)?.children().len(), 2, "its number and one piece");
        assert!(r.letter > 7. && r.letter < 8.5, "{}", r.letter);
        // Every line, however long, fits its row.
        let long = reader(&ui, "wide.txt", &"word ".repeat(180))?;
        let text = long.text.as_ref().ok_or("text")?;
        assert!(text.lines.len() > 5);
        for l in &text.lines {
            long.line(&ui, l, Tone::Light)?;
        }
        Ok(())
    }
    #[test]
    fn code_is_readable_on_dark_and_on_light_glass() {
        for (tone, plate) in [(Tone::Dark, 0x25282c), (Tone::Light, LIGHT_PLATE)] {
            for class in [
                Class::Plain,
                Class::Word,
                Class::Quote,
                Class::Number,
                Class::Comment,
            ] {
                let (a, b) = (
                    glass_core::luminance(ink(class, tone)) + 0.05,
                    glass_core::luminance(plate) + 0.05,
                );
                let contrast = (a / b).max(b / a);
                assert!(contrast >= 5., "{class:?} on {tone:?}: {contrast:.1}");
            }
        }
    }
    #[test]
    fn a_held_space_does_not_close_what_it_opened() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut r = reader(&ui, "space.txt", "a")?;
        let t = r.space;
        let ms = |n| t + Duration::from_millis(n);
        // Held: the first repeat after half a second, then every 33 ms.
        assert!(!r.space(ms(500)) && !r.spaced(ms(520)));
        for i in 1..40 {
            assert!(!r.space(ms(500 + i * 33)) && !r.spaced(ms(500 + i * 33 + 30)));
        }
        // Pressed again soon after: a moment later it counts.
        assert!(!r.space(ms(2300)) && r.wait() > Duration::ZERO);
        assert!(r.spaced(ms(2300 + 121)) && !r.spaced(ms(2600)));
        // And at once when there is no doubt.
        assert!(r.space(ms(9000)));
        Ok(())
    }
}
