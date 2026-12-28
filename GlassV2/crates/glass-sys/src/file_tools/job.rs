//! The shell's side: starts the helper, listens to it, stops it. One job at a time.
use super::{
    MAX_FILES, Note, Tool, Why, enabled, out,
    serve::{Reply, Request},
};
use crate::{
    desktop::{Fullscreen, FullscreenKind, game_foreground_with, owner_games},
    lyrics_server::script,
    pilot_data::Image,
};
use std::{
    io::Write,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    System::{JobObjects::*, Threading::*},
};

/// Cancel, games and silence are looked at this often while a job runs.
const TICK: Duration = Duration::from_millis(200);
/// From "please stop" to the end by force.
const GRACE: Duration = Duration::from_secs(5);

/// The job that runs or just ended, for the island pill and the shelf card.
#[derive(Clone, Debug)]
pub struct View {
    /// Another number for every job, so a new result is noticed once.
    pub id: u32,
    pub tool: Tool,
    /// How many files were asked for.
    pub files: usize,
    /// Done, of how many; `total` 0 = not known (no ring, the glyph pulses).
    pub done: u32,
    pub total: u32,
    /// Finished results, each whole. They stay when a job is stopped.
    pub made: Vec<PathBuf>,
    /// Inputs left out.
    pub skipped: Vec<Why>,
    pub notes: Vec<Note>,
    /// Bytes before and after, from the tools that make a video smaller.
    pub sizes: Option<(u64, u64)>,
    /// Lines of text put on the clipboard ([`Tool::CopyText`] makes no file).
    pub copied: u32,
    /// The input (from 1) that ended the job, 0 = none in particular.
    pub at: u32,
    /// Cancel was pressed: hide the button.
    pub stopping: bool,
    /// `None` while it runs.
    pub end: Option<Result<(), Why>>,
}
impl View {
    /// 0 to 1 for the ring and the bar.
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.done as f32 / self.total as f32).min(1.))
    }
    /// It ended and there is something to show.
    pub fn ready(&self) -> bool {
        self.end == Some(Ok(())) && (!self.made.is_empty() || self.copied > 0)
    }
    /// The one line on the island. Never a file name.
    pub fn line(&self) -> String {
        let made = self.made.len();
        match self.end {
            None if self.stopping => "Stopping".into(),
            None => {
                let doing = self.tool.doing();
                match self.total {
                    0 | 1 => doing.into(),
                    // One step per file; any other total (bytes, pages) is a percentage.
                    n if n as usize == self.files => {
                        format!("{doing} \u{b7} {} of {n}", (self.done + 1).min(n))
                    }
                    n => {
                        let percent = u64::from(self.done.min(n)) * 100 / u64::from(n);
                        format!("{doing} \u{b7} {percent}%")
                    }
                }
            }
            Some(Err(why)) if made > 0 => format!("{} \u{b7} {made} made", why.line()),
            // A folder holds more files than were picked.
            Some(Err(Why::Online)) if self.tool == Tool::Zip && self.skipped.len() > 1 => {
                format!("{} files are only in the cloud", self.skipped.len())
            }
            // A bundle that met cloud-only files.
            Some(Err(why)) if self.files > 1 && self.skipped.contains(&why) => {
                let n = self.skipped.iter().filter(|w| **w == why).count();
                format!("{} \u{b7} {n} of {} files", why.line(), self.files)
            }
            Some(Err(why)) if self.files > 1 && self.at > 0 => {
                format!("File {} \u{b7} {}", self.at, why.line())
            }
            Some(Err(why)) => why.line().into(),
            Some(Ok(())) if self.copied > 0 => {
                let s = if self.copied == 1 { "" } else { "s" };
                format!("Copied {} line{s} of text", self.copied)
            }
            // Nothing came out: never "Ready".
            Some(Ok(())) if made == 0 => match self.skipped.split_first() {
                Some((first, rest)) if rest.iter().all(|w| w == first) => first.line().into(),
                Some(_) => format!("Nothing to save, {} left out", self.skipped.len()),
                None => Why::Broken.line().into(),
            },
            Some(Ok(())) if self.tool == Tool::OfficePdf && !self.skipped.is_empty() => {
                let mut line = format!("{made} ready, {} could not be made", self.skipped.len());
                // One reason he can act on is said.
                if let Some((first, rest)) = self.skipped.split_first()
                    && *first != Why::NoPdf
                    && rest.iter().all(|w| w == first)
                {
                    line += &format!(" \u{b7} {}", first.line());
                }
                line
            }
            Some(Ok(())) => {
                let mut line = String::from("Ready");
                if let Some((from, to)) = self.sizes {
                    line += &format!(" \u{b7} {} to {}", size(from), size(to));
                }
                if !self.skipped.is_empty() {
                    line += &format!(", {} left out", self.skipped.len());
                }
                for (i, note) in self.notes.iter().enumerate() {
                    if !self.notes[..i].contains(note) {
                        line += &format!(" \u{b7} {}", note.line());
                    }
                }
                line
            }
        }
    }
}

