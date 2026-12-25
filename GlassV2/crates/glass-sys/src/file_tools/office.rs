//! "Save as PDF" for Word and PowerPoint files, done by the owner's own Office through COM.
//!
//! - Word: always a new hidden program of our own. PowerPoint is one program for everybody: one that
//!   runs already is only a guest room, never ended and never quit.
//! - Which program is ours is found out once, right after its start, by its process id. Without a
//!   known id nothing is ever ended.
//! - Our own program dies with this helper (kill-on-close). The moment it shows a window the owner
//!   works in it: from then on it is his, nothing ends it.
//! - The Office calls block, so they run on a thread of their own; [`watch`] looks at Cancel, the time
//!   limit and the windows meanwhile. In the owner's PowerPoint it only stops waiting: the thread
//!   still closes our file and deletes the half-made PDF, and [`settle`] keeps the helper for that.
use super::{
    Why, out,
    serve::{Ctx, each},
    zip::read_failed,
};
use std::{
    ffi::OsStr,
    fs::File,
    io::Read,
    mem::ManuallyDrop,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Diagnostics::ToolHelp::*, JobObjects::*, Threading::*, Variant::*},
        UI::WindowsAndMessaging::*,
    },
    core::{BSTR, GUID, HRESULT, PCWSTR, w},
};

/// One file gets this long. The shell gives up after 200 s of silence.
const LIMIT: Duration = Duration::from_secs(180);
/// From "stop" to ending our own program: time to close and quit by itself.
const TIDY: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_millis(200);
/// An Office that refuses calls is asked again for this long.
const PATIENCE: Duration = Duration::from_secs(10);
/// Then, only to close our file in the owner's PowerPoint, this often until it answers.
const SLOW: Duration = Duration::from_secs(1);
/// Office takes no longer path.
const MAX_PATH_UNITS: usize = 250;
/// Turns every macro off (msoAutomationSecurityForceDisable).
const NO_MACROS: i32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum App {
    Word,
    PowerPoint,
}
impl App {
    fn of(file: &Path) -> Self {
        let ext = extension(file);
        if matches!(ext.as_str(), "ppt" | "pptx" | "odp") {
            Self::PowerPoint
        } else {
            Self::Word
        }
    }
    fn exe(self) -> &'static str {
        match self {
            Self::Word => "WINWORD.EXE",
            Self::PowerPoint => "POWERPNT.EXE",
        }
    }
    fn class(self) -> Option<GUID> {
        let name = match self {
            Self::Word => w!("Word.Application"),
            Self::PowerPoint => w!("PowerPoint.Application"),
        };
        // SAFETY: a fixed, terminated name; only a look in the registry.
        unsafe { CLSIDFromProgID(name) }.ok()
    }
}
fn extension(file: &Path) -> String {
    file.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}
/// The Office program this file needs is on this PC.
pub(super) fn usable(file: &Path) -> bool {
    App::of(file).class().is_some()
}

/// What the Office thread and [`watch`] both know.
#[derive(Default)]
struct State {
    stop: Option<Why>,
    /// The program we started, as long as it is only ours.
    own: Option<Own>,
    /// The owner's program, or one he works in now: never quit, never ended.
    shared: bool,
    /// The start call is out: which program is ours is not known yet.
    starting: bool,
    /// Somebody else's file is open in our program.
    keep: bool,
    /// Our file is being closed and the settings put back: never left half done in a shared program.
    tidy: bool,
    /// [`watch`] waits no more: the Office thread deletes the half-made file.
    late: bool,
}
struct Link {
    state: Mutex<State>,
    /// [`framed`]; the tests have no Office window to look at.
    framed: fn(u32) -> bool,
    patience: Duration,
}
impl Link {
    fn new(framed: fn(u32) -> bool) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            framed,
            patience: PATIENCE,
        })
    }
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn go(&self) -> Result<(), Why> {
        self.state().stop.map_or(Ok(()), Err)
    }
    fn tidy(&self, on: bool) {
        self.state().tidy = on;
    }
    /// The owner can see this program.
    fn seen(&self) -> bool {
        let s = self.state();
        s.shared || s.own.as_ref().is_some_and(|o| (self.framed)(o.pid))
    }
}

/// A program we started. It dies with this value, so also with the helper, until [`Own::let_go`].
struct Own {
    pid: u32,
    process: OwnedHandle,
    job: OwnedHandle,
}
impl Own {
    fn new(pid: u32) -> Option<Self> {
        let access = PROCESS_TERMINATE
            | PROCESS_SET_QUOTA
            | PROCESS_SYNCHRONIZE
            | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: two new handles, each owned at once; both live for the last call.
        unsafe {
            let process = OwnedHandle::from_raw_handle(OpenProcess(access, false, pid).ok()?.0);
            let job = OwnedHandle::from_raw_handle(CreateJobObjectW(None, None).ok()?.0);
            // What it starts itself (a browser for a link) stays out of this.
            limit(
                &job,
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
            )?;
            AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(process.as_raw_handle()))
                .ok()?;
            Some(Self { pid, process, job })
        }
    }
    fn let_go(self) {
        limit(&self.job, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK);
    }
    fn gone(&self, wait: Duration) -> bool {
        // SAFETY: our own open process handle.
        unsafe {
            WaitForSingleObject(
                HANDLE(self.process.as_raw_handle()),
                wait.as_millis() as u32,
            ) == WAIT_OBJECT_0
        }
    }
    fn kill(self) {
        // SAFETY: the handle of the one program we started, held since then.
        let _ = unsafe { TerminateProcess(HANDLE(self.process.as_raw_handle()), 1) };
        self.gone(Duration::from_secs(2));
    }
    /// It was told to quit. By force only if it does not, and never with a window open.
    fn end(self, wait: Duration, framed: fn(u32) -> bool) {
        if self.gone(wait) {
            return;
        }
        if framed(self.pid) {
            self.let_go();
        } else {
            self.kill();
        }
    }
}
fn limit(job: &OwnedHandle, flags: JOB_OBJECT_LIMIT) -> Option<()> {
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = flags;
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

/// Every program with this file name: its id, and whether Windows' COM service started it (a double
/// click has another parent). `None` when Windows does not tell: never taken for "nothing runs".
fn running(exe: &str) -> Option<Vec<(u32, bool)>> {
    let (mut found, mut services) = (Vec::<(u32, u32)>::new(), Vec::new());
    // SAFETY: a new snapshot, owned at once and walked with a sized entry.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let _owned = OwnedHandle::from_raw_handle(snap.0);
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(260);
            let name = String::from_utf16_lossy(&e.szExeFile[..len]);
            if name.eq_ignore_ascii_case(exe) {
                found.push((e.th32ProcessID, e.th32ParentProcessID));
            } else if name.eq_ignore_ascii_case("svchost.exe") {
                services.push(e.th32ProcessID);
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
    }
    Some(
        found
            .into_iter()
            .map(|(id, parent)| (id, services.contains(&parent)))
            .collect(),
    )
}
/// The one program that our request started. `None` when there is any doubt: then nothing is ended.
fn mine(before: &[u32], now: &[(u32, bool)]) -> Option<u32> {
    let mut new = now
        .iter()
        .filter(|(id, by_com)| *by_com && !before.contains(id));
    match (new.next(), new.next()) {
        (Some((id, _)), None) => Some(*id),
        _ => None,
    }
}

/// A window somebody works in. Office's own questions are dialogs: they hold no work.
fn frame(class: &str, style: u32) -> bool {
    let dialog = class == "#32770" || class == "NUIDialog" || class.starts_with("bosa_sdm");
    matches!(class, "OpusApp" | "PPTFrameClass" | "screenClass")
        || (!dialog && style & WS_CAPTION.0 == WS_CAPTION.0)
}
fn framed(pid: u32) -> bool {
    windows_of(pid)
        .iter()
        .any(|(class, style)| frame(class, *style))
}
/// The visible windows of a program: class and style.
fn windows_of(pid: u32) -> Vec<(String, u32)> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> windows::core::BOOL {
        // SAFETY: `out` is the caller's value for the length of the enumeration; read-only queries.
        unsafe {
            let (pid, list) = &mut *(out.0 as *mut (u32, Vec<(String, u32)>));
            let mut owner = 0;
            GetWindowThreadProcessId(h, Some(&mut owner));
            if owner == *pid && IsWindowVisible(h).as_bool() {
                let mut class = [0u16; 64];
                let n = GetClassNameW(h, &mut class).max(0) as usize;
                let style = GetWindowLongW(h, GWL_STYLE) as u32;
                list.push((String::from_utf16_lossy(&class[..n]), style));
            }
        }
        true.into()
    }
    let mut out = (pid, Vec::new());
    // SAFETY: the callback only runs during this call and uses `out` alone.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut out as isize)) };
    out.1
}

