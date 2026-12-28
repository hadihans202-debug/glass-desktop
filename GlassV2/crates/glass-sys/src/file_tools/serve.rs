//! The helper's side: `GlassV2.exe --file-job`. Reads one request, does it, says how it went.
use super::{Item, MAX_FILES, Note, Tool, Why, out, pdf_jobs};
use crate::pilot_data::Image;
use std::{
    ffi::OsString,
    fmt::Write as _,
    io::{BufRead, Read, Write},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf, Prefix},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// The whole request, 1 MB at most.
const MAX_REQUEST: usize = 1 << 20;
/// Progress goes out at most five times a second.
const PACE: Duration = Duration::from_millis(200);
/// The long side of a [`Reply::Still`].
pub(super) const STILL: u32 = 320;

/// What the shell asks for. `typed` is the owner's text for the tools that have one (a batch name,
/// a page range).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub tool: Tool,
    pub files: Vec<PathBuf>,
    pub typed: String,
}
impl Request {
    /// Length first, then tool, file count, each path and the typed text as counted UTF-16.
    pub(super) fn encode(&self) -> Option<Vec<u8>> {
        if self.files.is_empty() || self.files.len() > MAX_FILES {
            return None;
        }
        let mut body = vec![self.tool as u8];
        body.extend((self.files.len() as u16).to_le_bytes());
        let mut put = |units: Vec<u16>| {
            body.extend((u16::try_from(units.len()).ok()?).to_le_bytes());
            body.extend(units.iter().flat_map(|u| u.to_le_bytes()));
            Some(())
        };
        for f in &self.files {
            put(f.as_os_str().encode_wide().collect())?;
        }
        put(self.typed.encode_utf16().collect())?;
        if body.len() > MAX_REQUEST {
            return None;
        }
        let mut all = (body.len() as u32).to_le_bytes().to_vec();
        all.extend(body);
        Some(all)
    }
    pub(super) fn read(from: &mut impl Read) -> Option<Self> {
        let mut len = [0; 4];
        from.read_exact(&mut len).ok()?;
        let len = u32::from_le_bytes(len) as usize;
        if len > MAX_REQUEST {
            return None;
        }
        let mut body = vec![0; len];
        from.read_exact(&mut body).ok()?;
        let mut left = body.as_slice();
        let tool = Tool::ALL.get(*left.split_off_first()? as usize).copied()?;
        let count = number(&mut left)?;
        if !(1..=MAX_FILES).contains(&count) {
            return None;
        }
        let files: Vec<PathBuf> = (0..count)
            .map(|_| text(&mut left).map(PathBuf::from).filter(|p| plain(p)))
            .collect::<Option<_>>()?;
        let typed = text(&mut left)?.into_string().ok()?;
        left.is_empty().then_some(Self { tool, files, typed })
    }
}
fn number(left: &mut &[u8]) -> Option<usize> {
    let (n, rest) = left.split_first_chunk::<2>()?;
    *left = rest;
    Some(u16::from_le_bytes(*n) as usize)
}
fn text(left: &mut &[u8]) -> Option<OsString> {
    let len = number(left)? * 2;
    let (units, rest) = left.split_at_checked(len)?;
    *left = rest;
    let units: Vec<u16> = units
        .as_chunks::<2>()
        .0
        .iter()
        .map(|u| u16::from_le_bytes(*u))
        .collect();
    Some(OsString::from_wide(&units))
}
/// A full path on a drive or share, never a device.
fn plain(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p))
            if !matches!(p.kind(), Prefix::DeviceNS(_) | Prefix::Verbatim(_)))
}