/// "48 MB", decimal like [`Tool::Under2Mb`].
fn size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..10_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        10_000_000..1_000_000_000 => format!("{} MB", bytes / 1_000_000),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

struct State {
    view: Option<View>,
    cancel: bool,
    last_id: u32,
}
static STATE: Mutex<State> = Mutex::new(State {
    view: None,
    cancel: false,
    last_id: 0,
});
type Wake = Arc<dyn Fn() + Send + Sync>;
static WAKE: Mutex<Option<Wake>> = Mutex::new(None);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}
/// The bar's wake, called after every change of [`view`] (at most five times a second for progress).
pub fn set_wake(wake: impl Fn() + Send + Sync + 'static) {
    *WAKE.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(wake));
}
fn change(change: impl FnOnce(&mut View)) {
    if let Some(view) = &mut state().view {
        change(view);
    }
    let wake = WAKE.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(wake) = wake {
        wake();
    }
}
/// What the island shows now.
pub fn view() -> Option<View> {
    state().view.clone()
}
/// The Cancel button. The job is over when [`View::end`] is set, 5 s later at most (an open Office
/// window is waited for).
pub fn cancel() {
    {
        let mut s = state();
        if !s.view.as_ref().is_some_and(|v| v.end.is_none()) {
            return;
        }
        s.cancel = true;
    }
    change(|v| v.stopping = true);
}
/// Forgets a finished job (the bar, once it has shown the result long enough). A running one stays.
pub fn clear() {
    let mut s = state();
    if s.view.as_ref().is_some_and(|v| v.end.is_some()) {
        s.view = None;
    }
}

fn begin(tool: Tool, files: usize) -> bool {
    {
        let mut s = state();
        if s.view.as_ref().is_some_and(|v| v.end.is_none()) {
            return false;
        }
        s.last_id += 1;
        s.cancel = false;
        s.view = Some(View {
            id: s.last_id,
            tool,
            files,
            done: 0,
            total: 0,
            made: Vec::new(),
            skipped: Vec::new(),
            notes: Vec::new(),
            sizes: None,
            copied: 0,
            at: 0,
            stopping: false,
            end: None,
        });
    }
    change(|_| {});
    true
}
fn finish(end: Result<(), Why>) {
    change(|v| v.end = Some(end));
}