/// Office threads that still have to close our file in the owner's program.
static LATE: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());
/// The helper's last step, after the job's end is told: our file is closed in the owner's PowerPoint
/// and the half-made PDF is gone.
pub(super) fn settle() {
    let late = std::mem::take(&mut *LATE.lock().unwrap_or_else(PoisonError::into_inner));
    for thread in late {
        let _ = thread.join();
    }
}

/// Runs `work` (the Office calls, writing to `half`) on its own thread and stops it on Cancel, after
/// `limit`, or when the owner starts to work in our program.
fn watch(
    ctx: &mut Ctx,
    link: Arc<Link>,
    limit: Duration,
    half: PathBuf,
    work: impl FnOnce(&Link) -> Result<(), Why> + Send + 'static,
) -> Result<(), Why> {
    let (tx, rx) = mpsc::channel();
    let theirs = link.clone();
    let thread = std::thread::Builder::new()
        .name("office".into())
        .spawn(move || {
            let result = work(&theirs);
            // Not late yet: then `save` still has the file and deletes it.
            let late = theirs.state().late;
            if late {
                out::remove_temp(&half);
            }
            let _ = tx.send(result);
        })
        .map_err(|_| Why::Broken)?;
    let mut began = Instant::now();
    let mut ticked = began;
    let mut asked: Option<Instant> = None;
    let mut free = false;
    let done = loop {
        // A tick this long was the PC asleep: no working time (as job.rs takes it).
        let gap = std::mem::replace(&mut ticked, Instant::now()).elapsed();
        if gap > Duration::from_secs(10) {
            began += gap;
        }
        match rx.recv_timeout(TICK) {
            Ok(result) => break Some(result),
            Err(mpsc::RecvTimeoutError::Disconnected) => break Some(Err(Why::Broken)),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let mut s = link.state();
        if let Some(own) = s.own.take_if(|o| (link.framed)(o.pid)) {
            own.let_go();
            s.shared = true;
            s.stop.get_or_insert(Why::OfficeInUse);
        }
        if (s.shared || s.starting && s.stop.is_some()) && !free {
            // Our file is open in the owner's program: closing it must not be cut short. And a
            // program still starting can only be ended once its id is known: we stay for that.
            ctx.free();
            free = true;
        }
        if s.stop.is_none() {
            s.stop = match ctx.check() {
                Err(why) => Some(why),
                Ok(()) if began.elapsed() < limit => None,
                Ok(()) if s.shared => Some(Why::OfficeLong),
                Ok(()) => Some(Why::OfficeStuck),
            };
        }
        if s.stop.is_none() {
            continue;
        }
        let since = asked.get_or_insert_with(Instant::now).elapsed();
        if since < TIDY {
            continue;
        }
        if !s.shared
            && let Some(own) = s.own.take()
        {
            own.kill();
        } else if s.shared || s.starting || since >= TIDY * 2 {
            s.late = true;
            break None;
        }
    };
    let mut s = link.state();
    if s.late && (s.shared || s.starting) {
        LATE.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(thread);
    }
    if !s.shared
        && let Some(own) = s.own.take()
    {
        if s.keep {
            own.let_go();
        } else {
            let wait = if s.stop.is_some() { 1 } else { 10 };
            own.end(Duration::from_secs(wait), link.framed);
        }
    }
    match (done, s.stop) {
        (Some(Ok(())), _) => ctx.check(),
        (_, Some(why)) => Err(why),
        (Some(Err(why)), None) => Err(why),
        (None, None) => Err(Why::Broken),
    }
}

type Got = Result<VARIANT, HRESULT>;
fn busy(e: HRESULT) -> bool {
    [RPC_E_CALL_REJECTED, RPC_E_SERVERCALL_RETRYLATER].contains(&e)
}
/// One late-bound call. An Office that is busy for a moment is asked again.
fn invoke(link: &Link, on: &IDispatch, name: PCWSTR, how: DISPATCH_FLAGS, args: &[VARIANT]) -> Got {
    // Office wants the last argument first.
    let mut args: Vec<VARIANT> = args.iter().rev().cloned().collect();
    let mut put = -3; // DISPID_PROPERTYPUT
    let named = u32::from(how == DISPATCH_PROPERTYPUT);
    let params = DISPPARAMS {
        rgvarg: args.as_mut_ptr(),
        rgdispidNamedArgs: &raw mut put,
        cArgs: args.len() as u32,
        cNamedArgs: named,
    };
    let began = Instant::now();
    loop {
        let (mut id, mut out) = (0, VARIANT::default());
        // SAFETY: a terminated name, and arguments, names and result that live through both calls.
        let result = unsafe {
            on.GetIDsOfNames(&GUID::zeroed(), &name, 1, 0, &mut id)
                .and_then(|()| {
                    on.Invoke(
                        id,
                        &GUID::zeroed(),
                        0,
                        how,
                        &params,
                        Some(&mut out),
                        None,
                        None,
                    )
                })
        };
        let Err(e) = result else { return Ok(out) };
        if !busy(e.code()) {
            return Err(e.code());
        }
        let mut s = link.state();
        let patience = if s.stop.is_none() {
            link.patience
        } else {
            link.patience.min(SLOW)
        };
        let long = began.elapsed() >= patience;
        if long && s.shared {
            // The job ends with this now; only the tidying goes on.
            s.stop.get_or_insert(Why::OfficeDialog);
        }
        if long && !(s.shared && s.tidy) {
            return Err(e.code());
        }
        drop(s);
        std::thread::sleep(if long { SLOW } else { TICK });
    }
}
fn call(link: &Link, on: &IDispatch, name: PCWSTR, args: &[VARIANT]) -> Got {
    let how = DISPATCH_FLAGS(DISPATCH_METHOD.0 | DISPATCH_PROPERTYGET.0);
    invoke(link, on, name, how, args)
}
fn object(link: &Link, on: &IDispatch, name: PCWSTR) -> Result<IDispatch, HRESULT> {
    IDispatch::try_from(&call(link, on, name, &[])?).map_err(|e| e.code())
}
fn number(link: &Link, on: &IDispatch, name: PCWSTR) -> Result<i32, HRESULT> {
    i32::try_from(&call(link, on, name, &[])?).map_err(|e| e.code())
}
fn put(link: &Link, on: &IDispatch, name: PCWSTR, value: VARIANT) -> Result<(), HRESULT> {
    invoke(link, on, name, DISPATCH_PROPERTYPUT, &[value]).map(drop)
}
fn text(path: &Path) -> VARIANT {
    BSTR::from_wide(&path.as_os_str().encode_wide().collect::<Vec<_>>()).into()
}
/// Why a call on Office itself (not on the file) failed.
fn office(e: HRESULT) -> Why {
    if busy(e) {
        Why::OfficeBusy
    } else {
        Why::OfficeStuck
    }
}

/// One helper at a time in the one PowerPoint: a second would take the first one's quiet settings for
/// the owner's and leave them behind.
fn alone(name: PCWSTR) -> Result<OwnedHandle, Why> {
    // SAFETY: a fixed, terminated name; the new handle is owned at once, the error read before that.
    unsafe {
        let mutex = CreateMutexW(None, false, name).map_err(|_| Why::Broken)?;
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        let mutex = OwnedHandle::from_raw_handle(mutex.0);
        if taken {
            Err(Why::OfficeLong)
        } else {
            Ok(mutex)
        }
    }
}
/// The Office thread: starts the program, or is let into the one that runs, and leaves it as it was.
fn work(link: &Link, app: App, from: &Path, to: &Path) -> Result<(), Why> {
    let _alone = match app {
        App::Word => None,
        App::PowerPoint => Some(alone(w!("Local\\GlassV2.PowerPoint"))?),
    };
    let _com = crate::status::Worker::new().map_err(|_| Why::Broken)?;
    let office_app = start(link, app)?;
    convert(link, &office_app, app, from, to)
}
/// The only place that finds out which program is ours, and it looks once.
fn start(link: &Link, app: App) -> Result<IDispatch, Why> {
    let class = app.class().ok_or(Why::NoOffice)?;
    let now = running(app.exe()).ok_or(Why::Broken)?;
    let before: Vec<u32> = now.iter().map(|(id, _)| *id).collect();
    link.go()?;
    let theirs = app == App::PowerPoint && !before.is_empty();
    link.state().starting = true;
    let made = create(link, theirs, || {
        // SAFETY: COM is set up on this thread; only ever a program of its own, never code in here.
        unsafe { CoCreateInstance(&class, None, CLSCTX_LOCAL_SERVER) }.map_err(|e| e.code())
    });
    let now = running(app.exe());
    let new = now.as_deref().and_then(|now| mine(&before, now));
    let (ours, shared) = ownership(app, theirs, new);
    let started = started(link, ours.and_then(Own::new), shared);
    let office_app = made?;
    now.ok_or(Why::OfficeStuck)?;
    if !started? {
        // Not surely ours. Only an empty program that nobody sees is told to go.
        let empty = number(link, &office_app, w!("Visible")) == Ok(0)
            && files(link, &office_app, app).and_then(|f| number(link, &f, w!("Count"))) == Ok(0);
        if empty {
            quit(link, &office_app, app);
        }
        return Err(Why::OfficeBusy);
    }
    Ok(office_app)
}
/// The start call. An owner's PowerPoint that refuses it (a dialog is open) is asked again for a
/// while, and then that is the reason.
fn create(
    link: &Link,
    theirs: bool,
    mut make: impl FnMut() -> Result<IDispatch, HRESULT>,
) -> Result<IDispatch, Why> {
    let began = Instant::now();
    loop {
        match make() {
            Ok(made) => return Ok(made),
            Err(e) if theirs && busy(e) => {
                link.go()?;
                if began.elapsed() >= link.patience {
                    return Err(Why::OfficeDialog);
                }
                std::thread::sleep(TICK);
            }
            Err(e) => return Err(office(e)),
        }
    }
}
/// The id that is ours to end, and whether the program is the owner's. PowerPoint is one program
/// for everybody: while one ran before, a new id may only be handing over to it.
fn ownership(app: App, theirs: bool, new: Option<u32>) -> (Option<u32>, bool) {
    let shared = app == App::PowerPoint && (theirs || new.is_none());
    (new.filter(|_| !shared), shared)
}
/// The start call is back. Ok(true): go on; Ok(false): whose program this is cannot be told.
/// When nobody waits any more, ours is ended here and the owner's is not touched at all.
fn started(link: &Link, own: Option<Own>, shared: bool) -> Result<bool, Why> {
    let mut s = link.state();
    (s.starting, s.shared) = (false, shared);
    s.own = own;
    if let Some(why) = s.stop {
        let own = s.own.take();
        drop(s);
        if let Some(own) = own {
            own.end(Duration::ZERO, link.framed);
        }
        return Err(why);
    }
    Ok(s.own.is_some() || s.shared)
}
fn files(link: &Link, office_app: &IDispatch, app: App) -> Result<IDispatch, HRESULT> {
    let name = match app {
        App::Word => w!("Documents"),
        App::PowerPoint => w!("Presentations"),
    };
    object(link, office_app, name)
}
fn quit(link: &Link, office_app: &IDispatch, app: App) {
    // 0 = Word asks and saves nothing.
    let args: &[VARIANT] = match app {
        App::Word => &[0.into()],
        App::PowerPoint => &[],
    };
    let _ = call(link, office_app, w!("Quit"), args);
}
/// Everything that is said to Office. Before the file is opened: no window, no questions, no macros.
fn convert(
    link: &Link,
    office_app: &IDispatch,
    app: App,
    from: &Path,
    to: &Path,
) -> Result<(), Why> {
    if app == App::Word {
        put(link, office_app, w!("Visible"), false.into()).map_err(office)?;
    }
    let files = files(link, office_app, app).map_err(office)?;
    let alerts = number(link, office_app, w!("DisplayAlerts")).map_err(office)?;
    let macros = number(link, office_app, w!("AutomationSecurity")).map_err(office)?;
    let none = if app == App::Word { 0 } else { 1 };
    let quiet = put(link, office_app, w!("DisplayAlerts"), none.into())
        .and_then(|()| put(link, office_app, w!("AutomationSecurity"), NO_MACROS.into()));
    let (result, closed) = match quiet {
        Ok(()) => one_file(link, &files, app, from, to),
        Err(e) => (Err(office(e)), true),
    };
    // The owner may go on in this program: with his own settings.
    link.tidy(true);
    let _ = put(link, office_app, w!("AutomationSecurity"), macros.into());
    let _ = put(link, office_app, w!("DisplayAlerts"), alerts.into());
    if !link.seen() {
        match number(link, &files, w!("Count")) {
            Ok(0) => quit(link, office_app, app),
            // Not our file: it must not go down with our program.
            Ok(_) if closed => link.state().keep = true,
            _ => {}
        }
    }
    result
}
/// Opens, saves and closes the one file; also says whether it is closed.
fn one_file(
    link: &Link,
    files: &IDispatch,
    app: App,
    from: &Path,
    to: &Path,
) -> (Result<(), Why>, bool) {
    if let Err(why) = link.go() {
        return (Err(why), true);
    }
    let args: Vec<VARIANT> = match app {
        App::Word => vec![
            text(from),
            false.into(), // ConfirmConversions
            true.into(),  // ReadOnly
            false.into(), // AddToRecentFiles
            // Wrong on purpose: a locked file fails instead of asking. Others ignore it.
            "-".into(),   // PasswordDocument
            "-".into(),   // PasswordTemplate
            false.into(), // Revert
            "-".into(),   // WritePasswordDocument
            "-".into(),   // WritePasswordTemplate
            0.into(),     // Format: find out
            missing(),    // Encoding
            false.into(), // Visible
            false.into(), // OpenAndRepair
            missing(),    // DocumentDirection
            true.into(),  // NoEncodingDialog
        ],
        // ReadOnly, not Untitled, WithWindow off.
        App::PowerPoint => vec![text(from), (-1).into(), 0.into(), 0.into()],
    };
    let file = match call(link, files, w!("Open"), &args)
        .and_then(|f| IDispatch::try_from(&f).map_err(|e| e.code()))
    {
        Ok(file) => file,
        Err(e) if office(e) == Why::OfficeBusy => return (Err(Why::OfficeBusy), true),
        Err(_) => return (Err(Why::Locked), true),
    };
    link.tidy(true);
    // PowerPoint may hand out the one that the owner has open.
    if on_screen(link, &file, app) {
        return (Err(Why::OfficeOpen), false);
    }
    link.tidy(false);
    let made = link.go().and_then(|()| {
        match app {
            // 17 = PDF; then: do not open it, for print, all pages, no markup, no author details.
            App::Word => call(
                link,
                &file,
                w!("ExportAsFixedFormat"),
                &[
                    text(to),
                    17.into(),
                    false.into(),
                    0.into(),
                    0.into(),
                    1.into(),
                    1.into(),
                    0.into(),
                    false.into(),
                ],
            ),
            App::PowerPoint => call(link, &file, w!("SaveAs"), &[text(to), 32.into()]),
        }
        .map(drop)
        // This file's own trouble (a deck without slides, a protected text): the next may be fine.
        .map_err(|e| match office(e) {
            Why::OfficeStuck => Why::NoPdf,
            why => why,
        })
    });
    link.tidy(true);
    // The owner may have opened the same file meanwhile: then it is his now.
    let closed = !on_screen(link, &file, app) && {
        let args: &[VARIANT] = match app {
            App::Word => &[0.into()], // never save
            App::PowerPoint => &[],
        };
        call(link, &file, w!("Close"), args).is_ok()
    };
    (made, closed)
}
/// An argument left to Office.
fn missing() -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VT_ERROR,
                Anonymous: VARIANT_0_0_0 {
                    scode: DISP_E_PARAMNOTFOUND.0,
                },
                ..Default::default()
            }),
        },
    }
}
/// The owner sees this very file. When that cannot be told, yes: it is then left alone.
fn on_screen(link: &Link, file: &IDispatch, app: App) -> bool {
    if !link.seen() {
        return false;
    }
    let (what, how_many) = match app {
        App::Word => (w!("ActiveWindow"), w!("Visible")),
        App::PowerPoint => (w!("Windows"), w!("Count")),
    };
    object(link, file, what).and_then(|w| number(link, &w, how_many)) != Ok(0)
}

