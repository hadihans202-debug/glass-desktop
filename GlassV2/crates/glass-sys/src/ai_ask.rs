//! Allow or Deny, from the island, for a command an AI helper asks about.
//!
//! The helper's `PermissionRequest` hook runs `GlassV2.exe --ai-ask` ([`client`]): it reads the
//! request on stdin, hands it to the running Glass over `\\.\pipe\GlassV2.AiAsk.<this user's
//! SID>` and prints the owner's answer. No Glass, no card, no click in time, a game, anything
//! unclear: it prints nothing and the helper's own prompt stays in charge. Nothing here ever
//! allows by itself. A command is held in memory only, never stored or logged.
//!
//! Only `Bash` and `PowerShell` requests whose every input is known and whose command can be
//! shown whole get a card. Glass never writes a helper's settings. The lines for Claude Code, in
//! its `settings.json` under `hooks`, with the installed `GlassV2.exe`'s path:
//!
//! ```text
//! "PermissionRequest":[{"matcher":"Bash|PowerShell","hooks":[{"type":"command","command":"\"<path>\\GlassV2.exe\" --ai-ask","timeout":70}]}]
//! ```
use crate::{
    ai_door::{self, raw},
    energy::helper,
};
use std::{
    io::{BufRead as _, Read as _, Write as _},
    os::windows::{
        fs::OpenOptionsExt as _,
        io::{AsRawHandle as _, OwnedHandle},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    Storage::FileSystem::*,
    System::{IO::CancelSynchronousIo, Pipes::*},
};
use windows::core::Result;

/// The longest request read, in bytes.
const MAX_IN: usize = 64 * 1024;
/// What a card can show whole. (It also counts its drawn lines.)
const MAX_TEXT: usize = 1200;
const MAX_LINES: usize = 14;
/// A card waits this long, and the hook's own process a little longer.
const LIMIT: Duration = Duration::from_secs(60);
const WATCHDOG: Duration = Duration::from_secs(65);
const ALLOW: &str = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#;
const DENY: &str = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"deny","message":"Denied on the island"}}}"#;

/// A request the card can show whole. No `Debug` print of it belongs in a log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub tool: String,
    /// The whole command; new lines and tabs are the only control characters.
    pub text: String,
    /// The folder's own name.
    pub folder: String,
    /// The program that asks ("Claude Code").
    pub from: String,
    /// What to look twice at.
    pub risks: Vec<&'static str>,
}

/// Printable ASCII, tab and new line (CR only before LF): nothing that can hide or reorder.
fn plain(text: &str) -> bool {
    text.replace("\r\n", "\n")
        .chars()
        .all(|c| c == '\t' || c == '\n' || (' '..='~').contains(&c))
}
fn risks(command: &str, background: bool) -> Vec<&'static str> {
    let lower = command.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| c.is_whitespace() || ";|&()'\"".contains(c))
        .collect();
    let any = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let has = |list: &[&str]| list.iter().any(|p| lower.contains(p));
    [
        (
            "Deletes files",
            any(&["rm", "rmdir", "del", "erase", "rd", "ri", "remove-item"]) || has(&["-delete"]),
        ),
        (
            "Uses the network",
            any(&[
                "curl",
                "wget",
                "iwr",
                "irm",
                "ssh",
                "scp",
                "invoke-webrequest",
                "invoke-restmethod",
            ]),
        ),
        (
            "Changes git history",
            has(&["git push", "git reset --hard", "git clean", "git rebase"]),
        ),
        (
            "Asks for admin rights",
            any(&["sudo", "gsudo", "runas"]) || has(&["-verb runas"]),
        ),
        ("Keeps running in the background", background),
    ]
    .into_iter()
    .filter_map(|(word, on)| on.then_some(word))
    .collect()
}
/// The hook's request, if a card can show all of it. `from` is left empty.
fn askable(request: &serde_json::Value) -> Option<Ask> {
    if request["hook_event_name"] != "PermissionRequest" {
        return None;
    }
    let tool = request["tool_name"].as_str()?;
    if !["Bash", "PowerShell"].contains(&tool) {
        return None;
    }
    let input = request["tool_input"].as_object()?;
    // A key this does not know (such as one that turns the sandbox off) is not hidden from him:
    // there is no card at all.
    let known = ["command", "description", "timeout", "run_in_background"];
    if !input.keys().all(|k| known.contains(&k.as_str())) {
        return None;
    }
    let command = input.get("command")?.as_str()?;
    let cwd = request["cwd"].as_str()?;
    let folder = cwd
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()?;
    let text = command.replace("\r\n", "\n");
    let whole = !command.trim().is_empty()
        && plain(command)
        && plain(cwd)
        && text.len() <= MAX_TEXT
        && text.trim_end_matches('\n').split('\n').count() <= MAX_LINES
        && !folder.is_empty()
        && folder.len() <= 100;
    let background = input
        .get("run_in_background")
        .is_some_and(|v| v != &serde_json::Value::Bool(false));
    whole.then(|| Ask {
        tool: tool.into(),
        risks: risks(&text, background),
        folder: folder.into(),
        from: String::new(),
        text,
    })
}
fn parse(bytes: &[u8]) -> Option<(serde_json::Value, Ask)> {
    let request = serde_json::from_slice(bytes).ok()?;
    let ask = askable(&request)?;
    Some((request, ask))
}