/// Starts a job, for every door; returns at once. `typed` is the owner's text for the tools that
/// ask for one, else "". False = a job is already running (the island shows it). Any other refusal
/// shows on the island like a failed job.
pub fn start(tool: Tool, files: Vec<PathBuf>, typed: &str) -> bool {
    if matches!(tool, Tool::Cover | Tool::Sharper) {
        // A window, not a job; the island only says why there is none.
        let opened = files.first().map_or(Err(Why::Broken), |f| match tool {
            Tool::Sharper => super::sharpen::open(f),
            _ => super::cover::open(f),
        });
        if opened.is_err() && begin(tool, 1) {
            finish(opened);
        }
        return true;
    }
    if !begin(tool, files.len()) {
        return false;
    }
    let request = Request {
        tool,
        files,
        typed: typed.to_owned(),
    };
    // All waiting is done off the caller's (UI) thread.
    if std::thread::Builder::new()
        .name("file-job".into())
        .spawn(move || finish(guarded(&request)))
        .is_err()
    {
        finish(Err(Why::Broken));
    }
    true
}
fn guarded(request: &Request) -> Result<(), Why> {
    let (mut cmd, mut held) = helper(request.tool)?;
    watch(&mut cmd, request, GRACE, request.tool.stall(), &mut held)
}
/// The helper for a tool, if one may run now, and the question whether it must stop.
fn helper(tool: Tool) -> Result<(Command, impl FnMut() -> Option<Why>), Why> {
    // Pop-up windows and other processes have no island to show or cancel a job on.
    if !crate::preview::in_shell() || !tool.built() {
        return Err(Why::Broken);
    }
    if !enabled() {
        return Err(Why::Off);
    }
    if script::elevated() != Some(false) {
        return Err(Why::Elevated);
    }
    let mut screen = Fullscreen::default();
    let mut game = move || {
        let manual = owner_games();
        held(screen.kind(&manual), game_foreground_with(&manual))
    };
    if let Some(why) = game() {
        return Err(why);
    }
    // Only ever ourselves: this module is also linked into ModePicker.
    let exe = std::env::current_exe().map_err(|_| Why::Broken)?;
    if !exe
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("GlassV2.exe"))
    {
        return Err(Why::Broken);
    }
    let mut cmd = Command::new(exe);
    cmd.arg("--file-job");
    if let Some(root) = std::env::var_os("SystemRoot") {
        // Never hold the owner's folder open.
        cmd.current_dir(PathBuf::from(root).join("System32"));
    }
    Ok((cmd, game))
}
/// The game rule: full-screen video is fine, anything else that holds the screen is not. Only a
/// known game is called one.
fn held(screen: FullscreenKind, game: bool) -> Option<Why> {
    match screen {
        _ if game => Some(Why::Game),
        FullscreenKind::Game => Some(Why::FullScreen),
        FullscreenKind::None | FullscreenKind::Video => None,
    }
}

fn job_object() -> Option<OwnedHandle> {
    // SAFETY: a new unnamed job object, owned from here on.
    unsafe {
        let job = CreateJobObjectW(None, None).ok()?;
        Some(OwnedHandle::from_raw_handle(job.0))
    }
}
/// Memory limit, and whether the helper dies with this handle.
fn limit(job: &OwnedHandle, kill: bool, memory: usize) -> Option<()> {
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        ProcessMemoryLimit: memory,
        ..Default::default()
    };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    if kill {
        info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    }
    // SAFETY: our own live job handle and a size-matched policy.
    unsafe {
        SetInformationJobObject(
            HANDLE(job.as_raw_handle()),
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )
    }
    .ok()
}