/// A file that surely has a password: PowerPoint would ask for it on a window nobody sees.
fn locked(ext: &str, bytes: &[u8]) -> bool {
    let has = |mark: [u8; 4]| bytes.windows(4).any(|w| w == mark);
    match ext {
        // A plain one is a zip; an encrypted one stands in Office's old container.
        "docx" | "pptx" => bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]),
        // The two marks of the "Current User" part.
        "ppt" => has([0xdf, 0xc4, 0xd1, 0xf3]) && !has([0x5f, 0xc0, 0x91, 0xe3]),
        _ => false,
    }
}
fn check(file: &Path) -> Result<(), Why> {
    let raw: Vec<u16> = file.as_os_str().encode_wide().collect();
    // Office does not take the `\\?\` form either, and only a long path needs it.
    if raw.len() > MAX_PATH_UNITS || raw.starts_with(&[0x5c, 0x5c, 0x3f, 0x5c]) {
        return Err(Why::LongPath);
    }
    if !usable(file) {
        return Err(Why::NoOffice);
    }
    let ext = extension(file);
    // shortcut: only the first 256 MB of an old .ppt are searched, more when one that big turns up.
    let most = if ext == "ppt" { 256 << 20 } else { 8 };
    let mut start = Vec::new();
    File::open(file)
        .and_then(|f| f.take(most).read_to_end(&mut start))
        .map_err(|e| read_failed(&e))?;
    if locked(&ext, &start) {
        return Err(Why::Locked);
    }
    Ok(())
}

