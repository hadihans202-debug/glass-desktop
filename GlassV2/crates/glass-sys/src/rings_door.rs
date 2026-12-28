//! The assistant door: any assistant program of this user may show its state on the island.
//!
//! It opens the pipe [`name`] and writes one line per change, `<state> <level> <words>`:
//! `listening 0.4 open the notes`, `thinking 0`, `idle 0`. States are the [`State`] names, the
//! level (0 to 1) moves the voice bars, and the words are one short line. Glass writes back one
//! word when the island is clicked: `send`, `local`, `edit` or `cancel`. Closing the pipe clears
//! the island. Only the newest line is held, in memory; nothing is stored or logged.
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        Storage::FileSystem::*,
        System::{IO::*, Pipes::*, Threading::*},
    },
    core::{HSTRING, Result},
};

/// The longest line, in bytes; a longer one is dropped. The words, in characters.
const MAX: usize = 512;
const WORDS: usize = 300;
/// Lines closer together than this are read as one (the newest counts), slower while the island
/// is out of sight.
const PACE_MS: u32 = 33;
const RESTING_MS: u32 = 250;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Listening,
    Thinking,
    Speaking,
    Answer,
    /// Asks before it sends something.
    Ask,
    /// Cannot help.
    Down,
}
const NAMES: [(&str, State); 7] = [
    ("idle", State::Idle),
    ("listening", State::Listening),
    ("thinking", State::Thinking),
    ("speaking", State::Speaking),
    ("answer", State::Answer),
    ("ask", State::Ask),
    ("down", State::Down),
];
#[derive(Clone, Debug, PartialEq)]
pub struct Say {
    pub state: State,
    pub level: f32,
    pub words: String,
}
impl Say {
    pub fn parse(line: &str) -> Option<Self> {
        let mut parts = line.splitn(3, ' ');
        let name = parts.next()?;
        let state = NAMES.iter().find(|n| n.0 == name)?.1;
        let level: f32 = parts.next()?.parse().ok()?;
        let words = parts.next().unwrap_or_default().trim();
        level.is_finite().then(|| Self {
            state,
            level: level.clamp(0., 1.),
            words: words
                .chars()
                .take(WORDS)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect(),
        })
    }
}
/// What the island shows for the assistant: its conversation's number and the newest line.
pub type Said = Option<(u64, Say)>;
/// The next thing to show. A new conversation gets a new number, so one the owner dismissed
/// stays away while a later one shows.
fn next(now: &Said, last: &mut u64, say: Say) -> Said {
    if say.state == State::Idle {
        return None;
    }
    let ended = now.as_ref().is_none_or(|(_, was)| {
        matches!(was.state, State::Answer | State::Down)
            && matches!(say.state, State::Listening | State::Thinking)
    });
    *last += u64::from(ended);
    Some((*last, say))
}

/// The other side, for a program of Glass's own that has something to show: connects, writes
/// one state (no words), and hands back the connection. The island shows it until that is
/// dropped. None, at once, when no door is free (no bar, the island off, another assistant).
pub fn say(state: State) -> Option<std::fs::File> {
    // A test never talks to the running Glass.
    if cfg!(test) {
        return None;
    }
    say_at(&name().ok()?, state)
}
fn say_at(door: &str, state: State) -> Option<std::fs::File> {
    use std::{io::Write, os::windows::fs::OpenOptionsExt};
    let word = NAMES.iter().find(|n| n.1 == state)?.0;
    let mut pipe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        // The other end may learn who we are, never act as us (ModePicker can run as admin).
        .security_qos_flags(SECURITY_IDENTIFICATION.0)
        .open(door)
        .ok()?;
    pipe.write_all(format!("{word} 0\n").as_bytes()).ok()?;
    Some(pipe)
}

/// This user's door.
pub fn name() -> Result<String> {
    // (The FRIDAY pipe's name ends in this user's SID.)
    let friday = crate::friday_link::name("")?;
    let sid = friday.rsplit('.').next().unwrap_or_default();
    Ok(format!(r"\\.\pipe\GlassV2.Assistant.{sid}"))
}

