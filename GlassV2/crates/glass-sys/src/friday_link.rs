//! Glass and the FRIDAY process talk over one local named pipe per user.
//! Island states, button presses and short display text cross it: her reply
//! (400 characters at most), up to 8 result titles and sources, what an
//! Ask would send (300 characters) and a short hint (80). Never audio, the full prompt or provider
//! data. The pipe admits only this user, and each end checks that the other
//! is the expected program file before reading a line.
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    sync::{Arc, Mutex, mpsc},
};
use windows::{
    Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        Storage::FileSystem::*,
        System::{IO::*, Pipes::*, Threading::*},
    },
    core::{HSTRING, PWSTR, Result},
};

/// What FRIDAY is doing, for the island. Every state names its session,
/// except Down and Hint.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Woke(u64),
    /// Live words so far.
    Heard(u64, String),
    Thinking(u64),
    Speaking(u64),
    Answer(u64, u8),
    /// The request needs the user's OK before it leaves this PC.
    Ask(u64),
    MayRemember(u64),
    Done(u64),
    Cancel(u64),
    /// Her answer text for the card, at most REPLY characters.
    Reply(u64, String),
    /// One result row: index (below RESULTS), title, source.
    Result(u64, u8, String, String),
    /// What an Ask would send: a short kind ("web search") and the text.
    Preview(u64, String, String),
    Down(Reason),
    /// A short line for her island outside any session ("Meeting started"),
    /// at most HINT characters.
    Hint(String),
    /// The FRIDAY process went away (never sent on the wire).
    Gone,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Offline,
    MicBlocked,
    NoModel,
    NoKey,
}
impl Reason {
    const NAMES: [(Reason, &'static str); 4] = [
        (Reason::Offline, "offline"),
        (Reason::MicBlocked, "mic"),
        (Reason::NoModel, "model"),
        (Reason::NoKey, "key"),
    ];
    pub fn words(self) -> &'static str {
        match self {
            Reason::Offline => "Offline",
            Reason::MicBlocked => "Mic blocked",
            Reason::NoModel => "Model not ready",
            Reason::NoKey => "No cloud key",
        }
    }
}
/// What the island asks of FRIDAY.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// The FRIDAY shortcut or a click on her island.
    Press,
    Cancel(u64),
    Send(u64),
    RememberSend(u64),
    RememberLocal(u64),
    Local(u64),
    Edit(u64),
    /// Open result `index` of this session's answer.
    Open(u64, u8),
    /// Open her area search (the lens).
    Lens,
    /// Words typed in Spotlight's "Ask FRIDAY" row: she takes them as if heard
    /// (at most PREVIEW characters, never empty).
    Ask(String),
}
/// The longest line either end accepts, in bytes.
pub const MAX: usize = 512;
/// Display limits, in characters.
pub const REPLY: usize = 400;
pub const RESULTS: u8 = 8;
pub const PREVIEW: usize = 300;
pub const HINT: usize = 80;
const KIND: usize = 24;
const SOURCE: usize = 60;
/// At most `n` characters, with control characters (newlines, the tab
/// separator) turned into spaces.
fn cut(text: &str, n: usize) -> String {
    text.chars()
        .take(n)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}
