//! The door for AI helpers that work in a terminal or an app: each tells the island whether it
//! works, needs the owner or is done.
//!
//! Per change the helper's hook opens the pipe `\\.\pipe\GlassV2.AiHelper.<this user's SID>`,
//! writes one line, `<state> <label>`, and closes it. States: `working`, `needs_you`, `done`,
//! `gone`. The label is optional: a folder's name, 40 characters at most, never shown in
//! Presenter mode. The newest line wins. Only that one is held, in memory; nothing is stored or
//! logged, and nothing is ever sent back.
//!
//! The command of a hook, for "started", "needs input" and "finished". They hold no `$`, so
//! they mean the same in PowerShell, cmd and bash. (In a JSON file every `"` is written `\"`.)
//!
//! ```text
//! powershell -NoProfile -Command "try{sv p (New-Object IO.Pipes.NamedPipeClientStream '.',('GlassV2.AiHelper.'+[Security.Principal.WindowsIdentity]::GetCurrent().User.Value),'Out');(gv p -ValueOnly).Connect(300);sv w (New-Object IO.StreamWriter (gv p -ValueOnly));(gv w -ValueOnly).WriteLine('working '+(Split-Path -Leaf (Get-Location)));(gv w -ValueOnly).Flush();(gv p -ValueOnly).WaitForPipeDrain()}catch{};exit 0"
//! powershell -NoProfile -Command "try{sv p (New-Object IO.Pipes.NamedPipeClientStream '.',('GlassV2.AiHelper.'+[Security.Principal.WindowsIdentity]::GetCurrent().User.Value),'Out');(gv p -ValueOnly).Connect(300);sv w (New-Object IO.StreamWriter (gv p -ValueOnly));(gv w -ValueOnly).WriteLine('needs_you '+(Split-Path -Leaf (Get-Location)));(gv w -ValueOnly).Flush();(gv p -ValueOnly).WaitForPipeDrain()}catch{};exit 0"
//! powershell -NoProfile -Command "try{sv p (New-Object IO.Pipes.NamedPipeClientStream '.',('GlassV2.AiHelper.'+[Security.Principal.WindowsIdentity]::GetCurrent().User.Value),'Out');(gv p -ValueOnly).Connect(300);sv w (New-Object IO.StreamWriter (gv p -ValueOnly));(gv w -ValueOnly).WriteLine('done '+(Split-Path -Leaf (Get-Location)));(gv w -ValueOnly).Flush();(gv p -ValueOnly).WaitForPipeDrain()}catch{};exit 0"
//! ```
use std::{
    collections::HashMap,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        Storage::FileSystem::*,
        System::{Diagnostics::ToolHelp::*, IO::CancelSynchronousIo, Pipes::*, Threading::*},
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, HSTRING, Result},
};

/// The longest line, in bytes; a longer one is dropped. The label, in characters.
const MAX: usize = 512;
const LABEL: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Working,
    NeedsYou,
    Done,
    Gone,
}
const NAMES: [(&str, State); 4] = [
    ("working", State::Working),
    ("needs_you", State::NeedsYou),
    ("done", State::Done),
    ("gone", State::Gone),
];
/// The helper's window, with its process: a handle Windows gave to another one is not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    hwnd: isize,
    pid: u32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Say {
    pub state: State,
    pub label: String,
    pub window: Option<Window>,
}
impl Say {
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim_end();
        let (name, label) = line.split_once(' ').unwrap_or((line, ""));
        let state = NAMES.iter().find(|n| n.0 == name)?.1;
        let plain = |c: char| if c.is_control() { ' ' } else { c };
        let label: String = label.trim().chars().take(LABEL).map(plain).collect();
        Some(Self {
            state,
            label: label.trim_end().into(),
            window: None,
        })
    }
}
/// The last whole line that says something known.
fn newest(bytes: &[u8]) -> Option<Say> {
    let end = bytes.iter().rposition(|b| *b == b'\n')?;
    bytes[..end]
        .rsplit(|b| *b == b'\n')
        .filter(|l| l.len() <= MAX)
        .find_map(|l| Say::parse(&String::from_utf8_lossy(l)))
}