/// What one file's trouble means for the ones after it.
#[derive(Default)]
struct After {
    /// The file before this one hung our own program.
    hung: bool,
    /// PowerPoint cannot be used for the rest of this job; Word still can.
    powerpoint: Option<Why>,
}
impl After {
    fn run(
        &mut self,
        app: App,
        one: impl FnOnce() -> Result<PathBuf, Why>,
    ) -> Result<PathBuf, Why> {
        if app == App::PowerPoint
            && let Some(why) = self.powerpoint
        {
            return Err(why);
        }
        let result = one();
        let hung = std::mem::replace(&mut self.hung, result == Err(Why::OfficeStuck));
        match result {
            // Ours was ended: the next one starts fresh. Twice in a row ends the job.
            Err(Why::OfficeStuck) if !hung => Err(Why::NoPdf),
            Err(why @ (Why::OfficeLong | Why::OfficeDialog)) => {
                self.powerpoint = Some(why);
                Err(why)
            }
            other => other,
        }
    }
}
pub(super) fn pdf(ctx: &mut Ctx, files: &[PathBuf]) -> Result<(), Why> {
    let mut after = After::default();
    each(ctx, files, |ctx, file| {
        let app = App::of(file);
        after.run(app, || {
            check(file)?;
            let from = file.to_owned();
            save(ctx, file, LIMIT, move |link, to| work(link, app, &from, to))
        })
    })
}
/// The half-made file, the work on it, and its real name.
fn save(
    ctx: &mut Ctx,
    file: &Path,
    limit: Duration,
    work: impl FnOnce(&Link, &Path) -> Result<(), Why> + Send + 'static,
) -> Result<PathBuf, Why> {
    let dir = file.parent().ok_or(Why::CantSave)?;
    let stem: &OsStr = file.file_stem().ok_or(Why::CantSave)?;
    // Before Office starts: a folder that cannot be written fails early.
    let temp = out::PathTemp::new(dir, "pdf", out::zone(file), |p| ctx.temp(p))?;
    let to = temp.path();
    if to.as_os_str().encode_wide().count() > MAX_PATH_UNITS {
        return Err(Why::LongPath);
    }
    watch(ctx, Link::new(framed), limit, to.clone(), move |link| {
        work(link, &to)
    })?;
    let mut head = Vec::new();
    File::open(temp.path())
        .and_then(|f| f.take(5).read_to_end(&mut head))
        .map_err(|e| read_failed(&e))?;
    if head != b"%PDF-" {
        return Err(Why::NoPdf);
    }
    temp.publish(stem, "", "pdf")
}

#[cfg(test)]
mod tests {
    use super::super::{
        out::{tests::Dir, zone},
        serve::{Reply, tests::local},
    };
    use super::*;
    use std::{os::windows::process::CommandExt, process::Command};
    use windows::{
        Win32::System::Com::{IDispatch_Impl, ITypeInfo},
        core::implement,
    };