/// Trim the line's last field until the whole line fits.
fn fit(mut line: String) -> String {
    while line.len() > MAX - 1 {
        line.pop();
    }
    line
}
/// Two text fields split by a tab, both non-empty.
fn pair(text: Option<&str>, a: usize, b: usize) -> Option<(String, String)> {
    let (x, y) = text?.split_once('\t')?;
    (!x.trim().is_empty() && !y.trim().is_empty() && !y.contains('\t'))
        .then(|| (cut(x, a), cut(y, b)))
}
impl Event {
    pub fn line(&self) -> Option<String> {
        Some(match self {
            Event::Woke(id) => format!("woke {id}"),
            Event::Heard(id, words) => fit(format!("heard {id} {}", cut(words, MAX))),
            Event::Thinking(id) => format!("thinking {id}"),
            Event::Speaking(id) => format!("speaking {id}"),
            Event::Answer(id, n) => format!("answer {id} {n}"),
            Event::Ask(id) => format!("ask {id}"),
            Event::MayRemember(id) => format!("mayremember {id}"),
            Event::Done(id) => format!("done {id}"),
            Event::Cancel(id) => format!("cancel {id}"),
            Event::Reply(id, text) => fit(format!("reply {id} {}", cut(text, REPLY))),
            // The source goes first, so trimming to fit shortens the title.
            Event::Result(id, i, title, source) if *i < RESULTS => fit(format!(
                "result {id} {i} {}\t{}",
                cut(source, SOURCE),
                cut(title, MAX)
            )),
            Event::Result(..) => return None,
            Event::Preview(id, kind, text) => fit(format!(
                "preview {id} {}\t{}",
                cut(kind, KIND),
                cut(text, PREVIEW)
            )),
            Event::Down(r) => format!("down {}", Reason::NAMES.iter().find(|n| n.0 == *r)?.1),
            Event::Hint(text) => format!("hint {}", cut(text, HINT)),
            Event::Gone => return None,
        })
    }
    pub fn parse(line: &str) -> Option<Self> {
        let mut parts = line.splitn(3, ' ');
        let verb = parts.next()?;
        let arg = parts.next();
        let id = || arg?.parse::<u64>().ok();
        Some(match verb {
            "woke" => Event::Woke(id()?),
            "heard" => Event::Heard(id()?, parts.next().unwrap_or_default().into()),
            "thinking" => Event::Thinking(id()?),
            "speaking" => Event::Speaking(id()?),
            "answer" => Event::Answer(id()?, parts.next()?.parse().ok()?),
            "ask" => Event::Ask(id()?),
            "mayremember" if parts.next().is_none() => Event::MayRemember(id()?),
            "done" => Event::Done(id()?),
            "cancel" => Event::Cancel(id()?),
            "reply" => Event::Reply(id()?, cut(parts.next().filter(|t| !t.is_empty())?, REPLY)),
            "result" => {
                let (i, rest) = parts.next()?.split_once(' ')?;
                let i = i.parse().ok().filter(|i| *i < RESULTS)?;
                let (source, title) = pair(Some(rest), SOURCE, MAX)?;
                Event::Result(id()?, i, title, source)
            }
            "preview" => {
                let (kind, text) = pair(parts.next(), KIND, PREVIEW)?;
                Event::Preview(id()?, kind, text)
            }
            "down" => Event::Down(Reason::NAMES.iter().find(|n| Some(n.1) == arg)?.0),
            "hint" => Event::Hint(cut(
                line.strip_prefix("hint ")
                    .filter(|t| !t.trim().is_empty())?,
                HINT,
            )),
            _ => return None,
        })
    }
}
impl Command {
    pub fn line(&self) -> String {
        match self {
            Command::Press => "press".into(),
            Command::Cancel(id) => format!("cancel {id}"),
            Command::Send(id) => format!("send {id}"),
            Command::RememberSend(id) => format!("remember-send {id}"),
            Command::RememberLocal(id) => format!("remember-local {id}"),
            Command::Local(id) => format!("local {id}"),
            Command::Edit(id) => format!("edit {id}"),
            Command::Open(id, i) => format!("open {id} {i}"),
            Command::Lens => "lens".into(),
            Command::Ask(text) => fit(format!("ask {}", cut(text, PREVIEW))),
        }
    }
    pub fn parse(line: &str) -> Option<Self> {
        let (verb, arg) = line.split_once(' ').unwrap_or((line, ""));
        let id = || arg.parse::<u64>().ok();
        Some(match verb {
            "press" if arg.is_empty() => Command::Press,
            "lens" if arg.is_empty() => Command::Lens,
            "ask" if !arg.trim().is_empty() => Command::Ask(cut(arg, PREVIEW)),
            "cancel" => Command::Cancel(id()?),
            "send" => Command::Send(id()?),
            "remember-send" => Command::RememberSend(id()?),
            "remember-local" => Command::RememberLocal(id()?),
            "local" => Command::Local(id()?),
            "edit" => Command::Edit(id()?),
            "open" => {
                let (id, i) = arg.split_once(' ')?;
                let i = i.parse().ok().filter(|i| *i < RESULTS)?;
                Command::Open(id.parse().ok()?, i)
            }
            _ => return None,
        })
    }
}