/// One line on stdout, codes and numbers only. A path is spelled as UTF-16 hex.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Reply {
    /// Done, of how many (0 = not known).
    Progress(u32, u32),
    /// A [`out::PathTemp`] is about to exist under this name.
    Temp(PathBuf),
    Made(PathBuf),
    Skip(Why),
    /// The input (from 1) the coming [`Reply::End`] is about.
    At(u32),
    Note(Note),
    /// Bytes before and after.
    Sizes(u64, u64),
    /// This many lines of text are on the clipboard. The text itself never comes over the pipe.
    Copied(u32),
    /// One picture out of the clip a trim is asked for: 0 start or 1 end, the time in ms, and the
    /// picture (BGRA in memory, three colours on the pipe).
    Still(u8, u32, Image),
    /// From now on the helper must not be killed.
    Free,
    End(Result<(), Why>),
}
impl Reply {
    pub(super) fn line(&self) -> String {
        let hex = |p: &Path| -> String {
            p.as_os_str()
                .encode_wide()
                .map(|u| format!("{u:04x}"))
                .collect()
        };
        match self {
            Self::Progress(done, total) => format!("p {done} {total}\n"),
            Self::Temp(p) => format!("temp {}\n", hex(p)),
            Self::Made(p) => format!("out {}\n", hex(p)),
            Self::Skip(w) => format!("skip {}\n", *w as u8),
            Self::At(n) => format!("at {n}\n"),
            Self::Note(n) => format!("note {}\n", *n as u8),
            Self::Copied(lines) => format!("copied {lines}\n"),
            Self::Sizes(from, to) => format!("size {from} {to}\n"),
            Self::Still(end, ms, p) => {
                let mut line = format!("still {end} {ms} {} {} ", p.width, p.height);
                for c in p.pixels.as_chunks::<4>().0.iter().flat_map(|c| &c[..3]) {
                    let _ = write!(line, "{c:02x}");
                }
                line + "\n"
            }
            Self::Free => "free\n".into(),
            Self::End(Ok(())) => "end ok\n".into(),
            Self::End(Err(w)) => format!("end {}\n", *w as u8),
        }
    }
    fn parse(line: &str) -> Option<Self> {
        let path = |hex: &str| -> Option<PathBuf> {
            let units: Vec<u16> = hex
                .as_bytes()
                .chunks(4)
                .map(|c| {
                    let digits = std::str::from_utf8(c).ok().filter(|d| d.len() == 4)?;
                    u16::from_str_radix(digits, 16).ok()
                })
                .collect::<Option<_>>()?;
            Some(OsString::from_wide(&units).into())
        };
        let why = |n: &str| Why::from_code(n.parse().ok()?);
        let mut words = line.split_ascii_whitespace();
        let reply = match (words.next()?, words.next()) {
            ("p", Some(n)) => Self::Progress(n.parse().ok()?, words.next()?.parse().ok()?),
            ("temp", Some(p)) => Self::Temp(path(p)?),
            ("out", Some(p)) => Self::Made(path(p)?),
            ("skip", Some(n)) => Self::Skip(why(n)?),
            ("at", Some(n)) => Self::At(n.parse().ok()?),
            ("note", Some(n)) => Self::Note(Note::from_code(n.parse().ok()?)?),
            ("copied", Some(n)) => Self::Copied(n.parse().ok()?),
            ("size", Some(n)) => Self::Sizes(n.parse().ok()?, words.next()?.parse().ok()?),
            ("still", Some(n)) => {
                let end = n.parse().ok().filter(|n| *n < 2)?;
                let mut number = || words.next()?.parse::<u32>().ok();
                let (ms, width, height) = (number()?, number()?, number()?);
                let hex = words.next()?.as_bytes();
                let fits = (1..=STILL).contains(&width) && (1..=STILL).contains(&height);
                if !fits || hex.len() != (width * height * 6) as usize {
                    return None;
                }
                let digit = |b: u8| char::from(b).to_digit(16);
                let mut pixels = Vec::with_capacity((width * height * 4) as usize);
                for (i, two) in hex.as_chunks::<2>().0.iter().enumerate() {
                    pixels.push((digit(two[0])? * 16 + digit(two[1])?) as u8);
                    if i % 3 == 2 {
                        pixels.push(255);
                    }
                }
                let picture = Image {
                    width,
                    height,
                    pixels: pixels.into(),
                };
                Self::Still(end, ms, picture)
            }
            ("free", None) => Self::Free,
            ("end", Some("ok")) => Self::End(Ok(())),
            ("end", Some(n)) => Self::End(Err(why(n)?)),
            _ => return None,
        };
        words.next().is_none().then_some(reply)
    }
    /// Lines until the pipe closes; one we do not know, or far too long, is passed over.
    pub(super) fn read_all(from: impl Read, mut each: impl FnMut(Self) -> bool) {
        let mut from = std::io::BufReader::new(from);
        let mut line = Vec::new();
        loop {
            line.clear();
            // The longest is a square still; a path has 32767 units at most, four digits each.
            match from
                .by_ref()
                .take(u64::from(STILL * STILL * 6 + 100))
                .read_until(b'\n', &mut line)
            {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let reply = std::str::from_utf8(&line).ok().and_then(Self::parse);
            if reply.is_some_and(|r| !each(r)) {
                return;
            }
        }
    }
}

/// What an action works with: is it cancelled, and what to tell the shell.
pub struct Ctx<'a> {
    to: &'a mut dyn Write,
    cancel: &'a AtomicBool,
    said: Option<Instant>,
}
impl Ctx<'_> {
    fn say(&mut self, reply: Reply) {
        // A closed pipe also closes stdin, which stops the job.
        let _ = self
            .to
            .write_all(reply.line().as_bytes())
            .and_then(|()| self.to.flush());
    }
    /// Ask between steps, at least once a second: `Err` = clean up and return it.
    pub fn check(&self) -> Result<(), Why> {
        if self.cancel.load(Ordering::Acquire) {
            Err(Why::Stopped)
        } else {
            Ok(())
        }
    }
    /// Done, of how many; total 0 = not known. Also the sign of life, so call it often.
    pub fn progress(&mut self, done: u32, total: u32) {
        if self.said.is_none_or(|t| t.elapsed() >= PACE) {
            self.said = Some(Instant::now());
            self.say(Reply::Progress(done, total));
        }
    }
    /// A result that has its final name.
    pub fn made(&mut self, path: &Path) {
        self.say(Reply::Made(path.to_owned()));
    }
    /// One input left out.
    pub fn skip(&mut self, why: Why) {
        self.say(Reply::Skip(why));
    }
    pub fn note(&mut self, note: Note) {
        self.say(Reply::Note(note));
    }
    /// Passes on what came of reading input `i` (from 0); a failure is shown with its number.
    pub fn input<T>(&mut self, i: usize, result: Result<T, Why>) -> Result<T, Why> {
        if result.as_ref().is_err_and(|w| !w.ends_all()) {
            self.say(Reply::At(i as u32 + 1));
        }
        result
    }
    /// Lines of text put on the clipboard.
    pub fn copied(&mut self, lines: u32) {
        self.say(Reply::Copied(lines));
    }
    /// The done line then says "48 MB to 19 MB".
    pub fn sizes(&mut self, from: u64, to: u64) {
        self.say(Reply::Sizes(from, to));
    }
    pub(super) fn still(&mut self, end: u8, ms: u32, picture: Image) {
        self.say(Reply::Still(end, ms, picture));
    }
    /// For [`out::PathTemp::new`].
    pub fn temp(&mut self, path: &Path) {
        self.say(Reply::Temp(path.to_owned()));
    }
    /// A visible Office window exists, or our file is open in the owner's PowerPoint: from here on nothing may kill this helper.
    pub fn free(&mut self) {
        self.say(Reply::Free);
    }
}