    /// What the pretend Office was told, and how it behaves.
    #[derive(Default)]
    struct Script {
        said: Vec<String>,
        fail: &'static str,
        /// Files still open after ours is closed.
        others: i32,
        /// Windows that show our file.
        windows: i32,
        /// Answers "busy" this many times first, to this one call if there is a name.
        busy: u32,
        busy_at: &'static str,
        /// An export takes this long.
        slow: Duration,
        /// And writes this.
        writes: Option<&'static [u8]>,
    }
    #[implement(IDispatch)]
    struct Fake {
        script: Arc<Mutex<Script>>,
        names: Mutex<Vec<String>>,
    }
    impl Fake {
        fn office(script: &Arc<Mutex<Script>>) -> IDispatch {
            let script = script.clone();
            let names = Mutex::default();
            Self { script, names }.into()
        }
    }
    impl IDispatch_Impl for Fake_Impl {
        fn GetTypeInfoCount(&self) -> windows::core::Result<u32> {
            Ok(0)
        }
        fn GetTypeInfo(&self, _: u32, _: u32) -> windows::core::Result<ITypeInfo> {
            Err(E_NOTIMPL.into())
        }
        fn GetIDsOfNames(
            &self,
            _: *const GUID,
            name: *const PCWSTR,
            _: u32,
            _: u32,
            id: *mut i32,
        ) -> windows::core::Result<()> {
            let mut names = self.names.lock().expect("names");
            // SAFETY: the caller's one terminated name and one writable number.
            unsafe {
                names.push((*name).to_string().expect("name"));
                *id = names.len() as i32 - 1;
            }
            Ok(())
        }
        fn Invoke(
            &self,
            id: i32,
            _: *const GUID,
            _: u32,
            how: DISPATCH_FLAGS,
            params: *const DISPPARAMS,
            out: *mut VARIANT,
            _: *mut EXCEPINFO,
            _: *mut u32,
        ) -> windows::core::Result<()> {
            let name = self.names.lock().expect("names")[id as usize].clone();
            let mut s = self.script.lock().expect("script");
            if s.busy > 0 && (s.busy_at.is_empty() || s.busy_at == name) {
                s.busy -= 1;
                return Err(RPC_E_CALL_REJECTED.into());
            }
            // SAFETY: the caller's arguments, last one first.
            let (args, named) = unsafe {
                let p = &*params;
                (
                    std::slice::from_raw_parts(p.rgvarg, p.cArgs as usize),
                    p.cNamedArgs,
                )
            };
            let args: Vec<String> = args
                .iter()
                .rev()
                .map(|a| match a.vt() {
                    VT_BSTR => BSTR::try_from(a).expect("text").to_string(),
                    VT_BOOL => bool::try_from(a).expect("yes or no").to_string(),
                    VT_ERROR => "none".into(),
                    _ => i32::try_from(a).expect("number").to_string(),
                })
                .collect();
            let child = || VARIANT::from(Fake::office(&self.script));
            let answer = match name.as_str() {
                _ if how == DISPATCH_PROPERTYPUT => {
                    assert_eq!(named, 1);
                    s.said.push(format!("{name}={}", args[0]));
                    VARIANT::default()
                }
                "Documents" | "Presentations" | "ActiveWindow" => child(),
                "Windows" => {
                    s.said.push("windows?".into());
                    child()
                }
                "Count" if s.said.last().is_some_and(|l| l == "windows?") => {
                    s.said.pop();
                    s.windows.into()
                }
                "Count" => s.others.into(),
                "Visible" => s.windows.into(),
                "DisplayAlerts" | "AutomationSecurity" => 2.into(),
                _ => {
                    s.said.push(format!("{name}({})", args.join(",")));
                    if s.fail == name {
                        return Err(DISP_E_EXCEPTION.into());
                    }
                    if let Some(bytes) = s.writes
                        && ["SaveAs", "ExportAsFixedFormat"].contains(&name.as_str())
                    {
                        std::thread::sleep(s.slow);
                        std::fs::write(&args[0], bytes).expect("pdf");
                    }
                    child()
                }
            };
            // SAFETY: the caller's writable result.
            unsafe { out.write(answer) };
            Ok(())
        }
    }
    fn hidden(_: u32) -> bool {
        false
    }
    fn shown(_: u32) -> bool {
        true
    }
    fn told(app: App, shared: bool, script: Script) -> (Result<(), Why>, bool, String) {
        let _com = crate::status::Worker::new().expect("com");
        let link = Link::new(hidden);
        link.state().shared = shared;
        let script = Arc::new(Mutex::new(script));
        let office = Fake::office(&script);
        let end = convert(&link, &office, app, Path::new("in"), Path::new("out"));
        let keep = link.state().keep;
        (end, keep, script.lock().expect("script").said.join(" "))
    }
    const WORD: &str = "Visible=false DisplayAlerts=0 AutomationSecurity=3 \
        Open(in,false,true,false,-,-,false,-,-,0,none,false,false,none,true)";
    const RESTORED: &str = "AutomationSecurity=2 DisplayAlerts=2";