fn pipe_name() -> Result<String> {
    Ok(ai_door::name()?.replace("AiHelper", "AiAsk"))
}
/// The whole `GlassV2.exe --ai-ask` program. Always 0: an error leaves the helper's prompt.
pub fn client() -> i32 {
    std::thread::spawn(|| {
        std::thread::sleep(WATCHDOG);
        std::process::exit(0);
    });
    let mut input = Vec::new();
    let read = std::io::stdin()
        .take(MAX_IN as u64 + 1)
        .read_to_end(&mut input);
    if read.is_ok()
        && let (Ok(pipe), Ok(server)) = (pipe_name(), std::env::current_exe())
        && let Some(say) = ask(&pipe, &server, &input)
    {
        let _ = writeln!(std::io::stdout(), "{say}");
    }
    0
}
/// The other end of the pipe is `exe`, run by this user.
fn is_ours(pid: u32, exe: &Path) -> bool {
    helper::image_of(pid)
        .zip(helper::real(exe))
        .is_some_and(|(a, b)| helper::same(&a, &b))
        && helper::user_of_pid(pid).is_some_and(|u| helper::token().is_some_and(|t| t.0 == u))
}
/// What the hook prints for `input`, after asking the Glass that runs as `server`.
fn ask(name: &str, server: &Path, input: &[u8]) -> Option<&'static str> {
    if input.len() > MAX_IN {
        return None;
    }
    // Compact JSON has no new line: one line carries it.
    let line = parse(input)?.0.to_string();
    // Busy (another card is open) fails at once. Identification only: the other end cannot act
    // as us.
    let mut pipe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .security_qos_flags((SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION).0)
        .open(name)
        .ok()?;
    let mut pid = 0;
    // SAFETY: our own open pipe; writes one u32.
    unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut pid).ok()? };
    if !is_ours(pid, server) {
        return None;
    }
    writeln!(pipe, "{line}").ok()?;
    let mut answer = String::new();
    std::io::BufReader::new(pipe.take(16))
        .read_line(&mut answer)
        .ok()?;
    match answer.as_str() {
        "allow\n" => Some(ALLOW),
        "deny\n" => Some(DENY),
        _ => None,
    }
}

/// The helper above the hook's process: Claude Code or Codex, else a Node.js program (how npm
/// installs run). Anything else is not a helper's hook.
fn helper_of(names: &[String]) -> Option<&'static str> {
    let has = |exe: &str| names.iter().any(|n| n.eq_ignore_ascii_case(exe));
    [
        ("claude.exe", "Claude Code"),
        ("codex.exe", "Codex"),
        ("node.exe", "A Node.js helper"),
    ]
    .into_iter()
    .find_map(|(exe, name)| has(exe).then_some(name))
}
fn asker(pid: u32) -> Option<&'static str> {
    let above = ai_door::chain(
        pid,
        &[std::process::id()],
        &ai_door::parents(),
        ai_door::started,
    );
    let names: Vec<String> = (above.iter().skip(1))
        .filter_map(|p| {
            helper::image_of(*p)?
                .file_name()?
                .to_str()
                .map(str::to_owned)
        })
        .collect();
    helper_of(&names)
}