/// Optional local companion, always resolved beside the running shell.
pub fn installed_companion() -> Option<std::path::PathBuf> {
    let path = std::env::current_exe()
        .ok()?
        .with_file_name("GlassV2Friday.exe");
    path.is_file().then_some(path)
}

/// This user's pipe name. `tag` keeps tests apart from the live pipe.
pub fn name(tag: &str) -> Result<String> {
    Ok(format!(r"\\.\pipe\GlassV2.Friday{tag}.{}", user_sid()?))
}
fn user_sid() -> Result<String> {
    // SAFETY: our own process pseudo-handle.
    sid_of(unsafe { GetCurrentProcess() })
}
/// The string SID of the user a process runs as.
fn sid_of(process: HANDLE) -> Result<String> {
    // SAFETY: query-only token access; a u64 buffer keeps TOKEN_USER aligned;
    // the string from ConvertSidToStringSidW is freed with LocalFree.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
        let token = OwnedHandle::from_raw_handle(token.0);
        let mut len = 0;
        let _ = GetTokenInformation(HANDLE(token.as_raw_handle()), TokenUser, None, 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        GetTokenInformation(
            HANDLE(token.as_raw_handle()),
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            len,
            &mut len,
        )?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let sid = text
            .to_string()
            .map_err(|_| windows::core::Error::from(E_FAIL));
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        sid
    }
}