    #[test]
    fn word_is_hidden_quiet_and_without_macros_before_it_opens_read_only() {
        let (end, keep, said) = told(App::Word, false, Script::default());
        assert_eq!((end, keep), (Ok(()), false));
        let export = "ExportAsFixedFormat(out,17,false,0,0,1,1,0,false)";
        assert_eq!(said, format!("{WORD} {export} Close(0) {RESTORED} Quit(0)"));
        // It is only busy for a moment.
        let busy = Script {
            busy: 2,
            ..Default::default()
        };
        assert_eq!(told(App::Word, false, busy).0, Ok(()));
    }
    /// [`told`] by an Office that says "busy" at `at` for longer than the patience.
    fn dialog(shared: bool, at: &'static str) -> (Result<(), Why>, Option<Why>, String) {
        let _com = crate::status::Worker::new().expect("com");
        let link = Link {
            state: Mutex::default(),
            framed: hidden,
            patience: TICK,
        };
        link.state().shared = shared;
        let script = Arc::new(Mutex::new(Script {
            busy: 3,
            busy_at: at,
            ..Default::default()
        }));
        let office = Fake::office(&script);
        let (from, to) = (Path::new("in"), Path::new("out"));
        let end = convert(&link, &office, App::PowerPoint, from, to);
        let stop = link.state().stop;
        (end, stop, script.lock().expect("script").said.join(" "))
    }
    #[test]
    fn a_dialog_in_the_owners_powerpoint_never_leaves_our_file_open() {
        let closed = format!("Close() {RESTORED}");
        for (at, how) in [("Windows", Err(Why::OfficeDialog)), ("Close", Ok(()))] {
            let (end, stop, said) = dialog(true, at);
            // The job itself is over (and says why), the closing went on until it answered.
            assert_eq!((end, stop), (how, Some(Why::OfficeDialog)), "{at}");
            assert!(said.ends_with(&closed), "{at}: {said}");
        }
        // The export is not tried for ever, and our file is closed all the same.
        let (end, stop, said) = dialog(true, "SaveAs");
        assert_eq!((end, stop), (Err(Why::OfficeBusy), Some(Why::OfficeDialog)));
        assert!(said.ends_with(&closed) && !said.contains("SaveAs"));
        // Our own program is simply ended.
        let (_, stop, said) = dialog(false, "Close");
        assert!(stop.is_none() && !said.contains("Close"));
    }
    #[test]
    fn a_long_export_in_the_owners_powerpoint_is_closed_when_it_is_done() {
        for (cancel, why) in [(false, Why::OfficeLong), (true, Why::Stopped)] {
            let d = Dir::new("office-late");
            let file = d.0.join("Deck.pptx");
            std::fs::write(&file, b"original").expect("file");
            let script = Arc::new(Mutex::new(Script {
                slow: TIDY * 2,
                writes: Some(b"%PDF-1.7"),
                ..Default::default()
            }));
            let theirs = script.clone();
            let from = file.clone();
            let began = Instant::now();
            let (end, said) = local(cancel, |c| {
                save(c, &file, TICK, move |link, to| {
                    let _com = crate::status::Worker::new().expect("com");
                    link.state().shared = true;
                    convert(link, &Fake::office(&theirs), App::PowerPoint, &from, to)
                })
                .map(drop)
            });
            assert_eq!(end, Err(why));
            assert!(began.elapsed() < TIDY * 2, "it only stops waiting");
            assert!(said.contains(&Reply::Free), "the shell must not kill us");
            settle();
            let said = script.lock().expect("script").said.join(" ");
            assert!(said.ends_with(&format!("Close() {RESTORED}")), "{said}");
            assert_eq!(d.names(), ["Deck.pptx"], "no half PDF");
        }
    }
    #[test]
    fn a_file_that_cannot_be_made_is_left_out_and_the_rest_go_on() {
        let d = Dir::new("office-each");
        let files = ["1.docx", "2.docx", "3.docx", "4.docx"].map(|n| d.0.join(n));
        for f in &files {
            std::fs::write(f, b"original").expect("file");
        }
        let (end, said) = local(false, |c| {
            each(c, &files, |c, file| {
                let script = Script {
                    // The second does not let itself be exported, the third comes out wrong.
                    fail: if file.ends_with("2.docx") {
                        "ExportAsFixedFormat"
                    } else {
                        ""
                    },
                    writes: Some(if file.ends_with("3.docx") {
                        b"half"
                    } else {
                        b"%PDF-1.7"
                    }),
                    ..Default::default()
                };
                let (script, from) = (Arc::new(Mutex::new(script)), file.to_owned());
                save(c, file, LIMIT, move |link, to| {
                    let _com = crate::status::Worker::new().expect("com");
                    convert(link, &Fake::office(&script), App::Word, &from, to)
                })
            })
        });
        assert_eq!(end, Ok(()));
        let skips = said.iter().filter(|r| **r == Reply::Skip(Why::NoPdf));
        assert_eq!(skips.count(), 2);
        let made = ["1.docx", "1.pdf", "2.docx", "3.docx", "4.docx", "4.pdf"];
        assert_eq!(d.names(), made);
    }
    #[test]
    fn one_bad_file_does_not_stop_the_others() {
        let mut after = After::default();
        let mut run = |app, end: Why| after.run(app, || Err(end));
        assert_eq!(run(App::Word, Why::OfficeStuck), Err(Why::NoPdf));
        assert_eq!(run(App::Word, Why::Locked), Err(Why::Locked));
        assert_eq!(run(App::Word, Why::OfficeStuck), Err(Why::NoPdf));
        assert_eq!(run(App::Word, Why::OfficeStuck), Err(Why::OfficeStuck));
        assert_eq!(
            run(App::PowerPoint, Why::OfficeDialog),
            Err(Why::OfficeDialog)
        );
        // No more PowerPoint; Word goes on.
        let made = after.run(App::PowerPoint, || panic!("not tried"));
        assert_eq!(made, Err(Why::OfficeDialog));
        assert_eq!(
            after.run(App::Word, || Ok("a.pdf".into())),
            Ok("a.pdf".into())
        );
    }
    #[test]
    fn a_powerpoint_that_ran_already_is_never_ours() {
        let of = |theirs, new| ownership(App::PowerPoint, theirs, new);
        assert_eq!(of(true, Some(7)), (None, true));
        assert_eq!(of(false, Some(7)), (Some(7), false));
        assert_eq!(of(false, None), (None, true));
        assert_eq!(ownership(App::Word, false, None), (None, false));
    }
    #[test]
    fn a_dialog_at_the_start_is_named() {
        let _com = crate::status::Worker::new().expect("com");
        let link = Link {
            state: Mutex::default(),
            framed: hidden,
            patience: TICK,
        };
        let busy = || Err(RPC_E_CALL_REJECTED);
        assert_eq!(create(&link, true, busy).map(drop), Err(Why::OfficeDialog));
        assert_eq!(create(&link, false, busy).map(drop), Err(Why::OfficeBusy));
    }
    #[test]
    fn a_program_that_starts_after_the_stop_is_still_ended() {
        let mut ours = program();
        let pid = ours.id();
        let (end, said) = local(true, |c| {
            watch(c, Link::new(hidden), LIMIT, PathBuf::new(), move |l| {
                l.state().starting = true;
                // A slow cold start.
                std::thread::sleep(TIDY * 2);
                started(l, Own::new(pid), false).map(drop)
            })
        });
        assert_eq!(end, Err(Why::Stopped));
        assert!(
            said.contains(&Reply::Free),
            "the shell must not kill us yet"
        );
        settle();
        assert!(!alive(&mut ours));
    }
    #[test]
    fn a_second_job_in_powerpoint_waits_for_the_first() {
        let name = w!("Local\\GlassV2.PowerPoint.Test");
        let first = alone(name).expect("first");
        assert_eq!(alone(name).map(drop), Err(Why::OfficeLong));
        drop(first);
        assert_eq!(alone(name).map(drop), Ok(()));
    }
    #[test]
    fn a_locked_file_ends_well_and_a_failed_export_still_closes() {
        let fail = |fail| Script {
            fail,
            ..Default::default()
        };
        let (end, _, said) = told(App::Word, false, fail("Open"));
        assert_eq!(end, Err(Why::Locked));
        assert_eq!(said, format!("{WORD} {RESTORED} Quit(0)"));
        let (end, _, said) = told(App::Word, false, fail("ExportAsFixedFormat"));
        assert_eq!(end, Err(Why::NoPdf));
        assert!(said.ends_with(&format!("Close(0) {RESTORED} Quit(0)")));
    }
    #[test]
    fn the_owners_powerpoint_is_never_quit_and_his_file_never_closed() {
        let open = "DisplayAlerts=1 AutomationSecurity=3 Open(in,-1,0,0)";
        let (end, _, said) = told(App::PowerPoint, false, Script::default());
        assert_eq!(end, Ok(()));
        assert_eq!(
            said,
            format!("{open} SaveAs(out,32) Close() {RESTORED} Quit()")
        );
        let (end, _, said) = told(App::PowerPoint, true, Script::default());
        assert_eq!(end, Ok(()));
        assert_eq!(said, format!("{open} SaveAs(out,32) Close() {RESTORED}"));
        // The same file is open there with a window.
        let theirs = Script {
            windows: 1,
            others: 1,
            ..Default::default()
        };
        let (end, _, said) = told(App::PowerPoint, true, theirs);
        assert_eq!(end, Err(Why::OfficeOpen));
        assert_eq!(said, format!("{open} {RESTORED}"));
    }
    #[test]
    fn a_program_that_holds_another_file_is_kept() {
        for app in [App::Word, App::PowerPoint] {
            let others = Script {
                others: 1,
                ..Default::default()
            };
            let (end, keep, said) = told(app, false, others);
            assert_eq!((end, keep), (Ok(()), true));
            assert!(!said.contains("Quit"));
        }
        // Ours that would not close is no reason to keep it.
        let stays = Script {
            others: 1,
            fail: "Close",
            ..Default::default()
        };
        assert!(!told(App::Word, false, stays).1);
    }
    #[test]
    fn only_the_one_new_program_that_com_started_is_ours() {
        for (now, ours) in [
            (&[(1, true), (7, true)][..], Some(7)),
            (&[(1, true)], None),
            (&[(1, true), (7, false)], None),
            (&[(1, true), (7, true), (8, true)], None),
            // The owner started his own in the same second.
            (&[(1, true), (7, true), (8, false)], Some(7)),
        ] {
            assert_eq!(mine(&[1], now), ours);
        }
        let me = std::process::id();
        let exe = std::env::current_exe().expect("exe");
        let name = exe.file_name().expect("name").to_string_lossy();
        assert!(running(&name).expect("list").contains(&(me, false)));
    }
    #[test]
    fn a_question_is_no_window_with_work_in_it() {
        let caption = WS_CAPTION.0;
        for (class, style, yes) in [
            ("OpusApp", 0, true),
            ("PPTFrameClass", caption, true),
            ("screenClass", 0, true),
            ("SomethingNew", caption, true),
            ("#32770", caption, false),
            ("NUIDialog", caption, false),
            ("bosa_sdm_msword", caption, false),
            ("MsoSplash", 0, false),
        ] {
            assert_eq!(frame(class, style), yes, "{class}");
        }
    }
    #[test]
    fn files_with_a_password_are_known_before_office_starts() {
        let old = [0xd0, 0xcf, 0x11, 0xe0, 0xa1];
        let (plain, secret) = ([0, 0x5f, 0xc0, 0x91, 0xe3], [0, 0xdf, 0xc4, 0xd1, 0xf3]);
        for (ext, bytes, yes) in [
            ("docx", &b"PK\x03\x04"[..], false),
            ("docx", &old, true),
            ("pptx", &old, true),
            ("doc", &old, false),
            ("ppt", &old, false),
            ("ppt", &plain, false),
            ("ppt", &secret, true),
            ("ppt", &[plain, secret].concat(), false),
        ] {
            assert_eq!(locked(ext, bytes), yes, "{ext}");
        }
        let long = PathBuf::from(format!(r"C:\{}.docx", "x".repeat(250)));
        assert_eq!(check(&long), Err(Why::LongPath));
        assert_eq!(check(Path::new(r"\\?\C:\a.docx")), Err(Why::LongPath));
        for (name, app) in [
            ("a.DOC", App::Word),
            ("a.odt", App::Word),
            ("a.rtf", App::Word),
            ("a.PPTX", App::PowerPoint),
            ("a.odp", App::PowerPoint),
        ] {
            assert_eq!(App::of(Path::new(name)), app);
        }
    }