#[derive(Default)]
struct Now {
    /// Not yet taken by [`Server::next`].
    ask: Option<Ask>,
    /// A request waits for its answer.
    waiting: bool,
    /// Counts requests; `taken` is the one [`Server::next`] gave out last, so that a click on
    /// an old card can never answer a newer request.
    number: u64,
    taken: u64,
    answer: Option<Option<bool>>,
}
#[derive(Default)]
struct Shared {
    now: Mutex<Now>,
    stop: AtomicBool,
    resting: AtomicBool,
}
impl Shared {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn closed(&self) -> bool {
        self.stop.load(Ordering::Acquire) || self.resting.load(Ordering::Acquire)
    }
}
/// What the serving thread was started with.
struct Door {
    client: PathBuf,
    asker: fn(u32) -> Option<&'static str>,
    limit: Duration,
    wake: Box<dyn Fn() + Send>,
}
/// Glass's side: one request at a time, a second one finds the pipe busy. Its one thread sleeps
/// in the pipe until a hook connects, and looks every 100 ms only while a card is open.
pub struct Server {
    shared: Arc<Shared>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Server {
    /// `wake` runs when a request arrived, and when one stopped waiting.
    pub fn start(wake: impl Fn() + Send + 'static) -> Result<Self> {
        let door = Door {
            client: std::env::current_exe()?,
            asker,
            limit: LIMIT,
            wake: Box::new(wake),
        };
        Self::at(&pipe_name()?, door)
    }
    fn at(name: &str, door: Door) -> Result<Self> {
        let pipe = ai_door::create(name, PIPE_ACCESS_DUPLEX, [64, MAX_IN as u32])?;
        let shared = Arc::new(Shared::default());
        let held = shared.clone();
        let worker = crate::named("ai-ask", move || serve(&pipe, &held, &door));
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }
    /// The request to show, once. Showing it replaces any older card.
    pub fn next(&self) -> Option<Ask> {
        let mut now = self.shared.now();
        let ask = now.ask.take()?;
        now.taken = now.number;
        Some(ask)
    }
    /// The request [`next`](Self::next) gave out no longer waits (answered in the helper,
    /// timed out, or Glass rests): its card leaves.
    pub fn gone(&self) -> bool {
        let now = self.shared.now();
        !(now.waiting && now.taken == now.number)
    }
    /// The owner's answer to that request: allow, deny, or (None) leave it to the helper.
    pub fn answer(&self, allow: Option<bool>) {
        let mut now = self.shared.now();
        if now.waiting && now.taken == now.number {
            now.answer = Some(allow);
        }
    }
    /// Switched off, a game, a dark screen or Presenter mode: every request is left to the
    /// helper at once.
    pub fn rest(&self, on: bool) {
        self.shared.resting.store(on, Ordering::Release);
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        let Some(w) = self.worker.take() else {
            return;
        };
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
fn serve(pipe: &OwnedHandle, shared: &Shared, door: &Door) {
    while !shared.stop.load(Ordering::Acquire) {
        // SAFETY: our own pipe, on the one thread that uses it.
        if let Err(e) = unsafe { ConnectNamedPipe(raw(pipe), None) }
            && ![ERROR_PIPE_CONNECTED, ERROR_NO_DATA]
                .map(|c| c.to_hresult())
                .contains(&e.code())
        {
            return;
        }
        talk(pipe, shared, door);
        // SAFETY: as above; the next hook can come.
        if unsafe { DisconnectNamedPipe(raw(pipe)) }.is_err() {
            return;
        }
    }
}
/// Bytes waiting in the pipe; None once the other end is gone.
fn there(pipe: &OwnedHandle) -> Option<u32> {
    let mut n = 0;
    // SAFETY: our own pipe and a writable output; nothing is taken out.
    unsafe { PeekNamedPipe(raw(pipe), None, 0, None, Some(&mut n), None) }.ok()?;
    Some(n)
}
/// One line from the hook, within 5 s.
fn line(pipe: &OwnedHandle, shared: &Shared) -> Option<Vec<u8>> {
    let start = Instant::now();
    let (mut out, mut buf) = (Vec::new(), [0; 4096]);
    while start.elapsed() < Duration::from_secs(5) && !shared.stop.load(Ordering::Acquire) {
        if there(pipe)? == 0 {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let mut n = 0;
        // SAFETY: the buffer and count live through the call; something is there to read.
        unsafe { ReadFile(raw(pipe), Some(&mut buf), Some(&mut n), None).ok()? };
        out.extend_from_slice(&buf[..n as usize]);
        if out.ends_with(b"\n") {
            return Some(out);
        }
        if out.len() > MAX_IN {
            break;
        }
    }
    None
}
fn talk(pipe: &OwnedHandle, shared: &Shared, door: &Door) {
    let mut pid = 0;
    // SAFETY: our connected pipe and a writable output.
    if unsafe { GetNamedPipeClientProcessId(raw(pipe), &mut pid) }.is_err()
        || !is_ours(pid, &door.client)
    {
        return;
    }
    let Some(line) = line(pipe, shared) else {
        return;
    };
    let ask = parse(&line)
        .filter(|_| !shared.closed())
        .and_then(|(_, ask)| {
            let from = (door.asker)(pid)?.into();
            Some(Ask { from, ..ask })
        });
    let answer = ask.and_then(|ask| wait(pipe, shared, door, ask));
    let say: &[u8] = match answer {
        Some(true) => b"allow\n",
        Some(false) => b"deny\n",
        None => b"none\n",
    };
    let mut n = 0;
    // SAFETY: our own pipe; the line fits its buffer, so the write does not wait.
    if unsafe { WriteFile(raw(pipe), Some(say), Some(&mut n), None) }.is_err() {
        return;
    }
    // Disconnecting throws unread bytes away: wait for the hook to take them and leave.
    let start = Instant::now();
    while there(pipe).is_some() && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
}
/// The card's time: the owner's answer, else None (never allow) once the hook leaves, the time
/// is up or Glass rests.
fn wait(pipe: &OwnedHandle, shared: &Shared, door: &Door, ask: Ask) -> Option<bool> {
    {
        let mut now = shared.now();
        now.number += 1;
        (now.ask, now.waiting, now.answer) = (Some(ask), true, None);
    }
    (door.wake)();
    let start = Instant::now();
    let answer = loop {
        if let Some(answer) = shared.now().answer.take() {
            break answer;
        }
        if there(pipe).is_none() || start.elapsed() >= door.limit || shared.closed() {
            break None;
        }
        std::thread::sleep(Duration::from_millis(if cfg!(test) { 5 } else { 100 }));
    };
    {
        let mut now = shared.now();
        (now.ask, now.waiting) = (None, false);
    }
    (door.wake)();
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::AtomicU32;

    fn request(tool: &str, input: serde_json::Value) -> Vec<u8> {
        json!({"hook_event_name":"PermissionRequest","tool_name":tool,"tool_input":input,
            "cwd":r"C:\Code\my app","session_id":"x"})
        .to_string()
        .into_bytes()
    }
    fn command(text: &str) -> Vec<u8> {
        request("Bash", json!({"command": text, "description": "d"}))
    }
    #[test]
    fn only_a_request_that_can_be_shown_whole_is_asked() {
        let ask = parse(&command("echo a\r\n\trm x")).expect("askable").1;
        assert_eq!(
            (ask.tool.as_str(), ask.text.as_str(), ask.folder.as_str()),
            ("Bash", "echo a\n\trm x", "my app")
        );
        assert_eq!(ask.risks, ["Deletes files"]);
        let input = json!({"command":"sudo curl x; git push","run_in_background":true});
        let ask = parse(&request("PowerShell", input)).expect("askable").1;
        assert_eq!(
            ask.risks,
            [
                "Uses the network",
                "Changes git history",
                "Asks for admin rights",
                "Keeps running in the background"
            ]
        );
        assert!(parse(&command(&"x".repeat(MAX_TEXT))).is_some());
        assert!(parse(&command(&"x\n".repeat(MAX_LINES))).is_some());
        for bad in [
            command(""),
            command("  "),
            command(&"x".repeat(MAX_TEXT + 1)),
            command(&"x\n".repeat(MAX_LINES + 1)),
            command("echo \u{202e}txt"),
            command("echo é"),
            command("a\rb"),
            command("a\u{0}"),
            request("Edit", json!({"command":"x"})),
            request(
                "Bash",
                json!({"command":"x","dangerouslyDisableSandbox":false}),
            ),
            request("Bash", json!({"command":7})),
            request("Bash", json!("x")),
            br#"{"tool_name":"Bash","tool_input":{"command":"x"},"cwd":"C:\\a"}"#.to_vec(),
            b"not json".to_vec(),
        ] {
            assert!(parse(&bad).is_none(), "{}", String::from_utf8_lossy(&bad));
        }
        let names = |n: &[&str]| helper_of(&n.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>());
        assert_eq!(names(&["bash.exe", "Claude.exe"]), Some("Claude Code"));
        assert_eq!(names(&["node.exe", "codex.exe"]), Some("Codex"));
        assert_eq!(names(&["cmd.exe", "explorer.exe"]), None);
        // Nothing but the two answers is ever printed.
        assert!(serde_json::from_str::<serde_json::Value>(ALLOW).is_ok());
        assert!(serde_json::from_str::<serde_json::Value>(DENY).is_ok());
    }

    fn soon<T>(mut f: impl FnMut() -> Option<T>) -> Option<T> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if let Some(v) = f() {
                return Some(v);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
    fn server(tag: &str, limit: Duration) -> (Server, String, Arc<AtomicU32>) {
        let name = pipe_name()
            .expect("name")
            .replace("AiAsk", &format!("AiAsk{tag}{}", std::process::id()));
        let woken = Arc::new(AtomicU32::new(0));
        let w = woken.clone();
        let door = Door {
            client: std::env::current_exe().expect("exe"),
            asker: |_| Some("Claude Code"),
            limit,
            wake: Box::new(move || {
                w.fetch_add(1, Ordering::AcqRel);
            }),
        };
        (Server::at(&name, door).expect("pipe"), name, woken)
    }
    fn hook(name: &str) -> std::thread::JoinHandle<Option<&'static str>> {
        let name = name.to_owned();
        let me = std::env::current_exe().expect("exe");
        std::thread::spawn(move || {
            // The door may still be between two hooks.
            // SAFETY: a terminated name that lives through the wait.
            let _ = unsafe { WaitNamedPipeW(&windows::core::HSTRING::from(&*name), 2000) };
            ask(&name, &me, &command("echo hi"))
        })
    }
    #[test]
    fn the_owners_click_reaches_the_hook_and_nothing_else_allows() {
        let (door, name, woken) = server("Answer", LIMIT);
        for (click, printed) in [
            (Some(true), Some(ALLOW)),
            (Some(false), Some(DENY)),
            (None, None),
        ] {
            let child = hook(&name);
            let ask = soon(|| door.next()).expect("asked");
            assert_eq!(
                (ask.from.as_str(), ask.text.as_str()),
                ("Claude Code", "echo hi")
            );
            assert!(!door.gone() && door.next().is_none());
            door.answer(click);
            assert_eq!(child.join().expect("hook"), printed);
            assert!(soon(|| door.gone().then_some(())).is_some());
        }
        assert!(woken.load(Ordering::Acquire) >= 6);
        // A second hook finds the pipe busy and leaves at once.
        let first = hook(&name);
        soon(|| door.next()).expect("asked");
        let me = std::env::current_exe().expect("exe");
        assert_eq!(ask(&name, &me, &command("second")), None);
        // Resting ends the open card, and answers the next one at once.
        door.rest(true);
        assert_eq!(first.join().expect("first"), None);
        assert_eq!(hook(&name).join().expect("resting"), None);
        assert!(door.next().is_none());
        door.rest(false);
        // A click on an old card does not answer a newer request.
        let old = hook(&name);
        soon(|| door.next()).expect("asked");
        door.answer(None);
        assert_eq!(old.join().expect("old"), None);
        let new = hook(&name);
        soon(|| door.shared.now().waiting.then_some(())).expect("waiting");
        assert!(door.gone(), "the old card is gone");
        door.answer(Some(true));
        assert!(door.shared.now().answer.is_none());
        soon(|| door.next()).expect("the new one");
        door.answer(Some(false));
        assert_eq!(new.join().expect("new"), Some(DENY));
        // A server that is not the program expected gets nothing.
        let other = ask(
            &name,
            Path::new(r"C:\Windows\System32\cmd.exe"),
            &command("x"),
        );
        assert_eq!(other, None);
        assert!(door.next().is_none());
    }
    #[test]
    fn no_answer_in_time_or_a_hook_that_leaves_is_never_allow() {
        let (door, name, _) = server("Time", Duration::from_millis(300));
        let child = hook(&name);
        soon(|| door.next()).expect("asked");
        assert_eq!(child.join().expect("hook"), None);
        assert!(soon(|| door.gone().then_some(())).is_some());
        drop(door);
        let (door, name, _) = server("Left", LIMIT);
        let open = || {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&name)
                .ok()
        };
        let mut pipe = soon(open).expect("open");
        let line = String::from_utf8(command("echo hi")).expect("text");
        writeln!(pipe, "{line}").expect("written");
        soon(|| door.next()).expect("asked");
        drop(pipe);
        assert!(soon(|| door.gone().then_some(())).is_some(), "it left");
        let start = Instant::now();
        drop(door);
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(open().is_none());
    }
}