/// One connected end. Reads and writes may run on different threads.
pub struct Conn {
    pipe: OwnedHandle,
    /// The other end's process id.
    peer: u32,
    pending: Mutex<Vec<u8>>,
}
// SAFETY: the pipe was opened for overlapped I/O; each call uses its own
// OVERLAPPED and event, so concurrent use from two threads is allowed.
unsafe impl Send for Conn {}
// SAFETY: as above; the read buffer is behind a Mutex.
unsafe impl Sync for Conn {}
fn event() -> Result<OwnedHandle> {
    // SAFETY: an unnamed manual-reset event owned by the caller.
    unsafe {
        Ok(OwnedHandle::from_raw_handle(
            CreateEventW(None, true, false, None)?.0,
        ))
    }
}
fn raw(h: &OwnedHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}
/// Wait for overlapped I/O or `stop`. Ok(None) when stopped (I/O cancelled).
fn finish(pipe: HANDLE, ov: &OVERLAPPED, stop: Option<HANDLE>, ms: u32) -> Result<Option<u32>> {
    let handles: Vec<HANDLE> = std::iter::once(ov.hEvent).chain(stop).collect();
    // SAFETY: the OVERLAPPED stays alive until the I/O is finished or cancelled below.
    unsafe {
        let r = WaitForMultipleObjects(&handles, false, ms);
        if r != WAIT_OBJECT_0 {
            let _ = CancelIoEx(pipe, Some(ov));
            let mut n = 0;
            if GetOverlappedResult(pipe, ov, &mut n, true).is_ok() && r == WAIT_TIMEOUT {
                // It finished while we cancelled it.
                return Ok(Some(n));
            }
            return if r == WAIT_TIMEOUT {
                Err(ERROR_TIMEOUT.into())
            } else {
                Ok(None)
            };
        }
        let mut n = 0;
        GetOverlappedResult(pipe, ov, &mut n, false)?;
        Ok(Some(n))
    }
}
/// The peer is this user running the expected program file (compared after
/// resolving junctions and subst drives on both sides).
fn peer_is(pid: u32, exe: &Path) -> bool {
    // SAFETY: a query-only handle, closed when `process` drops.
    let same_user = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map(|h| unsafe { OwnedHandle::from_raw_handle(h.0) })
        .is_ok_and(|h| {
            sid_of(HANDLE(h.as_raw_handle()))
                .is_ok_and(|peer| user_sid().is_ok_and(|own| peer == own))
        });
    let real = |p: &Path| {
        std::fs::canonicalize(p)
            .ok()
            .map(|p| p.as_os_str().to_ascii_lowercase())
    };
    same_user
        && crate::desktop::process_file(pid)
            .ok()
            .and_then(|p| real(Path::new(&p)))
            .is_some_and(|p| Some(p) == real(exe))
}
impl Conn {
    /// Connect to FRIDAY's pipe and check that `server` owns it.
    pub fn open(name: &str, server: &Path) -> Result<Self> {
        // SAFETY: plain open of an existing pipe for overlapped read/write.
        // A busy pipe fails at once; the Link's backoff tries again.
        let pipe = unsafe {
            CreateFileW(
                &HSTRING::from(name),
                (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )?
        };
        // SAFETY: the handle was just opened and is owned here.
        let pipe = unsafe { OwnedHandle::from_raw_handle(pipe.0) };
        let mut pid = 0;
        // SAFETY: query on our own connected pipe handle.
        unsafe { GetNamedPipeServerProcessId(raw(&pipe), &mut pid)? };
        if !peer_is(pid, server) {
            return Err(E_ACCESSDENIED.into());
        }
        Ok(Self::new(pipe, pid))
    }
    fn new(pipe: OwnedHandle, peer: u32) -> Self {
        Self {
            pipe,
            peer,
            pending: Mutex::new(Vec::new()),
        }
    }
    /// The next whole line, or None once `stop` is set or the peer leaves.
    /// Longer lines than MAX are dropped whole.
    pub fn read(&self, stop: HANDLE) -> Result<Option<String>> {
        let done = event()?;
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| windows::core::Error::from(E_FAIL))?;
        let mut skipping = false;
        loop {
            if let Some(i) = pending.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = pending.drain(..=i).collect();
                if skipping || i > MAX {
                    skipping = false;
                    continue;
                }
                return Ok(Some(
                    String::from_utf8_lossy(&line[..i])
                        .trim_end_matches('\r')
                        .into(),
                ));
            }
            if pending.len() > MAX {
                pending.clear();
                skipping = true;
            }
            let mut buf = [0u8; MAX];
            let mut ov = OVERLAPPED {
                hEvent: raw(&done),
                ..Default::default()
            };
            // SAFETY: buf and ov outlive the I/O, which `finish` completes or cancels.
            let started = unsafe { ReadFile(raw(&self.pipe), Some(&mut buf), None, Some(&mut ov)) };
            if let Err(e) = started
                && e.code() != ERROR_IO_PENDING.to_hresult()
            {
                return if e.code() == ERROR_BROKEN_PIPE.to_hresult() {
                    Ok(None)
                } else {
                    Err(e)
                };
            }
            match finish(raw(&self.pipe), &ov, Some(stop), INFINITE) {
                Ok(Some(n)) => pending.extend_from_slice(&buf[..n as usize]),
                Ok(None) => return Ok(None),
                Err(e) if e.code() == ERROR_BROKEN_PIPE.to_hresult() => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }
    /// Send one line; fails after a second if the peer stops reading.
    pub fn write(&self, line: &str) -> Result<()> {
        if line.len() >= MAX || line.contains('\n') {
            return Err(E_INVALIDARG.into());
        }
        self.send(format!("{line}\n").as_bytes())
    }
    fn send(&self, data: &[u8]) -> Result<()> {
        let done = event()?;
        let mut ov = OVERLAPPED {
            hEvent: raw(&done),
            ..Default::default()
        };
        // SAFETY: data and ov outlive the I/O, which `finish` completes or cancels.
        let started = unsafe { WriteFile(raw(&self.pipe), Some(data), None, Some(&mut ov)) };
        if let Err(e) = started
            && e.code() != ERROR_IO_PENDING.to_hresult()
        {
            return Err(e);
        }
        match finish(raw(&self.pipe), &ov, None, 1000)? {
            Some(n) if n as usize == data.len() => Ok(()),
            _ => Err(E_FAIL.into()),
        }
    }
}

/// FRIDAY's side: wait for Glass on this user's pipe.
pub struct Listener {
    name: HSTRING,
    client: std::path::PathBuf,
}
impl Listener {
    pub fn new(name: &str, client: &Path) -> Self {
        Self {
            name: name.into(),
            client: client.into(),
        }
    }
    /// The next connection from `client`, or None once `stop` is set.
    /// Other callers are disconnected unread.
    pub fn accept(&self, stop: HANDLE) -> Result<Option<Conn>> {
        loop {
            // SAFETY: a zero-wait check of the caller's stop event.
            if unsafe { WaitForSingleObject(stop, 0) } == WAIT_OBJECT_0 {
                return Ok(None);
            }
            let pipe = self.create()?;
            let done = event()?;
            let mut ov = OVERLAPPED {
                hEvent: raw(&done),
                ..Default::default()
            };
            // SAFETY: ov outlives the wait in `finish`.
            let started = unsafe { ConnectNamedPipe(raw(&pipe), Some(&mut ov)) };
            if let Err(e) = started {
                let code = e.code();
                if code == ERROR_PIPE_CONNECTED.to_hresult() {
                    // Already connected between create and connect.
                } else if code == ERROR_NO_DATA.to_hresult() {
                    // A caller connected and left before we got here: wait for the next.
                    continue;
                } else if code != ERROR_IO_PENDING.to_hresult() {
                    return Err(e);
                } else if finish(raw(&pipe), &ov, Some(stop), INFINITE)?.is_none() {
                    return Ok(None);
                }
            }
            let mut pid = 0;
            // SAFETY: query on our own connected pipe handle.
            unsafe { GetNamedPipeClientProcessId(raw(&pipe), &mut pid)? };
            if peer_is(pid, &self.client) {
                return Ok(Some(Conn::new(pipe, pid)));
            }
            // SAFETY: drop a stranger before reading anything from it.
            unsafe {
                let _ = DisconnectNamedPipe(raw(&pipe));
            }
        }
    }
    fn create(&self) -> Result<OwnedHandle> {
        // Only this user, and no one can create the pipe first in our name.
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{})", user_sid()?));
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the descriptor is freed with LocalFree after the pipe exists.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &sddl,
                SDDL_REVISION_1,
                &mut sd,
                None,
            )?;
            let sa = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: false.into(),
            };
            let pipe = CreateNamedPipeW(
                &self.name,
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                MAX as u32 * 4,
                MAX as u32 * 4,
                0,
                Some(&sa),
            );
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            if pipe.is_invalid() {
                return Err(windows::core::Error::from_thread());
            }
            Ok(OwnedHandle::from_raw_handle(pipe.0))
        }
    }
}