/// One result per file: a file that cannot be done is left out and counted, cloud-only ones without
/// being opened. (A bundle checks every input itself and fails as a whole.)
pub fn each(
    ctx: &mut Ctx,
    files: &[PathBuf],
    mut one: impl FnMut(&mut Ctx, &Path) -> Result<PathBuf, Why>,
) -> Result<(), Why> {
    numbered(ctx, files, |ctx, i, file| {
        ctx.progress(i as u32, files.len() as u32);
        one(ctx, file)
    })
}
/// [`each`] for an action that needs the file's place in the list and tells its own progress.
pub fn numbered(
    ctx: &mut Ctx,
    files: &[PathBuf],
    mut one: impl FnMut(&mut Ctx, usize, &Path) -> Result<PathBuf, Why>,
) -> Result<(), Why> {
    for (i, file) in files.iter().enumerate() {
        ctx.check()?;
        let result = match out::online_only(file) {
            Ok(false) => one(ctx, i, file),
            Ok(true) => Err(Why::Online),
            Err(_) => Err(Why::Gone),
        };
        match result {
            Ok(made) => ctx.made(&made),
            Err(why) if why.ends_all() => return Err(why),
            Err(why) => ctx.skip(why),
        }
    }
    Ok(())
}

/// The check before a bundle (all inputs or nothing): every one is there and on this PC. Gives the
/// mark for the result.
pub fn bundle(ctx: &mut Ctx, files: &[PathBuf]) -> Result<Option<u8>, Why> {
    let mut online = false;
    for (i, file) in files.iter().enumerate() {
        if ctx.input(i, out::online_only(file).map_err(|_| Why::Gone))? {
            // Each one is counted; nothing is downloaded.
            ctx.skip(Why::Online);
            online = true;
        }
    }
    if online {
        return Err(Why::Online);
    }
    Ok(files.iter().map(|f| out::zone(f)).max().flatten())
}