enum Event {
    /// The request is written; this pipe is now the Cancel line.
    Sent(std::process::ChildStdin),
    Said(Reply),
}
/// The job on the island: until it is done, stuck, cancelled or `stop` gives a reason.
fn watch(
    cmd: &mut Command,
    request: &Request,
    grace: Duration,
    stall: Duration,
    stop: &mut dyn FnMut() -> Option<Why>,
) -> Result<(), Why> {
    let mut stop = || {
        let cancel = state().cancel;
        let why = if cancel { Some(Why::Stopped) } else { stop() };
        if why.is_some() {
            change(|v| v.stopping = true);
        }
        why
    };
    talk(cmd, request, grace, stall, &mut stop, &mut |reply| {
        change(|v| match reply {
            Reply::Progress(done, total) => (v.done, v.total) = (done, total),
            Reply::Made(path) => v.made.push(path),
            Reply::Skip(why) => v.skipped.push(why),
            Reply::At(n) => v.at = n,
            Reply::Note(note) => v.notes.push(note),
            Reply::Sizes(from, to) => v.sizes = Some((from, to)),
            Reply::Copied(lines) => v.copied = lines,
            Reply::Still(..) | Reply::Temp(_) | Reply::Free | Reply::End(_) => {}
        })
    })
}
/// The first and the last picture of the part a trim would keep, with their times in ms.
pub struct Stills(pub [(u32, Image); 2]);
/// Asks a helper of its own for them, so no video is ever read in the shell; it saves nothing and
/// does not show on the island. Waits for it: call it on a worker. `newer` says that nobody wants
/// the answer any more (asked five times a second); the helper then ends at once.
pub fn stills(path: PathBuf, typed: &str, newer: &mut dyn FnMut() -> bool) -> Option<Stills> {
    let request = Request {
        tool: Tool::Trim,
        files: vec![path],
        typed: format!("?{typed}"),
    };
    // A job at work comes first.
    if view().is_some_and(|v| v.end.is_none()) {
        return None;
    }
    let (mut cmd, mut held) = helper(Tool::Trim).ok()?;
    ask(&mut cmd, &request, &mut || {
        held().or_else(|| newer().then_some(Why::Stopped))
    })
}
/// The helper behind [`super::lift::file`]: like [`stills`], not on the island. A job at work
/// comes first.
pub(super) fn lifted(
    path: PathBuf,
    outline: String,
    newer: &mut dyn FnMut() -> bool,
) -> Result<PathBuf, Why> {
    if view().is_some_and(|v| v.end.is_none()) {
        return Err(Why::Working);
    }
    let request = Request {
        tool: Tool::Lift,
        files: vec![path],
        typed: outline,
    };
    let (mut cmd, mut held) = helper(Tool::Lift)?;
    let (mut made, mut skipped) = (None, None);
    talk(
        &mut cmd,
        &request,
        Duration::ZERO,
        request.tool.stall(),
        &mut || held().or_else(|| newer().then_some(Why::Stopped)),
        &mut |reply| match reply {
            Reply::Made(p) => made = Some(p),
            Reply::Skip(why) => skipped = Some(why),
            _ => {}
        },
    )?;
    made.ok_or(skipped.unwrap_or(Why::Broken))
}
fn ask(
    cmd: &mut Command,
    request: &Request,
    stop: &mut dyn FnMut() -> Option<Why>,
) -> Option<Stills> {
    const WAIT: Duration = Duration::from_secs(30);
    let (mut start, mut end) = (None, None);
    let hear = &mut |reply| match reply {
        Reply::Still(0, ms, p) => start = Some((ms, p)),
        Reply::Still(_, ms, p) => end = Some((ms, p)),
        _ => {}
    };
    talk(cmd, request, Duration::ZERO, WAIT, stop, hear).ok()?;
    Some(Stills([start?, end?]))
}
/// Runs `cmd` as the helper until it is done, stuck or `stop` gives a reason, and passes on what it
/// says about its work. [`helper`] has refused an elevated shell before this; the helper refuses
/// again by itself.
fn talk(
    cmd: &mut Command,
    request: &Request,
    grace: Duration,
    stall: Duration,
    stop: &mut dyn FnMut() -> Option<Why>,
    hear: &mut dyn FnMut(Reply),
) -> Result<(), Why> {
    if request.files.len() > MAX_FILES {
        return Err(Why::TooMany);
    }
    let bytes = request.encode().ok_or(Why::TooMany)?;
    let job = job_object().ok_or(Why::Broken)?;
    limit(&job, true, request.tool.memory()).ok_or(Why::Broken)?;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags((CREATE_NO_WINDOW | CREATE_SUSPENDED | BELOW_NORMAL_PRIORITY_CLASS).0)
        .spawn()
        .map_err(|_| Why::Broken)?;
    let (tx, rx) = mpsc::channel();
    let talk = script::start(&child, &job)
        .and_then(|()| child.stdin.take().zip(child.stdout.take()))
        .and_then(|(mut to, from)| {
            // On its own thread: a helper that never reads must not hold up Cancel.
            std::thread::Builder::new()
                .name("file-job-pipe".into())
                .spawn(move || {
                    if to.write_all(&bytes).is_ok() && tx.send(Event::Sent(to)).is_ok() {
                        Reply::read_all(from, |r| tx.send(Event::Said(r)).is_ok());
                    }
                })
                .ok()
        });
    if talk.is_none() {
        // It may not be in the job object yet.
        let _ = child.kill();
        let _ = child.wait();
        return Err(Why::Broken);
    }

    let (mut line, mut temps, mut free, mut end) = (None, Vec::new(), false, None);
    let mut asked: Option<(Why, Instant)> = None;
    let mut heard = Instant::now();
    let mut tick = heard;
    loop {
        match rx.recv_timeout(TICK) {
            Ok(Event::Sent(pipe)) => line = Some(pipe),
            Ok(Event::Said(reply)) => {
                heard = Instant::now();
                match reply {
                    Reply::Temp(path) => temps.push(path),
                    Reply::Free => {
                        free = true;
                        limit(&job, false, request.tool.memory());
                    }
                    Reply::End(how) => {
                        end = Some(how);
                        break;
                    }
                    said => hear(said),
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        let gap = tick.elapsed();
        if gap < TICK {
            continue;
        }
        tick = Instant::now();
        if gap > Duration::from_secs(10) {
            // The PC slept: that was not the helper's silence.
            heard = tick;
        }
        if asked.is_none() {
            asked = stop().map(|why| (why, tick));
        }
        if asked.is_some()
            && let Some(mut line) = line.take()
        {
            let _ = line.write_all(&[1]);
        }
        if free {
            continue;
        }
        if asked.is_some_and(|(_, since)| since.elapsed() >= grace) {
            break;
        }
        if heard.elapsed() >= stall {
            asked.get_or_insert((Why::Stuck, tick));
            break;
        }
    }
    // Ends a helper that still runs, except a free one: that goes by itself.
    drop(job);
    if !(free && end.is_some()) {
        let _ = child.wait();
    }
    // What it said last may still be unread: a half-made folder, or a whole result.
    while let Ok(event) = rx.recv_timeout(Duration::from_secs(1)) {
        match event {
            Event::Said(Reply::Temp(path)) => temps.push(path),
            Event::Said(Reply::End(how)) => end = Some(how),
            Event::Said(said) => hear(said),
            Event::Sent(_) => {}
        }
    }
    temps.iter().for_each(|t| out::remove_temp(t));
    match (end, asked) {
        (Some(Ok(())), _) => Ok(()),
        (_, Some((why, _))) => Err(why),
        (Some(Err(why)), None) => Err(why),
        (None, None) => Err(Why::Broken),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{out::tests::Dir, picture, serve};
    use super::*;
    use std::io::Read;

    static ONE: Mutex<()> = Mutex::new(());
    const ROLE: &str = "FILE_JOB_FAKE";
    const LONG: Duration = Duration::from_secs(60);

    /// Not a test by itself: the other tests start this exe again as the helper.
    #[test]
    fn fake_helper() {
        let Ok(role) = std::env::var(ROLE) else {
            return;
        };
        // The test runner has already begun a line.
        println!();
        match role.as_str() {
            "front door" => std::process::exit(serve::serve()),
            // Past the check for an elevated token: the tests may run under one.
            "serve" => std::process::exit(serve::answer()),
            _ => {}
        }
        let mut head = [0; 4];
        std::io::stdin().read_exact(&mut head).expect("length");
        let mut body = vec![0; u32::from_le_bytes(head) as usize];
        std::io::stdin().read_exact(&mut body).expect("request");
        let say = |r: Reply| {
            let _ = std::io::stdout().write_all(r.line().as_bytes());
            let _ = std::io::stdout().flush();
        };
        let dir = PathBuf::from(std::env::var_os("FILE_JOB_DIR").expect("folder"));
        match role.as_str() {
            "crash" => {}
            // Deaf to Cancel, with half-made results of both kinds.
            "deaf" => {
                let mut temp = out::Temp::new(&dir, None).expect("temp");
                temp.file().write_all(&[1; 5000]).expect("write");
                let folder = out::PathTemp::new(&dir, "", None, |p| say(Reply::Temp(p.to_owned())));
                let folder = folder.expect("folder");
                std::fs::write(folder.path().join("1.png"), b"x").expect("page");
                let _again = out::PathTemp::new(&dir, "pdf", None, |p| {
                    say(Reply::Temp(p.to_owned()));
                });
                say(Reply::Made(dir.join("whole.jpg")));
                std::thread::sleep(LONG);
            }
            // Begins its half-made folder only when the shell no longer listens.
            "late" => {
                std::thread::sleep(Duration::from_secs(1));
                let folder = out::PathTemp::new(&dir, "", None, |p| say(Reply::Temp(p.to_owned())));
                let folder = folder.expect("folder");
                std::fs::write(folder.path().join("1.png"), b"x").expect("page");
                std::thread::sleep(LONG);
            }
            // An Office window is open: takes its own time after Cancel.
            "free" => {
                say(Reply::Free);
                say(Reply::Progress(0, 1));
                let _ = std::io::stdin().read(&mut [0]);
                std::thread::sleep(Duration::from_millis(1500));
                std::fs::write(dir.join("saved"), b"x").expect("saved");
                say(Reply::End(Err(Why::Stopped)));
            }
            // The job is over, but our file is still open in the owner's PowerPoint.
            "waiter" => {
                say(Reply::Free);
                say(Reply::End(Err(Why::OfficeLong)));
                std::thread::sleep(Duration::from_secs(4));
                std::fs::write(dir.join("closed"), b"x").expect("closed");
            }
            _ => unreachable!(),
        }
        std::process::exit(0);
    }
    fn helper(role: &str, dir: &Dir) -> Command {
        let mut cmd = Command::new(std::env::current_exe().expect("test exe"));
        cmd.args([
            "--exact",
            "file_tools::job::tests::fake_helper",
            "--nocapture",
        ])
        .env(ROLE, role)
        .env("FILE_JOB_DIR", &dir.0);
        cmd
    }
    fn request(files: Vec<PathBuf>) -> Request {
        Request {
            tool: Tool::Under500Kb,
            files,
            typed: String::new(),
        }
    }
    fn wait_for(what: impl Fn(&View) -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        while !view().is_some_and(|v| what(&v)) {
            assert!(Instant::now() < until, "waited too long");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_real_helper_does_a_real_job() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let d = Dir::new("real");
        let _com = crate::status::Worker::new().expect("com");
        let photo =
            picture::tests::sample(1200, 900, picture::Save::Jpeg(98), picture::tests::noise());
        std::fs::write(
            d.0.join("p\u{635}.jpg"),
            picture::tests::with_exif(&photo, 6),
        )
        .expect("photo");
        let files = vec![d.0.join("p\u{635}.jpg"), d.0.join("gone.jpg")];
        assert!(begin(Tool::Under500Kb, 2));
        assert!(
            !start(Tool::Under2Mb, files.clone(), ""),
            "one job at a time"
        );
        let end = watch(
            &mut helper("serve", &d),
            &request(files),
            GRACE,
            LONG,
            &mut || None,
        );
        finish(end);
        let v = view().expect("view");
        assert_eq!(v.end, Some(Ok(())));
        assert!(v.ready());
        assert_eq!(v.made, [d.0.join("p\u{635} (under 500 KB).jpg")]);
        assert_eq!(v.line(), "Ready, 1 left out");
        let made = std::fs::read(&v.made[0]).expect("result");
        assert!(made.len() <= 500_000 && !picture::leaks(&made));
        clear();
        assert!(view().is_none());
    }
    #[test]
    fn a_look_at_a_clip_makes_no_job_and_ends_when_nobody_wants_it() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let d = Dir::new("look");
        let path = {
            let _com = crate::status::Worker::new().expect("com");
            super::super::media::tests::clip(&d, "a.mp4", (320, 240), false)
        };
        let request = Request {
            tool: Tool::Trim,
            files: vec![path],
            typed: "?0:01-0:02".into(),
        };
        let got = ask(&mut helper("serve", &d), &request, &mut || None);
        let Stills([(from, a), (to, b)]) = got.expect("two pictures");
        assert_eq!((from, to), (1000, 2000));
        assert!((a.width, a.height) == (320, 240) && a.pixels != b.pixels);
        assert!(view().is_none(), "nothing on the island");
        let late = Instant::now();
        let stop = &mut || Some(Why::Stopped);
        assert!(ask(&mut helper("deaf", &d), &request, stop).is_none());
        assert!(late.elapsed() < Duration::from_secs(5));
        assert_eq!(d.names(), ["a.mp4"]);
    }
    #[test]
    fn cancel_ends_a_deaf_helper_and_nothing_stays_behind() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let d = Dir::new("deaf");
        for by_hand in [true, false] {
            assert!(begin(Tool::Under500Kb, 1));
            let started = Instant::now();
            let end = std::thread::scope(|s| {
                let job = s.spawn(|| {
                    let mut stop = || {
                        (!by_hand && view().is_some_and(|v| !v.made.is_empty()))
                            .then_some(Why::Game)
                    };
                    let grace = Duration::from_millis(400);
                    watch(
                        &mut helper("deaf", &d),
                        &request(vec![d.0.join("a.jpg")]),
                        grace,
                        LONG,
                        &mut stop,
                    )
                });
                wait_for(|v| !v.made.is_empty());
                assert!(
                    !d.names().is_empty() || !by_hand,
                    "half-made files are there"
                );
                clear();
                assert!(view().is_some(), "a running job is not forgotten");
                if by_hand {
                    cancel();
                    assert_eq!(view().expect("view").line(), "Stopping");
                }
                job.join().expect("watch")
            });
            let why = if by_hand { Why::Stopped } else { Why::Game };
            assert_eq!(end, Err(why));
            finish(end);
            assert!(started.elapsed() < Duration::from_secs(20));
            assert_eq!(d.names(), [""; 0], "temps of both kinds are gone");
        }
        assert_eq!(
            view().expect("view").line(),
            "Stopped for your game \u{b7} 1 made"
        );
        clear();
    }
    #[test]
    fn a_temp_told_just_before_the_end_is_removed_too() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let d = Dir::new("late");
        assert!(begin(Tool::Under500Kb, 1));
        // While this waits, the name of the folder stands unread in the pipe.
        let mut stop = || {
            let until = Instant::now() + Duration::from_secs(20);
            while !d.names().iter().any(|n| d.0.join(n).join("1.png").exists()) {
                assert!(Instant::now() < until, "waited too long");
                std::thread::sleep(Duration::from_millis(10));
            }
            Some(Why::Game)
        };
        let ask = request(vec![d.0.join("a.jpg")]);
        let end = watch(
            &mut helper("late", &d),
            &ask,
            Duration::ZERO,
            LONG,
            &mut stop,
        );
        finish(end);
        clear();
        assert_eq!((end, d.names()), (Err(Why::Game), vec![]));
    }
    #[test]
    fn silence_and_a_crash_end_the_job() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let d = Dir::new("crash");
        for (role, stall, why) in [
            ("crash", LONG, Why::Broken),
            ("deaf", Duration::from_secs(3), Why::Stuck),
        ] {
            assert!(begin(Tool::Under500Kb, 1));
            let ask = request(vec![d.0.join("a.jpg")]);
            let end = watch(&mut helper(role, &d), &ask, GRACE, stall, &mut || None);
            assert_eq!(end, Err(why));
            finish(end);
            assert_eq!(d.names(), [""; 0]);
        }
        clear();
    }
    #[test]
    fn a_helper_with_an_office_window_is_never_killed() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let d = Dir::new("free");
        assert!(begin(Tool::Under500Kb, 1));
        let mut stop = || {
            view()
                .is_some_and(|v| v.total == 1)
                .then_some(Why::FullScreen)
        };
        let short = Duration::from_millis(100);
        let ask = request(vec![d.0.join("a.docx")]);
        // Grace and silence both run out long before it is done.
        let end = watch(
            &mut helper("free", &d),
            &ask,
            short,
            Duration::from_secs(20),
            &mut stop,
        );
        assert_eq!(end, Err(Why::FullScreen));
        finish(end);
        assert_eq!(d.names(), ["saved"], "it got to its own end");
        clear();
    }
    #[test]
    fn a_job_that_stopped_waiting_leaves_the_island_and_its_helper_goes_on() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let d = Dir::new("waiter");
        let ask = request(vec![d.0.join("a.pptx")]);
        let end = watch(&mut helper("waiter", &d), &ask, GRACE, LONG, &mut || None);
        assert_eq!(end, Err(Why::OfficeLong));
        assert_eq!(d.names(), [""; 0], "the shell does not wait for it");
        let until = Instant::now() + Duration::from_secs(20);
        while d.names() != ["closed"] {
            assert!(Instant::now() < until, "the helper was ended");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    #[test]
    fn an_elevated_helper_refuses() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let d = Dir::new("elevated");
        let ask = request(vec![d.0.join("gone.jpg")]);
        let end = watch(
            &mut helper("front door", &d),
            &ask,
            GRACE,
            LONG,
            &mut || None,
        );
        let refused = script::elevated() != Some(false);
        assert_eq!(end, if refused { Err(Why::Broken) } else { Ok(()) });
    }
    #[test]
    fn outside_the_shell_nothing_starts() {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(start(Tool::Under2Mb, vec![r"C:\a.jpg".into()], ""));
        wait_for(|v| v.end.is_some());
        assert_eq!(view().expect("view").end, Some(Err(Why::Broken)));
        clear();
        let many = request(vec![r"C:\a.jpg".into(); MAX_FILES + 1]);
        let end = watch(&mut Command::new("none"), &many, GRACE, LONG, &mut || None);
        assert_eq!(end, Err(Why::TooMany));
    }
    #[test]
    fn only_video_may_hold_the_screen() {
        assert_eq!(held(FullscreenKind::None, false), None);
        assert_eq!(held(FullscreenKind::Video, false), None);
        assert_eq!(held(FullscreenKind::Game, false), Some(Why::FullScreen));
        assert_eq!(held(FullscreenKind::Game, true), Some(Why::Game));
        assert_eq!(
            held(FullscreenKind::None, true),
            Some(Why::Game),
            "a game in a window"
        );
    }
    #[test]
    fn the_island_says_what_is_true() {
        let mut v = View {
            id: 1,
            tool: Tool::Under2Mb,
            files: 12,
            done: 2,
            total: 12,
            made: vec![],
            skipped: vec![],
            notes: vec![],
            sizes: None,
            copied: 0,
            at: 0,
            stopping: false,
            end: None,
        };
        assert_eq!(v.line(), "Making smaller \u{b7} 3 of 12");
        (v.done, v.total) = (400, 1000);
        assert_eq!(
            (v.line().as_str(), v.fraction()),
            ("Making smaller \u{b7} 40%", Some(0.4))
        );
        v.total = 0;
        assert_eq!((v.line().as_str(), v.fraction()), ("Making smaller", None));
        // Nothing came out: the reason, never "Ready".
        v.end = Some(Ok(()));
        v.skipped = vec![Why::Already2Mb; 2];
        assert_eq!(
            (v.line().as_str(), v.ready()),
            ("Already under 2 MB", false)
        );
        v.skipped.push(Why::Online);
        assert_eq!(v.line(), "Nothing to save, 3 left out");
        v.made = vec!["x".into(); 9];
        v.notes = vec![Note::White; 3];
        assert_eq!(
            v.line(),
            "Ready, 3 left out \u{b7} see-through parts became white"
        );
        let mut office = v.clone();
        (office.tool, office.skipped) = (Tool::OfficePdf, vec![Why::NoPdf]);
        assert_eq!(office.line(), "9 ready, 1 could not be made");
        v.end = Some(Err(Why::Stopped));
        assert_eq!(
            (v.line().as_str(), v.ready()),
            ("Stopped \u{b7} 9 made", false)
        );
        v.made.clear();
        (v.end, v.tool) = (Some(Err(Why::Online)), Tool::Zip);
        assert_eq!(v.line(), "3 files are only in the cloud");
        v.end = Some(Ok(()));
        (v.made, v.skipped, v.notes) = (vec!["x".into()], vec![], vec![]);
        v.sizes = Some((48_200_000, 1_940_000));
        assert_eq!(v.line(), "Ready \u{b7} 48 MB to 1.9 MB");
        // Text went to the clipboard: the count, never the words.
        let mut text = v.clone();
        (text.made, text.skipped, text.notes) = (vec![], vec![], vec![]);
        (text.end, text.copied) = (Some(Ok(())), 14);
        assert_eq!(
            (text.line().as_str(), text.ready()),
            ("Copied 14 lines of text", true)
        );
        text.copied = 1;
        assert_eq!(text.line(), "Copied 1 line of text");
        // A bundle: which one, or how many.
        v.made.clear();
        v.tool = Tool::JoinPdf;
        (v.end, v.at) = (Some(Err(Why::Unreadable)), 3);
        assert_eq!(v.line(), "File 3 \u{b7} Couldn't read this file");
        (v.end, v.skipped) = (Some(Err(Why::Online)), vec![Why::Online; 2]);
        assert_eq!(
            v.line(),
            "Only in the cloud, not on this PC \u{b7} 2 of 12 files"
        );
    }
}