/// Glass's side: starts FRIDAY's program when her pipe is missing, keeps
/// reconnecting in the background, hands events to the UI thread through
/// `wake`, and sends presses.
pub struct Link {
    events: mpsc::Receiver<Event>,
    conn: Arc<Mutex<Option<Arc<Conn>>>>,
    stop: Arc<OwnedHandle>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Link {
    pub fn start(
        name: String,
        server: std::path::PathBuf,
        wake: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        let stop = Arc::new(event()?);
        let conn: Arc<Mutex<Option<Arc<Conn>>>> = Default::default();
        let (tx, events) = mpsc::channel();
        let (s, c) = (stop.clone(), conn.clone());
        let worker = std::thread::spawn(move || {
            let mut delay = 500;
            loop {
                // SAFETY: wait on our own stop event.
                if unsafe { WaitForSingleObject(raw(&s), 0) } == WAIT_OBJECT_0 {
                    return;
                }
                let opened = Conn::open(&name, &server);
                if let Err(e) = &opened
                    && e.code() == ERROR_FILE_NOT_FOUND.to_hresult()
                    && !crate::desktop::game_holds_screen()
                {
                    // Nobody serves the pipe: start FRIDAY; she exits when Glass leaves.
                    let _ = std::process::Command::new(&server).spawn();
                }
                if let Ok(link) = opened {
                    delay = 500;
                    let link = Arc::new(link);
                    if let Ok(mut slot) = c.lock() {
                        *slot = Some(link.clone())
                    }
                    while let Ok(Some(line)) = link.read(raw(&s)) {
                        if let Some(e) = Event::parse(&line) {
                            if tx.send(e).is_err() {
                                return;
                            }
                            wake()
                        }
                    }
                    if let Ok(mut slot) = c.lock() {
                        *slot = None
                    }
                    if tx.send(Event::Gone).is_err() {
                        return;
                    }
                    wake();
                }
                // SAFETY: as above; a stop ends the backoff at once.
                if unsafe { WaitForSingleObject(raw(&s), delay) } == WAIT_OBJECT_0 {
                    return;
                }
                delay = (delay * 2).min(30_000);
            }
        });
        Ok(Self {
            events,
            conn,
            stop,
            worker: Some(worker),
        })
    }
    pub fn try_recv(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
    /// False when FRIDAY isn't connected or didn't take the line in time.
    pub fn send(&self, c: &Command) -> bool {
        let conn = self.conn.lock().ok().and_then(|c| c.clone());
        conn.is_some_and(|conn| {
            if matches!(c, Command::Lens | Command::Open(..)) {
                // Her lens window, or the result she opens, takes focus: let her
                // process do it after our key press or click.
                // SAFETY: plain call with the connected peer's process id.
                let _ = unsafe {
                    windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(conn.peer)
                };
            }
            conn.write(&c.line()).is_ok()
        })
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        // SAFETY: wakes the worker's waits; it exits without touching the UI.
        unsafe {
            let _ = SetEvent(raw(&self.stop));
        }
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

#[test]
fn lines_round_trip_and_reject_junk() {
    for e in [
        Event::Woke(7),
        Event::Heard(7, "open spotify".into()),
        Event::Thinking(7),
        Event::Speaking(7),
        Event::Answer(7, 3),
        Event::Ask(7),
        Event::MayRemember(7),
        Event::Done(7),
        Event::Cancel(7),
        Event::Reply(7, "Focus playlist is on, 42 minutes.".into()),
        Event::Result(7, 0, "Deep Focus · Spotify".into(), "spotify.com".into()),
        Event::Result(7, 7, "Last row".into(), "local files".into()),
        Event::Preview(7, "web search".into(), "focus music for coding".into()),
        Event::Down(Reason::MicBlocked),
        Event::Hint("Meeting started".into()),
    ] {
        assert_eq!(Event::parse(&e.line().unwrap_or_default()), Some(e));
    }
    assert_eq!(Event::Gone.line(), None);
    // A hint is cut to HINT characters, newlines become spaces.
    let hint = Event::parse(
        &Event::Hint(format!("a\n{}", "界".repeat(200)))
            .line()
            .unwrap_or_default(),
    );
    assert!(
        matches!(&hint, Some(Event::Hint(t)) if t.chars().count() == HINT && t.starts_with("a 界"))
    );
    assert_eq!(Event::Result(1, 8, "x".into(), "y".into()).line(), None);
    let long = Event::Heard(1, format!("a\nb{}", "x".repeat(900)))
        .line()
        .unwrap_or_default();
    assert!(long.len() < MAX && !long.contains('\n'));
    // Wide text is cut to its character limit, then to the line limit;
    // newlines and tabs become spaces so no field can split the line.
    let lines = [
        Event::Reply(1, "界".repeat(900)),
        Event::Result(
            1,
            2,
            format!("a\tb\n{}", "界".repeat(900)),
            "s\t".repeat(90),
        ),
        Event::Preview(1, "k\t".repeat(40), "界\n".repeat(900)),
    ]
    .map(|e| e.line().unwrap_or_default());
    for line in &lines {
        assert!(line.len() < MAX && !line.contains('\n'), "{line}");
    }
    match lines.each_ref().map(|l| Event::parse(l)) {
        [
            Some(Event::Reply(1, reply)),
            Some(Event::Result(1, 2, title, source)),
            Some(Event::Preview(1, kind, text)),
        ] => {
            assert!(reply.chars().count() <= REPLY && reply.starts_with('界'));
            assert!(title.starts_with("a b ") && source.chars().count() == SOURCE);
            assert!(kind.chars().count() == KIND && text.chars().count() <= PREVIEW);
        }
        other => panic!("{other:?}"),
    }
    for c in [
        Command::Press,
        Command::Cancel(2),
        Command::Send(2),
        Command::RememberSend(2),
        Command::RememberLocal(2),
        Command::Local(2),
        Command::Edit(2),
        Command::Open(2, 0),
        Command::Open(2, 7),
        Command::Lens,
        Command::Ask("what's on today?".into()),
    ] {
        assert_eq!(Command::parse(&c.line()), Some(c));
    }
    // Typed words are cut to her preview length and stay on one line.
    let long = Command::Ask(format!("a\nb{}", "x".repeat(400)));
    match Command::parse(&long.line()) {
        Some(Command::Ask(t)) => assert!(t.starts_with("a b") && t.chars().count() == PREVIEW),
        other => panic!("{other:?}"),
    }
    for junk in [
        "",
        "woke",
        "woke x",
        "down soon",
        "answer 1",
        "press",
        "rm -rf",
        "reply 1",
        "reply 1 ",
        "reply x hi",
        "result 1 8 src\ttitle",
        "result 1 0 src title",
        "result 1 0 \ttitle",
        "result 1 0 src\t",
        "result 1 0 a\tb\tc",
        "result 1 src\ttitle",
        "preview 1 web search",
        "preview 1 \ttext",
        "preview x k\tt",
        "hint",
        "hint ",
        "hint   ",
        "hints on",
    ] {
        assert!(Event::parse(junk).is_none(), "{junk}");
    }
    for junk in [
        "",
        "press now",
        "send",
        "send x",
        "woke 1",
        "rm -rf",
        "open 1",
        "open 1 8",
        "open x 1",
        "open 1 1 1",
        "lens now",
        "lens 1",
        "ask",
        "ask ",
        "ask   ",
    ] {
        assert!(Command::parse(junk).is_none(), "{junk}");
    }
}
#[test]
fn pipe_admits_only_the_expected_program() -> Result<()> {
    let me = std::env::current_exe().map_err(|_| windows::core::Error::from(E_FAIL))?;
    let name = name(&format!(".test{}", std::process::id()))?;
    let stop = event()?;
    let server = Listener::new(&name, &me);
    let (n2, me2) = (name.clone(), me.clone());
    let client = std::thread::spawn(move || -> Result<()> {
        std::thread::sleep(std::time::Duration::from_millis(100));
        // A wrong expected server is refused before any line is read.
        assert!(Conn::open(&n2, Path::new(r"C:\Windows\notepad.exe")).is_err());
        std::thread::sleep(std::time::Duration::from_millis(100));
        // The server is between callers for a moment: try again briefly.
        let mut c = Conn::open(&n2, &me2);
        for _ in 0..40 {
            if c.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
            c = Conn::open(&n2, &me2);
        }
        let c = c?;
        // A line longer than MAX is dropped whole; the next one still arrives.
        c.send(&[b"x".repeat(MAX + 88), b"\n".to_vec()].concat())?;
        c.write(&Command::Press.line())?;
        let stop = event()?;
        assert_eq!(c.read(raw(&stop))?.as_deref(), Some("woke 1"));
        Ok(())
    });
    // The refused client connected first (it is this same program) and
    // closed at once, so its read ends; the next caller is the real one.
    let mut conn = server.accept(raw(&stop))?.ok_or(E_FAIL)?;
    let mut got = conn.read(raw(&stop))?;
    if got.is_none() {
        // One instance at a time: the old connection goes before the next.
        drop(conn);
        conn = server.accept(raw(&stop))?.ok_or(E_FAIL)?;
        got = conn.read(raw(&stop))?;
    }
    assert_eq!(
        got.as_deref().and_then(Command::parse),
        Some(Command::Press)
    );
    conn.write(&Event::Woke(1).line().unwrap_or_default())?;
    client
        .join()
        .map_err(|_| windows::core::Error::from(E_FAIL))??;
    drop(conn);
    // A stop ends accept before it makes a new pipe.
    // SAFETY: our own event.
    unsafe { SetEvent(raw(&stop))? };
    assert!(server.accept(raw(&stop))?.is_none());
    Ok(())
}