/// This user's door.
pub fn name() -> Result<String> {
    // (The FRIDAY pipe's name ends in this user's SID.)
    let friday = crate::friday_link::name("")?;
    let sid = friday.rsplit('.').next().unwrap_or_default();
    Ok(format!(r"\\.\pipe\GlassV2.AiHelper.{sid}"))
}
/// Glass's side. Its one thread sleeps in the pipe until a helper connects.
pub struct Door {
    said: Arc<Mutex<Option<Say>>>,
    stop: Arc<AtomicBool>,
    resting: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Door {
    pub fn open(name: String, wake: impl Fn() + Send + 'static) -> Self {
        let said = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let resting = Arc::new(AtomicBool::new(false));
        let (held, over, rests) = (said.clone(), stop.clone(), resting.clone());
        let wake = move || {
            if !rests.load(Ordering::Acquire) {
                wake()
            }
        };
        let worker = crate::named("ai-door", move || {
            // A shell that restarts meets the old one's door for a moment.
            // shortcut: closed for good after three refusals; the next bar start tries again.
            for _ in 0..3 {
                let _ = serve(&name, &held, &over, &wake);
                if over.load(Ordering::Acquire) {
                    return;
                }
                std::thread::park_timeout(Duration::from_secs(2));
            }
        });
        Self {
            said,
            stop,
            resting,
            worker: Some(worker),
        }
    }
    /// Behind a game or a dark screen a line is kept, and wakes nobody.
    pub fn rest(&self, on: bool) {
        self.resting.store(on, Ordering::Release);
    }
    /// The newest line, once.
    pub fn take(&self) -> Option<Say> {
        self.said.lock().ok()?.take()
    }
}
impl Drop for Door {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let Some(w) = self.worker.take() else {
            return;
        };
        w.thread().unpark();
        // Again until it ends: it may be just before the wait that this cancels.
        while !w.is_finished() {
            // SAFETY: our own thread's live handle; only its wait in the pipe is cancelled.
            unsafe {
                let _ = CancelSynchronousIo(HANDLE(w.as_raw_handle()));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = w.join();
    }
}

pub(crate) fn raw(h: &OwnedHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}
/// Only this user can open the pipe, from this PC, and nobody can make it first in our name.
pub(crate) fn create(
    name: &str,
    access: FILE_FLAGS_AND_ATTRIBUTES,
    [out, into]: [u32; 2],
) -> Result<OwnedHandle> {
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
            access | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            out,
            into,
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
/// One helper after the other, until the door closes.
fn serve(name: &str, held: &Mutex<Option<Say>>, stop: &AtomicBool, wake: &impl Fn()) -> Result<()> {
    let pipe = create(name, PIPE_ACCESS_INBOUND, [0, MAX as u32 * 4])?;
    while !stop.load(Ordering::Acquire) {
        // SAFETY: our own pipe, on the one thread that uses it.
        if let Err(e) = unsafe { ConnectNamedPipe(raw(&pipe), None) }
            // It came, or came and left, before the wait: its line is there.
            && ![ERROR_PIPE_CONNECTED, ERROR_NO_DATA].map(|c| c.to_hresult()).contains(&e.code())
        {
            return Err(e);
        }
        // Its window first: until its line is read, the helper waits for us and is still there.
        let window = caller(&pipe);
        let said = newest(&read(&pipe, stop));
        // SAFETY: as above; the next helper can come.
        unsafe { DisconnectNamedPipe(raw(&pipe))? };
        if let Some(mut say) = said {
            say.window = window;
            if let Ok(mut h) = held.lock() {
                *h = Some(say);
            }
            wake();
        }
    }
    Ok(())
}
/// What the helper wrote. One that hangs is let go after a second, so the next one gets in.
fn read(pipe: &OwnedHandle, stop: &AtomicBool) -> Vec<u8> {
    let (mut out, mut buf) = (Vec::new(), [0; MAX]);
    for _ in 0..100 {
        let (mut there, mut n) = (0, 0);
        // SAFETY: our own pipe; both outputs and the buffer live through the calls, and the read
        // does not wait: something is there.
        unsafe {
            if PeekNamedPipe(raw(pipe), None, 0, None, Some(&mut there), None).is_err() {
                break;
            }
            if there > 0 && ReadFile(raw(pipe), Some(&mut buf), Some(&mut n), None).is_err() {
                break;
            }
        }
        out.extend_from_slice(&buf[..n as usize]);
        if out.ends_with(b"\n") || out.len() > MAX * 4 || stop.load(Ordering::Acquire) {
            break;
        }
        if n == 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    out
}

/// The window the helper at the pipe works in: its own, or that of the nearest process above it
/// that has one.
fn caller(pipe: &OwnedHandle) -> Option<Window> {
    let mut pid = 0;
    // SAFETY: our connected pipe and a writable output.
    unsafe { GetNamedPipeClientProcessId(raw(pipe), &mut pid).ok()? };
    let mut shell = 0;
    // SAFETY: a read of the desktop's window.
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut shell)) };
    let chain = chain(pid, &[shell, std::process::id()], &parents(), started);
    window_of(&chain)
}
pub(crate) fn parents() -> HashMap<u32, u32> {
    let mut all = HashMap::new();
    // SAFETY: an owned snapshot, closed when dropped; the entry carries its size.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return all;
        };
        let snap = OwnedHandle::from_raw_handle(snap.0);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(raw(&snap), &mut entry);
        while more.is_ok() {
            all.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            more = Process32NextW(raw(&snap), &mut entry);
        }
    }
    all
}
pub(crate) fn started(pid: u32) -> Option<u64> {
    let (mut born, mut a, mut b, mut c) = Default::default();
    // SAFETY: an owned query-only handle and writable outputs.
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let p = OwnedHandle::from_raw_handle(p.0);
        GetProcessTimes(raw(&p), &mut born, &mut a, &mut b, &mut c).ok()?;
    }
    Some(u64::from(born.dwHighDateTime) << 32 | u64::from(born.dwLowDateTime))
}
/// `pid` and the processes above it, up to one of `end` (the desktop, Glass). A parent that began
/// later is another program with the number of one that is gone.
pub(crate) fn chain(
    pid: u32,
    end: &[u32],
    parents: &HashMap<u32, u32>,
    started: impl Fn(u32) -> Option<u64>,
) -> Vec<u32> {
    let mut out = vec![];
    let (mut at, mut born) = (pid, u64::MAX);
    while at != 0 && out.len() < 16 && !end.contains(&at) {
        match started(at) {
            Some(t) if t <= born => born = t,
            _ => break,
        }
        out.push(at);
        at = parents.get(&at).copied().unwrap_or(0);
    }
    out
}
fn window_of(chain: &[u32]) -> Option<Window> {
    unsafe extern "system" fn each(h: HWND, to: LPARAM) -> BOOL {
        // SAFETY: `to` is the vector below, alive through the enumeration.
        unsafe { (*(to.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    let mut all: Vec<HWND> = vec![];
    // SAFETY: synchronous; the callback only writes to `all`. Then reads of borrowed handles.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut all as isize));
        let pid = |h| {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            pid
        };
        let all: Vec<(u32, HWND)> = all.into_iter().map(|h| (pid(h), h)).collect();
        chain.iter().find_map(|p| {
            all.iter().filter(|w| w.0 == *p).find_map(|&(_, h)| {
                // A console program in Windows Terminal has a hidden window that the terminal's
                // own one owns.
                let top = GetAncestor(h, GA_ROOTOWNER);
                let mut r = RECT::default();
                let _ = GetWindowRect(top, &mut r);
                let tool = GetWindowLongPtrW(top, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
                let shown = IsWindowVisible(top).as_bool()
                    && !tool
                    && (IsIconic(top).as_bool() || r.right > r.left && r.bottom > r.top);
                shown.then(|| Window {
                    hwnd: top.0 as isize,
                    pid: pid(top),
                })
            })
        })
    }
}
/// Brings the helper's window forward: only on the owner's click on the island.
pub fn bring(w: Window) -> bool {
    crate::desktop::bring(w.hwnd, w.pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::windows::process::CommandExt, process::Command, time::Instant};

    fn say(state: State, label: &str) -> Say {
        Say {
            state,
            label: label.into(),
            window: None,
        }
    }
    #[test]
    fn a_line_is_a_state_and_a_short_label() {
        for (line, state, label) in [
            ("working", State::Working, ""),
            ("working my project \r", State::Working, "my project"),
            ("needs_you a\tb", State::NeedsYou, "a b"),
            ("done  x", State::Done, "x"),
            ("gone", State::Gone, ""),
        ] {
            assert_eq!(Say::parse(line), Some(say(state, label)), "{line:?}");
        }
        let long = Say::parse(&format!("done {}", "é".repeat(300)));
        assert_eq!(long.map(|s| s.label.chars().count()), Some(LABEL));
        for junk in ["", " ", "Working x", "worked", "working\tx", "\u{0}", "{}"] {
            assert_eq!(Say::parse(junk), None, "{junk:?}");
        }
    }
    #[test]
    fn the_newest_whole_line_counts() {
        assert_eq!(newest(b"working a\ndone b\n"), Some(say(State::Done, "b")));
        assert_eq!(newest(b"working a\njunk\n"), Some(say(State::Working, "a")));
        assert_eq!(newest(b"working a\ndone b"), Some(say(State::Working, "a")));
        assert_eq!(newest(b"done"), None);
        let mut long = b"done ".to_vec();
        long.extend([b'x'; MAX]);
        long.push(b'\n');
        assert_eq!(newest(&long), None, "too long");
        assert_eq!(
            newest(b"done \xff\xfe\n").map(|s| s.state),
            Some(State::Done)
        );
    }
    #[test]
    fn the_way_up_stops_at_the_desktop_and_at_a_reused_number() {
        // 5 -> 4 -> 3 -> 2 (the desktop) -> 1
        let up = HashMap::from([(5, 4), (4, 3), (3, 2), (2, 1), (9, 9)]);
        let age = |p: u32| Some(u64::from(p));
        assert_eq!(chain(5, &[2], &up, age), [5, 4, 3]);
        assert!(chain(5, &[5], &up, age).is_empty());
        // 3 began after 4: not its parent any more.
        let reused = |p: u32| Some(if p == 3 { 100 } else { u64::from(p) });
        assert_eq!(chain(5, &[2], &up, reused), [5, 4]);
        assert_eq!(chain(5, &[2], &up, |p| (p != 4).then_some(1)), [5]);
        assert_eq!(chain(9, &[2], &up, age).len(), 16, "a circle ends");
    }
    #[test]
    fn a_window_that_changed_hands_is_not_brought_forward() {
        assert!(!bring(Window { hwnd: 0, pid: 0 }));
        assert_eq!(window_of(&[]), None);
        // The one way forward, shared with pinned pieces.
        let source = include_str!("desktop.rs");
        let bring = &source[source.find("pub fn bring").expect("bring")..];
        let check = bring.find("pid != owner").expect("the check");
        assert!(check < bring.find("SetForegroundWindow").expect("the act"));
    }
    fn soon<T>(ms: u64, mut f: impl FnMut() -> Option<T>) -> Option<T> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            if let Some(v) = f() {
                return Some(v);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
    #[test]
    fn helpers_come_one_after_the_other_and_the_door_closes() -> Result<()> {
        let test = format!("AiHelperTest{}", std::process::id());
        let name = name()?.replace("AiHelper", &test);
        let woken = Arc::new(AtomicBool::new(false));
        let w = woken.clone();
        let door = Door::open(name.clone(), move || w.store(true, Ordering::Release));
        let call = |text: &[u8]| {
            let open = || std::fs::OpenOptions::new().write(true).open(&name).ok();
            let mut pipe = soon(3000, open).expect("the door is open");
            pipe.write_all(text).expect("written");
        };
        for (text, state) in [("working a\n", State::Working), ("done a\n", State::Done)] {
            call(text.as_bytes());
            let said = soon(3000, || door.take()).expect("heard");
            assert_eq!((said.state, said.label.as_str()), (state, "a"));
            // (Written by this process itself: Glass is never its own helper.)
            assert_eq!(said.window, None);
            assert!(woken.swap(false, Ordering::AcqRel));
            assert_eq!(door.take(), None, "said once");
        }
        call(b"nonsense\n");
        std::thread::sleep(Duration::from_millis(100));
        assert!(door.take().is_none() && !woken.load(Ordering::Acquire));
        // Behind a game it wakes nobody, and is there afterwards.
        door.rest(true);
        call(b"done b\n");
        std::thread::sleep(Duration::from_millis(100));
        assert!(!woken.load(Ordering::Acquire));
        assert_eq!(door.take().map(|s| s.state), Some(State::Done));
        door.rest(false);
        // One that hangs does not keep the next one out for long.
        let open = || std::fs::OpenOptions::new().write(true).open(&name).ok();
        let hangs = soon(3000, open).expect("open");
        call(b"needs_you\n");
        let said = soon(3000, || door.take()).map(|s| s.state);
        assert_eq!(said, Some(State::NeedsYou));
        drop(hangs);
        let start = Instant::now();
        drop(door);
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(std::fs::OpenOptions::new().write(true).open(&name).is_err());
        Ok(())
    }
    /// The three commands as this file's head gives them, run against a door of the test's own.
    #[test]
    fn the_hook_commands_say_their_states() -> Result<()> {
        let test = format!("AiHelperHook{}", std::process::id());
        let door = Door::open(name()?.replace("AiHelper", &test), || {});
        let source = include_str!("ai_door.rs");
        let hooks: Vec<_> = (source.lines())
            .filter_map(|l| l.strip_prefix("//! powershell "))
            .collect();
        let states = [State::Working, State::NeedsYou, State::Done];
        assert_eq!(hooks.len(), states.len());
        let here = std::env::current_dir().expect("folder");
        let folder = here.file_name().expect("name").to_string_lossy();
        for (hook, state) in hooks.into_iter().zip(states) {
            assert!(
                !hook.contains(['$', '`', '!', '%']),
                "one line for every shell"
            );
            // (300 ms is for a helper that must not wait; a busy test PC gets longer.)
            let args = hook.replace("AiHelper", &test).replace("(300)", "(9000)");
            let mut child = Command::new("powershell")
                .raw_arg(&args)
                .creation_flags(CREATE_NO_WINDOW.0)
                .spawn()
                .expect("PowerShell");
            let said = soon(20_000, || door.take());
            assert!(child.wait().is_ok_and(|s| s.success()));
            let said = said.expect("heard");
            assert_eq!((said.state, &*said.label), (state, &*folder));
        }
        Ok(())
    }
}