#[derive(Default)]
struct Shared {
    said: Said,
    news: bool,
    pipe: Option<Arc<OwnedHandle>>,
}
/// Glass's side. Its one thread sleeps in the pipe until a program connects or writes.
pub struct Door {
    shared: Arc<Mutex<Shared>>,
    resting: Arc<AtomicBool>,
    stop: Arc<OwnedHandle>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Door {
    pub fn open(name: String, wake: impl Fn() + Send + 'static) -> Result<Self> {
        let stop = Arc::new(event()?);
        let shared = Arc::new(Mutex::new(Shared::default()));
        let resting = Arc::new(AtomicBool::new(false));
        let (s, held, rest) = (stop.clone(), shared.clone(), resting.clone());
        let worker = crate::named("assistant-door", move || {
            // Numbers of its own: a door opened again must not repeat one the owner dismissed.
            static DOORS: AtomicU64 = AtomicU64::new(0);
            let mut last = DOORS.fetch_add(1, Ordering::Relaxed) << 32;
            // A shell that restarts meets the old one's door for a moment.
            // shortcut: closed for good after three refusals; the next bar start tries again.
            let mut refused = 0;
            while refused < 3 {
                match serve(&name, &s, &held, &rest, &mut last, &wake) {
                    Ok(true) => refused = 0,
                    Ok(false) => return,
                    Err(_) => refused += 1,
                }
                let mut left = false;
                if let Ok(mut h) = held.lock() {
                    h.pipe = None;
                    left = h.said.take().is_some();
                    h.news |= left;
                }
                if left {
                    wake()
                }
                if pause(&s, if refused > 0 { 2000 } else { 100 }) {
                    return;
                }
            }
        });
        Ok(Self {
            shared,
            resting,
            stop,
            worker: Some(worker),
        })
    }
    /// What to show now, when it changed since the last call.
    pub fn take(&self) -> Option<Said> {
        let mut held = self.shared.lock().ok()?;
        std::mem::take(&mut held.news).then(|| held.said.clone())
    }
    /// The island is out of sight (a game): lines are still read, slowly, and wake nobody.
    pub fn rest(&self, on: bool) {
        self.resting.store(on, Ordering::Release)
    }
    /// The click's word for the assistant; false when it is gone or does not read.
    pub fn answer(&self, word: &str) -> bool {
        let pipe = self.shared.lock().ok().and_then(|h| h.pipe.clone());
        pipe.is_some_and(|p| write(&p, format!("{word}\n").as_bytes()).is_ok())
    }
}
impl Drop for Door {
    fn drop(&mut self) {
        // SAFETY: wakes the worker's waits; it ends without touching the UI thread.
        unsafe {
            let _ = SetEvent(raw(&self.stop));
        }
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

fn raw(h: &OwnedHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}
fn event() -> Result<OwnedHandle> {
    // SAFETY: an unnamed manual-reset event owned by the caller.
    unsafe {
        Ok(OwnedHandle::from_raw_handle(
            CreateEventW(None, true, false, None)?.0,
        ))
    }
}
/// Waits `ms`; true when the door is to close.
fn pause(stop: &OwnedHandle, ms: u32) -> bool {
    // SAFETY: a wait on our own event.
    unsafe { WaitForSingleObject(raw(stop), ms) == WAIT_OBJECT_0 }
}
/// Runs one overlapped call to its end: the bytes moved, or None when `stop` came first or
/// `ms` ran out.
fn finish(
    pipe: &OwnedHandle,
    stop: Option<&OwnedHandle>,
    ms: u32,
    start: impl FnOnce(&mut OVERLAPPED) -> Result<()>,
) -> Result<Option<u32>> {
    let done = event()?;
    let mut ov = OVERLAPPED {
        hEvent: raw(&done),
        ..Default::default()
    };
    match start(&mut ov) {
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => return Ok(Some(0)),
        Err(e) if e.code() != ERROR_IO_PENDING.to_hresult() => return Err(e),
        _ => {}
    }
    let waits: Vec<HANDLE> = std::iter::once(ov.hEvent).chain(stop.map(raw)).collect();
    let mut n = 0;
    // SAFETY: `ov` (and the caller's buffer) outlive the call, which ends or is cancelled here.
    unsafe {
        if WaitForMultipleObjects(&waits, false, ms) != WAIT_OBJECT_0 {
            let _ = CancelIoEx(raw(pipe), Some(&ov));
            let _ = GetOverlappedResult(raw(pipe), &ov, &mut n, true);
            return Ok(None);
        }
        GetOverlappedResult(raw(pipe), &ov, &mut n, false)?;
    }
    Ok(Some(n))
}
fn write(pipe: &OwnedHandle, data: &[u8]) -> Result<()> {
    // SAFETY: `data` lives until `finish` returns. (A word always fits the pipe's buffer.)
    let sent = finish(pipe, None, 100, |ov| unsafe {
        WriteFile(raw(pipe), Some(data), None, Some(ov))
    })?;
    (sent == Some(data.len() as u32))
        .then_some(())
        .ok_or(E_FAIL.into())
}
/// Only this user can open the pipe, from this PC, and nobody can make it first in our name.
fn create(name: &str) -> Result<OwnedHandle> {
    let sid = name.rsplit('.').next().unwrap_or_default();
    let sddl = HSTRING::from(format!("D:P(A;;GA;;;{sid})"));
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the descriptor is freed with LocalFree once the pipe exists.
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
            &HSTRING::from(name),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            MAX as u32 * 8,
            MAX as u32 * 8,
            0,
            Some(&sa),
        );
        let failed = windows::core::Error::from_thread();
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        if pipe.is_invalid() {
            return Err(failed);
        }
        Ok(OwnedHandle::from_raw_handle(pipe.0))
    }
}
/// One assistant, from its connection to its end. False when the door is to close.
fn serve(
    name: &str,
    stop: &OwnedHandle,
    held: &Mutex<Shared>,
    resting: &AtomicBool,
    last: &mut u64,
    wake: &impl Fn(),
) -> Result<bool> {
    let pipe = Arc::new(create(name)?);
    // SAFETY: `finish` ends or cancels the call before `ov` goes.
    let came = finish(&pipe, Some(stop), INFINITE, |ov| unsafe {
        ConnectNamedPipe(raw(&pipe), Some(ov))
    });
    match came {
        Ok(None) => return Ok(false),
        // It left again at once.
        Err(_) => return Ok(true),
        Ok(_) => {}
    }
    if let Ok(mut h) = held.lock() {
        h.pipe = Some(pipe.clone());
    }
    let (mut pending, mut buf) = (Vec::new(), [0u8; MAX * 8]);
    loop {
        // SAFETY: `buf` lives until `finish` returns.
        let read = finish(&pipe, Some(stop), INFINITE, |ov| unsafe {
            ReadFile(raw(&pipe), Some(&mut buf), None, Some(ov))
        });
        let n = match read {
            Ok(None) => return Ok(false),
            Err(_) | Ok(Some(0)) => return Ok(true),
            Ok(Some(n)) => n as usize,
        };
        pending.extend_from_slice(&buf[..n]);
        let mut news = false;
        for say in lines(&mut pending) {
            if let Ok(mut h) = held.lock() {
                let said = next(&h.said, last, say);
                if said != h.said {
                    (h.said, h.news, news) = (said, true, true);
                }
            }
        }
        let quiet = resting.load(Ordering::Acquire) || crate::screen::off();
        if news && !quiet {
            wake()
        }
        if pause(stop, if quiet { RESTING_MS } else { PACE_MS }) {
            return Ok(false);
        }
    }
}
/// Takes the whole lines out of `pending`. A line that says nothing known, or is longer than
/// MAX, is dropped.
fn lines(pending: &mut Vec<u8>) -> Vec<Say> {
    let end = pending
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |i| i + 1);
    let whole: Vec<u8> = pending.drain(..end).collect();
    if pending.len() > MAX {
        // Keep it too long, so its end is dropped with it.
        pending.truncate(MAX + 1);
    }
    whole
        .split(|b| *b == b'\n')
        .filter(|l| l.len() <= MAX)
        .filter_map(|l| Say::parse(String::from_utf8_lossy(l).trim_end_matches('\r')))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        time::{Duration, Instant},
    };
    fn say(state: State, level: f32, words: &str) -> Say {
        Say {
            state,
            level,
            words: words.into(),
        }
    }
    #[test]
    fn a_line_is_a_state_a_level_and_words() {
        assert_eq!(
            Say::parse("listening 0.4 open the notes"),
            Some(say(State::Listening, 0.4, "open the notes"))
        );
        assert_eq!(Say::parse("idle 0"), Some(say(State::Idle, 0., "")));
        assert_eq!(Say::parse("speaking 7"), Some(say(State::Speaking, 1., "")));
        let long = Say::parse(&format!("answer 0 a\t{}", "x".repeat(900)));
        assert!(
            long.is_some_and(|s| s.words.chars().count() == WORDS && s.words.starts_with("a x"))
        );
        for junk in [
            "",
            "listening",
            "listening x",
            "ask NaN hi",
            "dance 0.5",
            "Listening 0",
        ] {
            assert_eq!(Say::parse(junk), None, "{junk}");
        }
    }
    #[test]
    fn only_whole_short_lines_count() {
        let mut pending = b"thinking 0\nspeak".to_vec();
        assert_eq!(lines(&mut pending), [say(State::Thinking, 0., "")]);
        pending.extend(b"ing 0.5\n");
        assert_eq!(lines(&mut pending), [say(State::Speaking, 0.5, "")]);
        // An endless line is held no further than MAX, and its end is not a line of its own.
        for _ in 0..4 {
            pending.extend(vec![b'x'; MAX]);
            assert!(lines(&mut pending).is_empty() && pending.len() <= MAX + 1);
        }
        pending.extend(b"answer 0 no\ndown 0\n");
        assert_eq!(lines(&mut pending), [say(State::Down, 0., "")]);
    }
    #[test]
    fn a_new_conversation_gets_a_new_number() {
        let mut last = 0;
        let mut now = None;
        let mut step = |state| {
            now = next(&now, &mut last, say(state, 0., ""));
            now.as_ref().map(|n| n.0)
        };
        use State::*;
        for (state, number) in [
            (Listening, Some(1)),
            (Thinking, Some(1)),
            (Listening, Some(1)),
            (Answer, Some(1)),
            (Listening, Some(2)),
            (Idle, None),
            (Speaking, Some(3)),
        ] {
            assert_eq!(step(state), number, "{state:?}");
        }
    }
    #[test]
    fn our_own_side_says_a_state_and_drops_it() -> Result<()> {
        let name = name()?.replace("Assistant", &format!("SayTest{}", std::process::id()));
        assert!(say_at(&name, State::Thinking).is_none(), "no door: at once");
        let door = Door::open(name.clone(), || {})?;
        let pipe = soon(|| say_at(&name, State::Thinking)).expect("the door is open");
        let said = soon(|| door.take()).flatten().map(|s| s.1);
        assert_eq!(said, Some(say(State::Thinking, 0., "")));
        drop(pipe);
        assert_eq!(soon(|| door.take()), Some(None));
        Ok(())
    }
    /// Until something is there or two seconds are gone.
    fn soon<T>(mut f: impl FnMut() -> Option<T>) -> Option<T> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            if let Some(v) = f() {
                return Some(v);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
    #[test]
    fn a_program_shows_its_state_gets_the_click_and_is_forgotten_when_it_goes() -> Result<()> {
        let name = name()?.replace("Assistant", &format!("AssistantTest{}", std::process::id()));
        let woken = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let count = woken.clone();
        let door = Door::open(name.clone(), move || {
            count.fetch_add(1, Ordering::AcqRel);
        })?;
        assert!(
            door.take().is_none() && !door.answer("send"),
            "nobody there"
        );
        for round in 1..=2 {
            let mut pipe = soon(|| {
                std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&name)
                    .ok()
            })
            .expect("the door is open");
            pipe.write_all(b"ask 0.5 one line\n").expect("written");
            let said = soon(|| door.take()).flatten();
            let number = said.as_ref().map(|s| s.0 & 0xffff_ffff);
            assert_eq!(number, Some(round));
            let round = said.as_ref().map_or(0, |s| s.0);
            assert_eq!(said, Some((round, say(State::Ask, 0.5, "one line"))));
            // The same line again is no news.
            pipe.write_all(b"ask 0.5 one line\n").expect("written");
            std::thread::sleep(Duration::from_millis(80));
            assert!(door.take().is_none());
            assert!(door.answer("send"));
            let mut word = [0; 5];
            pipe.read_exact(&mut word).expect("answered");
            assert_eq!(&word, b"send\n");
            // Out of sight: kept for later, nobody woken.
            door.rest(true);
            let before = woken.load(Ordering::Acquire);
            pipe.write_all(b"speaking 0.9 hello\n").expect("written");
            assert_eq!(
                soon(|| door.take()),
                Some(Some((round, say(State::Speaking, 0.9, "hello"))))
            );
            assert_eq!(woken.load(Ordering::Acquire), before);
            door.rest(false);
            drop(pipe);
            assert_eq!(soon(|| door.take()), Some(None), "it went away");
        }
        // The island switched off and on: the new door's numbers are all above the old ones.
        drop(door);
        let door = Door::open(name.clone(), || {})?;
        let mut pipe = soon(|| {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&name)
                .ok()
        })
        .expect("the door is open again");
        pipe.write_all(b"listening 0\n").expect("written");
        let number = soon(|| door.take()).flatten().map(|s| s.0);
        assert!(
            number.is_some_and(|n| n > u64::from(u32::MAX)),
            "{number:?}"
        );
        Ok(())
    }
}