fn run(request: &Request, ctx: &mut Ctx) -> Result<(), Why> {
    use super::picture::Change;
    let files = &request.files;
    let mut dirs: Vec<_> = files.iter().filter_map(|f| f.parent()).collect();
    dirs.sort();
    dirs.dedup();
    dirs.into_iter().for_each(out::sweep);
    let remade =
        |ctx: &mut Ctx, change| each(ctx, files, |c, f| super::picture::remade(c, f, change));
    match request.tool {
        Tool::Jpg => remade(ctx, Change::Jpg),
        Tool::Png => remade(ctx, Change::Png),
        Tool::NoLocation => remade(ctx, Change::NoLocation),
        Tool::TurnLeft => remade(ctx, Change::Turn { left: true }),
        Tool::TurnRight => remade(ctx, Change::Turn { left: false }),
        Tool::Names => super::names::copies(ctx, files, &request.typed),
        Tool::CopyText => super::ocr::copy_text(ctx, &files[0]),
        Tool::Lift => super::lift::make(ctx, &files[0], &request.typed),
        Tool::Zip => super::zip::zip(ctx, files),
        Tool::Unzip => super::unzip::unzip(ctx, files),
        // "?" cannot be part of a time: only a look, nothing is saved.
        Tool::Trim if request.typed.starts_with('?') => {
            super::media::stills(ctx, &files[0], &request.typed[1..])
        }
        Tool::SmallerVideo | Tool::Sound | Tool::Trim | Tool::Gif => {
            super::media::run(ctx, request.tool, files, &request.typed)
        }
        Tool::Under2Mb => each(ctx, files, |c, f| super::picture::smaller(c, f, true)),
        Tool::Under500Kb => each(ctx, files, |c, f| super::picture::smaller(c, f, false)),
        Tool::PhotosPdf => pdf_jobs::photos(ctx, files, false),
        Tool::SearchPdf => pdf_jobs::photos(ctx, files, true),
        Tool::OfficePdf => super::office::pdf(ctx, files),
        Tool::PdfPictures => pdf_jobs::pictures(ctx, &files[0]),
        Tool::JoinPdf => pdf_jobs::join(ctx, files),
        Tool::SmallerPdf => pdf_jobs::smaller(ctx, &files[0]),
        Tool::SomePages => pdf_jobs::some(ctx, &files[0], &request.typed),
        _ => Err(Why::Broken),
    }
}
pub(super) fn fits(request: &Request) -> bool {
    let items: Vec<_> = request
        .files
        .iter()
        .map(|p| Item::new(p, p.symlink_metadata().is_ok_and(|m| m.is_dir())))
        .collect();
    request.tool.built() && request.tool.fits(&items)
}