    /// A hidden program that runs for a minute, in the place of Office.
    fn program() -> std::process::Child {
        let root = PathBuf::from(std::env::var_os("SystemRoot").expect("root"));
        Command::new(root.join(r"System32\PING.EXE"))
            .args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .expect("program")
    }
    fn alive(p: &mut std::process::Child) -> bool {
        p.try_wait().expect("state").is_none()
    }
    /// An Office call that comes back only when its program is gone.
    fn hang(link: &Link, pid: u32) -> Result<(), Why> {
        let own = Own::new(pid).expect("own");
        // SAFETY: a second handle to the same test program, owned at once.
        let watched = unsafe {
            OwnedHandle::from_raw_handle(
                OpenProcess(PROCESS_SYNCHRONIZE, false, pid)
                    .expect("open")
                    .0,
            )
        };
        link.state().own = Some(own);
        // SAFETY: the handle lives through the wait.
        unsafe { WaitForSingleObject(HANDLE(watched.as_raw_handle()), 20_000) };
        Err(Why::Broken)
    }
    #[test]
    fn a_hung_office_is_ended_and_no_other_program() {
        for cancel in [false, true] {
            let (mut ours, mut other) = (program(), program());
            let pid = ours.id();
            let limit = if cancel { LIMIT } else { TICK };
            let (end, said) = local(cancel, |c| {
                watch(c, Link::new(hidden), limit, PathBuf::new(), move |l| {
                    hang(l, pid)
                })
            });
            let why = if cancel {
                Why::Stopped
            } else {
                Why::OfficeStuck
            };
            assert_eq!(end, Err(why));
            assert!(!alive(&mut ours) && alive(&mut other));
            assert!(!said.contains(&Reply::Free));
            let _ = other.kill();
            let _ = other.wait();
        }
    }
    #[test]
    fn without_a_known_id_nothing_is_ended() {
        let mut other = program();
        let (end, _) = local(false, |c| {
            watch(c, Link::new(hidden), TICK, PathBuf::new(), |l| {
                // The start hangs: no id was ever found out.
                std::thread::sleep(TIDY * 3);
                l.go()
            })
        });
        assert_eq!(end, Err(Why::OfficeStuck));
        assert!(alive(&mut other));
        let _ = other.kill();
        let _ = other.wait();
    }
    #[test]
    fn a_program_the_owner_works_in_is_never_ended() {
        let mut theirs = program();
        let pid = theirs.id();
        let (end, said) = local(false, |c| {
            watch(c, Link::new(shown), TICK, PathBuf::new(), move |l| {
                l.state().own = Own::new(pid);
                while l.go().is_ok() {
                    std::thread::sleep(TICK);
                }
                assert!(l.seen());
                l.go()
            })
        });
        assert_eq!(end, Err(Why::OfficeInUse));
        assert!(said.contains(&Reply::Free), "the shell must not kill us");
        assert!(alive(&mut theirs));
        // A program that would not quit, but shows a window by now.
        Own::new(pid).expect("own").end(TICK, shown);
        assert!(alive(&mut theirs));
        // The helper dies: so does what is only ours.
        drop(Own::new(pid).expect("own"));
        let until = Instant::now() + Duration::from_secs(5);
        while alive(&mut theirs) {
            assert!(Instant::now() < until, "left behind");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn the_pdf_gets_the_mark_and_a_failed_job_leaves_nothing() {
        let d = Dir::new("office");
        let file = d.0.join("Lab.docx");
        std::fs::write(&file, b"original").expect("file");
        std::fs::write(d.0.join("Lab.docx:Zone.Identifier"), b"ZoneId=3").expect("mark");
        let write = |bytes: &'static [u8], end| {
            move |_: &Link, to: &Path| {
                std::fs::write(to, bytes).expect("result");
                end
            }
        };
        for (bytes, end, why) in [
            (&b"%PDF-1.7"[..], Err(Why::Locked), Why::Locked),
            (b"half", Ok(()), Why::NoPdf),
            (b"", Ok(()), Why::NoPdf),
        ] {
            let (got, _) = local(false, |c| {
                save(c, &file, LIMIT, write(bytes, end)).map(drop)
            });
            assert_eq!((got, d.names()), (Err(why), vec!["Lab.docx".into()]));
        }
        let (got, _) = local(true, |c| {
            save(c, &file, LIMIT, write(b"%PDF-1.7", Ok(()))).map(drop)
        });
        assert_eq!((got, d.names().len()), (Err(Why::Stopped), 1));
        for name in ["Lab.pdf", "Lab (2).pdf"] {
            let (got, said) = local(false, |c| {
                let made = save(c, &file, LIMIT, write(b"%PDF-1.7", Ok(())))?;
                assert_eq!(made, d.0.join(name));
                assert_eq!(zone(&made), Some(3));
                Ok(())
            });
            assert_eq!(got, Ok(()));
            assert!(matches!(said[0], Reply::Temp(_)), "the shell can clean up");
        }
        assert_eq!(std::fs::read(&file).expect("original"), b"original");
    }
    type Call<T> = Result<T, HRESULT>;
    fn child(link: &Link, on: &IDispatch, name: PCWSTR, args: &[VARIANT]) -> Call<IDispatch> {
        IDispatch::try_from(&call(link, on, name, args)?).map_err(|e| e.code())
    }
    fn write_text(link: &Link, page: &IDispatch, what: &str) -> Call<()> {
        let shapes = object(link, page, w!("Shapes"))?;
        let at = [1, 40, 40, 600, 80].map(VARIANT::from);
        let shape = child(link, &shapes, w!("AddTextbox"), &at)?;
        let frame = object(link, &shape, w!("TextFrame"))?;
        let range = object(link, &frame, w!("TextRange"))?;
        put(link, &range, w!("Text"), what.into())
    }
    /// A new presentation without a window: one slide with a text box.
    fn deck(link: &Link, office_app: &IDispatch) -> Call<(IDispatch, IDispatch)> {
        put(link, office_app, w!("DisplayAlerts"), 1.into())?;
        let all = files(link, office_app, App::PowerPoint)?;
        let new = child(link, &all, w!("Add"), &[0.into()])?;
        let slides = object(link, &new, w!("Slides"))?;
        // 12 = an empty slide.
        let page = child(link, &slides, w!("Add"), &[1.into(), 12.into()])?;
        write_text(link, &page, "Glass test")?;
        Ok((new, page))
    }
    /// The samples, made and saved by Office's own automation.
    fn samples(link: &Link, app: App, d: &Path) -> Call<()> {
        let office_app = start(link, app).map_err(|_| E_FAIL)?;
        let save = |on: &IDispatch, name: &str, kind: i32| {
            let how = [text(&d.join(name)), kind.into()];
            call(link, on, w!("SaveAs"), &how).map(drop)
        };
        if app == App::Word {
            put(link, &office_app, w!("Visible"), false.into())?;
            put(link, &office_app, w!("DisplayAlerts"), 0.into())?;
            let all = files(link, &office_app, app)?;
            let new = child(link, &all, w!("Add"), &[])?;
            let body = object(link, &new, w!("Content"))?;
            put(link, &body, w!("Text"), "Glass test".into())?;
            for (name, kind) in [("a.docx", 16), ("b.doc", 0), ("c.rtf", 6), ("d.odt", 23)] {
                save(&new, name, kind)?;
            }
            call(link, &new, w!("Close"), &[0.into()])?;
        } else {
            let (new, page) = deck(link, &office_app)?;
            for (name, kind) in [("e.pptx", 24), ("f.ppt", 1), ("g.odp", 35)] {
                save(&new, name, kind)?;
            }
            call(link, &new, w!("Close"), &[])?;
            drop(page);
            // One that takes a while.
            let (new, page) = deck(link, &office_app)?;
            let shapes = object(link, &page, w!("Shapes"))?;
            let mut how = vec![text(&d.join("noise.jpg"))];
            how.extend([0, -1, 0, 100, 640, 400].map(VARIANT::from));
            call(link, &shapes, w!("AddPicture"), &how)?;
            for _ in 0..900 {
                call(link, &page, w!("Duplicate"), &[])?;
            }
            save(&new, "h.pptx", 24)?;
            call(link, &new, w!("Close"), &[])?;
        }
        quit(link, &office_app, app);
        Ok(())
    }
    fn none_run() -> bool {
        [App::Word, App::PowerPoint]
            .iter()
            .all(|a| running(a.exe()).expect("list").is_empty())
    }
    #[test]
    #[ignore = "starts the real Word and PowerPoint, hidden"]
    fn live_office_makes_a_pdf_and_leaves_nothing_behind() {
        use super::super::{picture, zip::tests::made};
        use std::sync::atomic::{AtomicBool, Ordering};
        assert!(none_run(), "Word or PowerPoint is open: not tested");
        let d = Dir::new("office-live");
        let noise =
            picture::tests::sample(1600, 1000, picture::Save::Jpeg(90), picture::tests::noise());
        std::fs::write(d.0.join("noise.jpg"), noise).expect("picture");
        let over = AtomicBool::new(false);
        let mut wrong = Vec::new();
        let seen = std::thread::scope(|s| {
            let look = s.spawn(|| {
                let mut seen = Vec::new();
                while !over.load(Ordering::Acquire) {
                    for app in [App::Word, App::PowerPoint] {
                        for (id, _) in running(app.exe()).expect("list") {
                            for w in windows_of(id) {
                                if !seen.contains(&w) {
                                    println!("WINDOW {app:?} {id} {w:?}");
                                    seen.push(w);
                                }
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                seen
            });
            live(&d, &mut wrong);
            over.store(true, Ordering::Release);
            look.join().expect("look")
        });
        println!("files: {:?}, windows: {seen:?}", d.names());
        assert!(wrong.is_empty() && seen.is_empty(), "{wrong:?}");
        assert!(none_run());

        fn live(d: &Dir, wrong: &mut Vec<String>) {
            for app in [App::Word, App::PowerPoint] {
                let dir = d.0.clone();
                let (end, _) = local(false, |c| {
                    let most = Duration::from_secs(120);
                    watch(c, Link::new(framed), most, PathBuf::new(), move |link| {
                        let _com = crate::status::Worker::new().expect("com");
                        samples(link, app, &dir).map_err(|e| {
                            println!("{app:?} sample: {e:?}");
                            Why::Broken
                        })
                    })
                });
                println!("{app:?} samples: {end:?}, none left {}", none_run());
                if end.is_err() || !none_run() {
                    wrong.push(format!("{app:?} samples"));
                    return;
                }
            }
            // With and without the internet mark.
            for name in ["a.docx", "e.pptx", "h.pptx"] {
                let mark = d.0.join(format!("{name}:Zone.Identifier"));
                std::fs::write(mark, b"ZoneId=3").expect("mark");
            }
            std::fs::copy(d.0.join("e.pptx"), d.0.join("i.pptx")).expect("copy");
            let _ = std::fs::remove_file(d.0.join("i.pptx:Zone.Identifier"));
            let mut one = |name: &str, alone: bool| {
                let file = d.0.join(name);
                let original = std::fs::read(&file).expect("original");
                let began = Instant::now();
                let (end, said) = local(false, |c| pdf(c, std::slice::from_ref(&file)));
                let pdf = made(&said);
                let bytes = pdf.as_ref().map(|p| std::fs::read(p).expect("pdf"));
                let skips: Vec<_> = said
                    .iter()
                    .filter(|r| matches!(r, Reply::Skip(_) | Reply::Free))
                    .collect();
                println!(
                    "{name}: {end:?} {skips:?}, {} ms, {:?} bytes",
                    began.elapsed().as_millis(),
                    bytes.as_ref().map(Vec::len)
                );
                if end != Ok(())
                    || !bytes.is_some_and(|b| b.starts_with(b"%PDF-"))
                    || pdf.is_none_or(|p| zone(&p) != zone(&file))
                    || std::fs::read(&file).expect("original") != original
                    || (alone && !none_run())
                {
                    wrong.push(name.into());
                }
            };
            for name in [
                "a.docx", "b.doc", "c.rtf", "d.odt", "e.pptx", "i.pptx", "f.ppt", "g.odp", "h.pptx",
            ] {
                one(name, true);
            }
            // PowerPoint runs already, with a presentation that is not saved.
            let _com = crate::status::Worker::new().expect("com");
            let link = Link::new(hidden);
            let theirs = start(&link, App::PowerPoint).expect("PowerPoint");
            let (work, _) = deck(&link, &theirs).expect("a presentation");
            put(&link, &theirs, w!("DisplayAlerts"), 2.into()).expect("setting");
            let settings = || {
                let all = files(&link, &theirs, App::PowerPoint).expect("all");
                (
                    number(&link, &all, w!("Count")),
                    number(&link, &theirs, w!("DisplayAlerts")),
                    number(&link, &theirs, w!("AutomationSecurity")),
                    number(&link, &work, w!("Saved")),
                    object(&link, &work, w!("Slides")).and_then(|s| number(&link, &s, w!("Count"))),
                    running(App::PowerPoint.exe()).expect("list").len(),
                )
            };
            let before = settings();
            one("e.pptx", false);
            let after = settings();
            println!("open before {before:?}, after {after:?}");
            // A long one there: only the waiting ends, then nothing of ours is left.
            let long = d.0.join("h.pptx");
            let from = long.clone();
            let names = d.names();
            let (end, _) = local(false, |c| {
                save(c, &long, TICK, move |l, to| {
                    super::work(l, App::PowerPoint, &from, to)
                })
                .map(drop)
            });
            let waited = Instant::now();
            settle();
            let late = settings();
            println!(
                "long one: {end:?}, then {} ms, {late:?}",
                waited.elapsed().as_millis()
            );
            if before != after || before != late || end.is_ok() || d.names() != names {
                wrong.push("PowerPoint was open".into());
            }
            // Nothing to save: no question may come up.
            put(&link, &theirs, w!("DisplayAlerts"), 1.into()).expect("setting");
            put(&link, &work, w!("Saved"), (-1).into()).expect("saved");
            call(&link, &work, w!("Close"), &[]).expect("close");
            quit(&link, &theirs, App::PowerPoint);
            drop((work, theirs));
            let own = link.state().own.take();
            if let Some(own) = own {
                own.end(Duration::from_secs(15), framed);
            }
        }
    }
}