/// `GlassV2.exe --file-job`; the returned number is the exit code. Never prints an error text.
pub fn serve() -> i32 {
    if crate::lyrics_server::script::elevated() != Some(false) {
        return 2;
    }
    answer()
}
pub(super) fn answer() -> i32 {
    static CANCEL: AtomicBool = AtomicBool::new(false);
    let Ok(_com) = crate::status::Worker::new() else {
        return 2;
    };
    let Some(request) = Request::read(&mut std::io::stdin().lock()) else {
        return 2;
    };
    // One byte or a closed pipe = stop.
    if std::thread::Builder::new()
        .spawn(|| {
            let _ = std::io::stdin().lock().read(&mut [0]);
            CANCEL.store(true, Ordering::Release);
        })
        .is_err()
    {
        return 2;
    }
    let mut to = std::io::stdout();
    let mut ctx = Ctx {
        to: &mut to,
        cancel: &CANCEL,
        said: None,
    };
    let end = if fits(&request) {
        run(&request, &mut ctx)
    } else {
        Err(Why::Broken)
    };
    ctx.say(Reply::End(end));
    // The island is free again; our file may still be open in the owner's PowerPoint.
    super::office::settle();
    end.is_err().into()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    /// Runs an action in this process: its result and everything it said.
    pub fn local(
        cancel: bool,
        action: impl FnOnce(&mut Ctx) -> Result<(), Why>,
    ) -> (Result<(), Why>, Vec<Reply>) {
        let (cancel, mut to) = (AtomicBool::new(cancel), Vec::new());
        let end = action(&mut Ctx {
            to: &mut to,
            cancel: &cancel,
            said: None,
        });
        let mut said = Vec::new();
        Reply::read_all(to.as_slice(), |r| {
            said.push(r);
            true
        });
        (end, said)
    }
    fn request(files: Vec<PathBuf>) -> Request {
        Request {
            tool: Tool::Under2Mb,
            files,
            typed: "Lab \u{1f600}".into(),
        }
    }
    #[test]
    fn requests_survive_the_pipe() {
        // An unpaired surrogate is a legal file name.
        let odd: Vec<u16> = r"C:\a\".encode_utf16().chain([0xd800, 0x41]).collect();
        let mut files = vec![PathBuf::from(OsString::from_wide(&odd))];
        files.resize(MAX_FILES, r"\\nas\share\b.jpg".into());
        let asked = request(files.clone());
        let bytes = asked.encode().expect("fits");
        // What follows (the cancel byte) stays in the pipe.
        let mut pipe = bytes.iter().chain(&[9]).copied().collect::<Vec<_>>();
        let mut left = pipe.as_slice();
        assert_eq!(Request::read(&mut left), Some(asked));
        assert_eq!(left, [9]);
        files.push(r"C:\c.jpg".into());
        assert_eq!(request(files).encode(), None, "257 files");
        assert_eq!(request(vec![]).encode(), None);
        let huge = r"C:\".to_owned() + &"x".repeat(32_000);
        assert_eq!(request(vec![huge.into(); 40]).encode(), None, "over 1 MB");
        // Damaged: unknown tool, cut short, too long a length.
        pipe[4] = 200;
        assert_eq!(Request::read(&mut pipe.as_slice()), None);
        assert_eq!(Request::read(&mut &bytes[..bytes.len() - 1]), None);
        assert_eq!(Request::read(&mut [255u8; 64].as_slice()), None);
    }
    #[test]
    fn only_full_paths_that_are_files() {
        for (path, ok) in [
            (r"C:\a.jpg", true),
            (r"\\nas\share\a.jpg", true),
            (r"\\?\C:\a.jpg", true),
            ("a.jpg", false),
            (r"\a.jpg", false),
            (r"C:a.jpg", false),
            (r"\\.\PhysicalDrive0", false),
            (r"\\?\GLOBALROOT\Device\x", false),
        ] {
            let bytes = request(vec![path.into()]).encode().expect("encode");
            assert_eq!(Request::read(&mut bytes.as_slice()).is_some(), ok, "{path}");
        }
    }
    #[test]
    fn replies_survive_the_pipe() {
        let odd = OsString::from_wide(&[0x43, 0x3a, 0x5c, 0xd800, 0x20, 0x0a]);
        let still = Image {
            width: 2,
            height: 1,
            pixels: [1, 2, 3, 255, 250, 0, 16, 255].into(),
        };
        let all = [
            Reply::Progress(3, 12),
            Reply::Temp(odd.clone().into()),
            Reply::Made(odd.into()),
            Reply::Skip(Why::Online),
            Reply::Note(Note::White),
            Reply::Sizes(48_000_000, u64::MAX),
            Reply::At(3),
            Reply::Copied(14),
            Reply::Still(1, 47_500, still),
            Reply::Free,
            Reply::End(Ok(())),
            Reply::End(Err(Why::DiskFull)),
        ];
        let mut text = String::from("noise\nskip 250\nout 00zz\nout 123\nend\np 1\n");
        text += "still 2 0 1 1 000000\nstill 0 0 1 1 00\nstill 0 0 0 1 \n";
        text += "still 0 0 99999 99999 00\nstill 0 0 1 1 00+0zz\n";
        text.extend(all.iter().map(Reply::line));
        let mut got = Vec::new();
        Reply::read_all(text.as_bytes(), |r| {
            got.push(r);
            true
        });
        assert_eq!(got, all);
    }
    #[test]
    fn each_picture_tool_does_its_own_thing() {
        use super::super::picture::{MAX_AREA, Save, Source, tests::at, tests::sample};
        let _com = crate::status::Worker::new().expect("com");
        let d = out::tests::Dir::new("tools");
        let file = d.0.join("a.png");
        // Red on the left, blue on the right.
        let paint = |x, _| {
            if x < 32 {
                [0, 0, 255, 255]
            } else {
                [255, 0, 0, 255]
            }
        };
        std::fs::write(&file, sample(64, 32, Save::Png, paint)).expect("picture");
        for (tool, made, red) in [
            (Tool::Jpg, "a.jpg", (5, 5)),
            (Tool::NoLocation, "a (no location).png", (5, 5)),
            (Tool::TurnRight, "a (turned).png", (5, 5)),
            (Tool::TurnLeft, "a (turned) (2).png", (5, 60)),
            (Tool::Names, "Lab \u{1f600} 1.png", (5, 5)),
        ] {
            let asked = Request {
                tool,
                ..request(vec![file.clone()])
            };
            let (end, said) = local(false, |c| run(&asked, c));
            assert_eq!(end, Ok(()), "{tool:?}");
            let made = d.0.join(made);
            assert!(said.contains(&Reply::Made(made.clone())), "{said:?}");
            let p = Source::open(&made)
                .and_then(|s| s.read(MAX_AREA))
                .expect("reopen");
            assert!(at(&p, red.0, red.1)[2] > 200, "{tool:?}");
        }
        let same = Request {
            tool: Tool::Png,
            ..request(vec![file])
        };
        let (end, said) = local(false, |c| run(&same, c));
        assert_eq!((end, said.last()), (Ok(()), Some(&Reply::Skip(Why::IsPng))));
    }
    #[test]
    fn a_bad_file_is_left_out_but_a_full_disk_ends_the_job() {
        let d = out::tests::Dir::new("each");
        let files: Vec<_> = ["a", "b", "c"].map(|n| d.0.join(n)).into();
        std::fs::write(&files[0], b"x").expect("file");
        std::fs::write(&files[2], b"x").expect("file");
        let (end, said) = local(false, |c| each(c, &files, |_, f| Ok(f.to_owned())));
        assert_eq!(end, Ok(()));
        assert_eq!(
            said[1..],
            [
                Reply::Made(files[0].clone()),
                Reply::Skip(Why::Gone),
                Reply::Made(files[2].clone())
            ]
        );
        let (end, _) = local(false, |c| each(c, &files, |_, _| Err(Why::DiskFull)));
        assert_eq!(end, Err(Why::DiskFull));
        let (end, said) = local(true, |c| each(c, &files, |_, f| Ok(f.to_owned())));
        assert_eq!((end, said.len()), (Err(Why::Stopped), 0));
    }
}
