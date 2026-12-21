//! The running app (V1 `ModePicker.Main` and `Tray`): one instance, a worker thread that owns
//! core (every write goes through its queue), the tray icon, power / resume / AC and G-Helper
//! config events, the Games "Gaming" signal, the corner popups and the panel.
//! Nothing here logs app names, window titles or paths.
use super::card::{self, Card};
use super::look::{self, Frame, OUTER, Theme};
use super::*;
use crate::planner::{
    RunMode,
    ai::{self, Gemini, Live},
    check, plan as planner, scrub,
};
use crate::stats::{self, Hog, Os};
use crate::{core, hw};
use glass_ui::{Appear, Curve, Event as Ui_, Host, Input, Kind, MenuFocus, Motion, Preset, Ui};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Security::{Authorization::*, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES},
    Storage::FileSystem::*,
    System::{
        DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*, Power::*, Registry::*,
        Threading::*,
    },
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows::core::{GUID, HSTRING, PCWSTR, PWSTR, w};

pub type Result<T> = look::Result<T>;

mod advice;
mod more;
mod more2;

const WM_TRAY: u32 = WM_APP + 1;
/// The worker or a background job has something for the UI thread.
const WM_WAKE: u32 = WM_APP + 2;
const AC_SOURCE: GUID = GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548);
const BATTERY_PCT: GUID = GUID::from_u128(0xa7ad8041_b45a_4cae_87a3_eecbb468a9e1);
/// Glass's Games window sets these while a game runs (V2's own names, never V1's).
const GAME_START: &str = r"Local\ModePickerV2Gaming";
const GAME_STOP: &str = r"Local\ModePickerV2GamingStop";
/// Medium-integrity apps of this user may signal; SYSTEM and admins too (V1's descriptor).
const GAME_SDDL: &str = "D:(A;;0x100002;;;IU)(A;;GA;;;SY)(A;;GA;;;BA)S:(ML;;NW;;;ME)";

enum Msg {
    TrayLeft,
    TrayRight,
    Ac(bool),
    Percent(i32),
    Resume,
    Taskbar,
    EndSession,
    /// `--mode <slot>` forwarded by a second start.
    Mode(i32),
    /// Ctrl+Alt+N / T / F4 / S.
    Hotkey(i32),
}
thread_local! {
    static INBOX: RefCell<VecDeque<Msg>> = const { RefCell::new(VecDeque::new()) };
    static TASKBAR: Cell<u32> = const { Cell::new(0) };
    static MODE_MSG: Cell<u32> = const { Cell::new(0) };
    /// The worker's command line and its finished signal, for WM_ENDSESSION.
    static END: RefCell<Option<(mpsc::Sender<Cmd>, mpsc::Receiver<()>)>> = const { RefCell::new(None) };
}
fn push(m: Msg) {
    INBOX.with(|i| i.borrow_mut().push_back(m));
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match l.0 as u32 & 0xffff {
                WM_LBUTTONUP => push(Msg::TrayLeft),
                WM_RBUTTONUP => push(Msg::TrayRight),
                _ => {}
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            match w.0 as u32 {
                PBT_APMRESUMEAUTOMATIC => push(Msg::Resume),
                PBT_POWERSETTINGCHANGE => {
                    // SAFETY: for PBT_POWERSETTINGCHANGE Windows passes a POWERBROADCAST_SETTING
                    // valid for this call; both settings carry one DWORD.
                    let v = unsafe {
                        let s = l.0 as *const POWERBROADCAST_SETTING;
                        if s.is_null() || (*s).DataLength < 4 {
                            return LRESULT(1);
                        }
                        let v =
                            std::ptr::read_unaligned(std::ptr::addr_of!((*s).Data).cast::<u32>());
                        ((*s).PowerSetting, v)
                    };
                    if v.0 == AC_SOURCE {
                        push(Msg::Ac(v.1 == 0));
                    } else if v.0 == BATTERY_PCT {
                        push(Msg::Percent(v.1 as i32));
                    }
                }
                _ => {}
            }
            LRESULT(1)
        }
        WM_CLOSE if hw::preview_requested() => {
            push(Msg::EndSession);
            LRESULT(0)
        }
        WM_ENDSESSION if w.0 != 0 => {
            // Windows may end the process once this returns: let core restore first (up to 4 s).
            if let Some((tx, done)) = END.with(|e| e.borrow_mut().take()) {
                let _ = tx.send(Cmd::Event(Event::Exit));
                let _ = done.recv_timeout(Duration::from_secs(4));
            }
            push(Msg::EndSession);
            LRESULT(0)
        }
        m if m != 0 && m == TASKBAR.get() => {
            push(Msg::Taskbar);
            LRESULT(0)
        }
        m if m != 0 && m == MODE_MSG.get() => {
            push(Msg::Mode(w.0 as i32));
            LRESULT(0)
        }
        WM_HOTKEY => {
            push(Msg::Hotkey(w.0 as i32));
            LRESULT(0)
        }
        // SAFETY: default handling for our own window.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

/// The hidden window as a number, so other threads can wake the UI thread.
#[derive(Clone, Copy)]
struct Wake(isize);
impl Wake {
    fn now(self) {
        // SAFETY: posting a payload-free message to our own window; it may already be gone.
        unsafe {
            let _ = PostMessageW(Some(HWND(self.0 as *mut _)), WM_WAKE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Results of the planner's slow calls (run off the UI thread).
enum Back {
    Suggested(Option<planner::Suggestion>),
    Applied(planner::Applied, Vec<String>),
    /// Turbo or Silent, the result, apps asked to close, available MB before and after the trim.
    Tuned(bool, planner::Applied, usize, Option<(u64, u64)>),
    More(more::Done),
    Collected(check::Snapshot),
    Asked(Option<check::CheckResult>, Option<String>),
    Fixed(usize, check::FixOutcome, String),
    KeyTest(String),
    NoGHelper,
    /// The tray menu's pick (None: closed without one).
    Menu(super::tray_menu::Outcome),
}

/// The planner's hardware: core's worker for modes, GPU and charge; closing apps here.
struct Remote {
    tx: mpsc::Sender<Cmd>,
    preview: bool,
}
impl Remote {
    fn busy(&self) -> (bool, bool) {
        let (t, r) = mpsc::channel();
        if self.tx.send(Cmd::Busy(t)).is_err() {
            return (true, true);
        }
        r.recv_timeout(Duration::from_secs(10))
            .unwrap_or((true, true))
    }
}
impl planner::Hardware for Remote {
    fn game_running(&mut self) -> bool {
        self.busy().0
    }
    fn gpu_in_use(&mut self) -> bool {
        self.busy().1
    }
    fn apply(&mut self, a: &planner::Action) -> bool {
        if let planner::Action::Close(apps) = a {
            return !self.preview && close_apps(apps);
        }
        if let planner::Action::Refresh { hz, .. } = a {
            return crate::extras::os::set_refresh(
                crate::extras::os::Gate::new(!self.preview),
                *hz,
            );
        }
        let (t, r) = mpsc::channel();
        if self.tx.send(Cmd::Act(a.clone(), t)).is_err() {
            return false;
        }
        r.recv_timeout(Duration::from_secs(30)).unwrap_or(false)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Which {
    Panel,
    Popup,
}

struct Surface<'a> {
    host: Host<'a>,
    frame: Frame,
    input: Input,
    keys: Vec<usize>,
    hover: Option<usize>,
    focus: Option<MenuFocus>,
    /// Fading out; dropped once the close animation completes.
    closing: Option<glass_ui::Done>,
    /// The target held down (it scales on the Press spring until release).
    pressed: Option<usize>,
    /// The scrolling band the input follows (viewport and content keys).
    bound: Option<(usize, usize)>,
}
impl Surface<'_> {
    /// Hands the frame's scrolling band (a page taller than the screen) to the input, so the
    /// wheel scrolls it and clicks land on the moved rows; a new page starts at its top.
    fn bind_scroll(&mut self) -> Result<()> {
        let ids = self.frame.scroll.map(|s| (s.1, s.2));
        if ids != self.bound {
            self.input.viewport(&self.host, 0, None)?;
            self.bound = ids;
        }
        let top = self.frame.scroll.map_or(0, |s| s.0);
        self.input.viewport(&self.host, top, ids)?;
        Ok(())
    }
    /// Keyboard focus on a row out of view scrolls it in.
    fn scroll_to(&mut self, id: usize) -> Result<()> {
        let (Some((top, vp, _)), Some(hit)) = (
            self.frame.scroll,
            self.frame.hits.iter().find(|h| h.id == id),
        ) else {
            return Ok(());
        };
        let s = self.host.scale();
        let room = self.host.layer(vp)?.Size()?.Y;
        if let (Some(y), Some(sc)) = (hit.r[1].checked_sub(top), self.input.scroller()) {
            let y = y as f32 * s;
            let want = (y + hit.r[3] as f32 * s - room).min(y);
            sc.drag_to(sc.position()?.clamp(want, y))?;
        }
        Ok(())
    }
}

/// The panel rises 12 px in 280 ms on the Enter curve and leaves in 180 ms (Leave); the corner
/// popups do the same from above. Exits are about 2/3 of the entrance.
pub(super) const PANEL_IN: Appear = Appear {
    ms: 280.,
    delay: 0.,
    offset: [0., 12.],
    scale: 1.,
    curve: Curve::Enter,
};
pub(super) const PANEL_OUT: Appear = Appear {
    ms: 180.,
    offset: [0., 8.],
    curve: Curve::Leave,
    ..PANEL_IN
};
pub(super) const POPUP_IN: Appear = Appear {
    offset: [0., -12.],
    ..PANEL_IN
};
pub(super) const POPUP_OUT: Appear = Appear {
    ms: 180.,
    offset: [0., -8.],
    curve: Curve::Leave,
    ..PANEL_IN
};
/// The popup's countdown line runs whatever the animation settings: it tells time.
const COUNTDOWN: Motion = Motion {
    preset: Preset::Default,
    fade: false,
    live: true,
    instant: false,
    speed: 1.,
};

struct Popup<'a> {
    s: Surface<'a>,
    card: Card,
    shown: Instant,
    /// Time spent hovered (the countdown waits while the pointer is on it).
    paused: Duration,
    hovered_at: Option<Instant>,
    close_at: Option<Instant>,
    switching: Option<Switching>,
    secs: u64,
}
impl Popup<'_> {
    /// Until the seconds on the plan tiles change or the popup is due to close.
    fn due(&self, now: Instant) -> Duration {
        let close = self
            .close_at
            .map_or(Duration::from_secs(1), |c| c.saturating_duration_since(now));
        if self.switching.is_some() || self.hovered_at.is_some() {
            return close.min(Duration::from_secs(1));
        }
        let ms = (self.left(now).max(0.) * self.card.timeout_ms as f32) as u64;
        let step = ms % 1000;
        close.min(Duration::from_millis(step + 1))
    }
    /// Runs the countdown line on the compositor from where it is: towards empty over the time
    /// left, or held while hovered or switching.
    fn countdown(&self, now: Instant) {
        let left = self.left(now).clamp(0., 1.);
        let ms = if self.hovered_at.is_some() || self.switching.is_some() {
            0.
        } else {
            left * self.card.timeout_ms as f32
        };
        let to = if ms > 0. { 0. } else { left };
        let _ = self
            .s
            .host
            .ease(card::LINE, "Scale.X", to, ms, Curve::Linear, COUNTDOWN);
    }
    fn left(&self, now: Instant) -> f32 {
        let hovered = self.hovered_at.map_or(Duration::ZERO, |h| now - h);
        let ran = (now - self.shown).saturating_sub(self.paused + hovered);
        if self.switching.is_some() {
            return 1.;
        }
        1. - ran.as_millis() as f32 / self.card.timeout_ms.max(1) as f32
    }
}

struct App<'a> {
    ui: &'a Ui,
    hwnd: HWND,
    wake: Wake,
    preview: bool,
    /// V1 was running at start: V2 runs as preview.
    v1: bool,
    motion: Motion,
    tx: mpsc::Sender<Cmd>,
    replies: mpsc::Receiver<(Vec<Reply>, Status)>,
    back_tx: mpsc::Sender<Back>,
    back: mpsc::Receiver<Back>,
    sampler: stats::Sampler,
    gemini: Arc<Mutex<Gemini<Live>>>,
    model: Model,
    panel: Option<Surface<'a>>,
    popup: Option<Popup<'a>>,
    guard: TrayGuard,
    started: Instant,
    gpu_target: Option<i32>,
    icon: (HICON, String),
    stats_at: Instant,
    /// All outstanding resizes, including a return to Home inside a padded window.
    /// Trimming or parking before the last one lands can freeze the card mid-flight.
    settle: Vec<glass_ui::Done>,
    /// Liquid plan switch: when the blob's tail follows its lead edge.
    liquid: Option<Instant>,
    config_due: Option<Instant>,
    clear_switch: Option<Instant>,
    ac: Option<bool>,
    pct: Option<i32>,
    /// Warnings that came while a game held the screen, shown after it if still true.
    held: Vec<Notice>,
    quit: bool,
    more: more::More,
    advice: advice::Advice,
    /// When the working set was last given back with nothing on screen (None: something shown).
    trimmed: Option<Instant>,
    /// The closed panel's window, cloaked: the next open reuses it (no window or surface setup).
    parked: Option<(Host<'a>, Option<Instant>)>,
}

/// Starts the app. Returns when the user quits or Windows ends the session.
pub fn run() -> Result<()> {
    let v1 = v1_running();
    if v1 {
        // V1 drives the same G-Helper: V2 only watches. hw::Hw::live reads this.
        // SAFETY: set first thing in main, before any other thread exists.
        unsafe { std::env::set_var("MODEPICKER_PREVIEW", "1") };
    }
    let preview = hw::preview_requested();
    let args: Vec<String> = std::env::args().collect();
    if let Some(slot) = args
        .iter()
        .position(|a| a == "--mode")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<i32>().ok())
    {
        return if v1 {
            // V1 owns G-Helper while it runs: its own `--mode` does the switch.
            let ok = std::process::Command::new(V1_EXE)
                .args(["--mode", &slot.to_string()])
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                Ok(())
            } else {
                Err("V1 --mode failed".into())
            }
        } else if forward_mode(slot) {
            Ok(())
        } else {
            switch_and_exit(slot)
        };
    }
    let name = if preview {
        w!(r"Local\GlassV2.ModePicker.Preview")
    } else {
        w!(r"Local\GlassV2.ModePicker")
    };
    // SAFETY: a named mutex held for the process lifetime; only its existence is checked.
    let _single = unsafe {
        let h = CreateMutexW(None, false, name)?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return Ok(());
        }
        h
    };
    let ui = Ui::new()?;
    let hwnd = window(preview)?;
    let wake = Wake(hwnd.0 as isize);

    // The worker owns core::Picker: hw::picker is read-only under --preview.
    let (tx, rx) = mpsc::channel();
    let (out_tx, replies) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    END.with(|e| *e.borrow_mut() = Some((tx.clone(), done_rx)));
    let worker = std::thread::spawn(move || {
        let p = hw::picker(Arc::default());
        serve(
            p,
            rx,
            move |r, s| {
                let _ = out_tx.send((r, s));
                wake.now();
            },
            hw::now_ms,
        );
        let _ = done_tx.send(());
    });
    let sampler = stats::Sampler::start(
        stats::Windows::default(),
        Duration::from_secs(2),
        if preview {
            None
        } else {
            stats::default_store()
        },
    );
    let (back_tx, back) = mpsc::channel();
    let status = replies
        .recv_timeout(Duration::from_secs(10))
        .map(|(_, s)| s)
        .unwrap_or_default();
    let mut app = App {
        ui: &ui,
        hwnd,
        wake,
        preview,
        v1,
        motion: Motion::resolve(
            Preset::Default,
            "menus",
            |_| None,
            glass_ui::windows_motion().unwrap_or(true),
            false,
            false,
        ),
        tx,
        replies,
        back_tx,
        back,
        model: Model::new(status, sampler.snapshot(), hw::now_ms(), preview),
        sampler,
        gemini: Arc::new(Mutex::new(Gemini::new(Live::default()))),
        panel: None,
        popup: None,
        guard: TrayGuard::default(),
        started: Instant::now(),
        gpu_target: None,
        icon: (HICON::default(), String::new()),
        stats_at: Instant::now(),
        settle: Vec::new(),
        liquid: None,
        config_due: None,
        clear_switch: None,
        ac: None,
        pct: None,
        held: Vec::new(),
        quit: false,
        trimmed: None,
        parked: None,
        more: more::More::new(preview, wake),
        advice: advice::Advice::new(preview),
    };
    app.tray(NIM_ADD)?;
    look::load_glass();
    app.prewarm();
    app.more_start();
    app.advice_start();
    // SAFETY: registrations for our own window; Windows sends the current value once at once.
    unsafe {
        for g in [AC_SOURCE, BATTERY_PCT] {
            let _ =
                RegisterPowerSettingNotification(HANDLE(hwnd.0), &g, DEVICE_NOTIFY_WINDOW_HANDLE);
        }
    }
    // Never consume a pending game restore or request access to the live
    // elevated instance's named events while testing the read-only UI.
    let games = [
        event(game_signal(preview, GAME_START))?,
        event(game_signal(preview, GAME_STOP))?,
    ];
    let config = config_watch();
    if preview {
        // V1 --preview: show the plug or unplug popup once, with nothing changed.
        let n = if app.model.ac() {
            Notice::Plugged {
                limit_back: false,
                session: None,
            }
        } else {
            Notice::Unplugged
        };
        let _ = app.show_card(card::notice(&n, &app.model));
    }
    let mut signals = games.to_vec();
    if let Some(c) = config {
        signals.push(c);
    }
    while !app.quit {
        // CPU-driven motion (count-up, tray morph) steps once per composed frame.
        if app.cpu_motion() {
            let _ = super::art::wait_frame();
        }
        let timeout = app.timeout();
        let host = app
            .panel
            .as_ref()
            .map(|p| &p.host)
            .or(app.popup.as_ref().map(|p| &p.s.host));
        Input::wait_events(host, &signals, timeout)?;
        app.step(&signals, config)?;
        if app.panel.is_some() && !app.model.status.game {
            super::art::tick();
        } else {
            super::art::release();
        }
    }
    super::art::release();
    app.more_stop();
    let _ = app.tx.send(Cmd::Event(Event::Exit));
    let _ = worker.join();
    app.tray(NIM_DELETE)?;
    // SAFETY: our own handles, closed once at exit.
    unsafe {
        for g in games {
            let _ = CloseHandle(g);
        }
        if let Some(c) = config {
            let _ = FindCloseChangeNotification(c);
        }
        let _ = DestroyWindow(hwnd);
    }
    Ok(())
}

const CLASS: PCWSTR = w!("GlassV2.ModePicker");
const MODE_NAME: PCWSTR = w!("GlassV2.ModePicker.Mode");

/// V1 holds this mutex while it runs (ModePicker.cs Main). Access denied = V1 runs elevated.
fn v1_running() -> bool {
    // SAFETY: opens and closes a handle to a named mutex; nothing waits on it.
    match unsafe {
        OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE,
            false,
            w!(r"Local\GHelperModePicker"),
        )
    } {
        Ok(h) => {
            // SAFETY: the handle we just opened.
            let _ = unsafe { CloseHandle(h) };
            true
        }
        Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

/// Hands `--mode` to the instance already running (its worker owns every write); false if none.
fn forward_mode(slot: i32) -> bool {
    // SAFETY: finds our own hidden window by class and title and posts it a number.
    unsafe {
        let msg = RegisterWindowMessageW(MODE_NAME);
        msg != 0
            && FindWindowW(CLASS, w!("ModePicker V2"))
                .is_ok_and(|h| PostMessageW(Some(h), msg, WPARAM(slot as usize), LPARAM(0)).is_ok())
    }
}

const V1_EXE: &str = r"C:\Program Files\G14 Tools\ModePicker\ModePicker.exe";

/// V1 `--mode <slot>`: switch with the GPU that pairs with it, wait for G-Helper, exit.
/// The exit code is the truth: a timed-out or refused switch is a failure.
fn switch_and_exit(slot: i32) -> Result<()> {
    let mut p = hw::picker(Arc::default());
    let (id, _) = p.switch(slot);
    while let Some(d) = p.work(Duration::from_secs(1), hw::now_ms()) {
        if d.id == id {
            return if landed(d.outcome) {
                Ok(())
            } else {
                Err(format!("--mode {slot}: {:?}", d.outcome).into())
            };
        }
    }
    Err("--mode: no answer".into())
}

/// The plan reached G-Helper (a GPU part that needs a restart still counts).
fn landed(o: Outcome) -> bool {
    matches!(
        o,
        Outcome::Confirmed | Outcome::Already | Outcome::RestartNeeded
    )
}

fn window(preview: bool) -> Result<HWND> {
    // SAFETY: registers our class and creates a hidden top-level window (it must be top-level to
    // get TaskbarCreated and power broadcasts).
    unsafe {
        let module = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            // A preview must never intercept another process's live mode request.
            lpszClassName: if preview {
                w!("GlassV2.ModePicker.Preview")
            } else {
                CLASS
            },
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(windows::core::Error::from_thread().into());
        }
        TASKBAR.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        MODE_MSG.set(RegisterWindowMessageW(MODE_NAME));
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!("ModePicker V2"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(class.hInstance),
            None,
        )?;
        // `--mode` from a normal start still reaches an elevated instance.
        let _ = ChangeWindowMessageFilterEx(hwnd, MODE_MSG.get(), MSGFLT_ALLOW, None);
        // Elevated, Explorer's (medium) tray clicks and its restart broadcast are dropped
        // by UIPI unless allowed: the icon would do nothing, or vanish after Explorer restarts.
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_TRAY, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(hwnd, TASKBAR.get(), MSGFLT_ALLOW, None);
        Ok(hwnd)
    }
}

/// A manual-reset event other apps of this user can set (Glass's Games window). Manual: the
/// wait in Input::wait_events would swallow an auto-reset one before step() looks; step() resets.
fn game_signal(preview: bool, name: &str) -> Option<&str> {
    (!preview).then_some(name)
}
fn event(name: Option<&str>) -> Result<HANDLE> {
    // SAFETY: the descriptor lives until CreateEventW returns, then is freed once.
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &HSTRING::from(GAME_SDDL),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let name = name.map(HSTRING::from);
        let h = CreateEventW(
            Some(&sa),
            true,
            false,
            name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr())),
        );
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        Ok(h?)
    }
}

/// Whether a handle is signalled; `reset` clears a manual-reset event so it fires once.
fn fired(h: HANDLE, reset: bool) -> bool {
    // SAFETY: non-blocking check (and reset) of our own handle.
    unsafe {
        let on = WaitForSingleObject(h, 0) == WAIT_OBJECT_0;
        if on && reset {
            let _ = ResetEvent(h);
        }
        on
    }
}

/// G-Helper's folder, watched for its config being rewritten.
fn config_watch() -> Option<HANDLE> {
    let dir = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join("GHelper");
    // SAFETY: a change-notification handle on a folder, closed at exit.
    unsafe {
        FindFirstChangeNotificationW(
            &HSTRING::from(dir.as_os_str()),
            false,
            FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME,
        )
        .ok()
    }
}

/// Windows' app theme (V1 was dark only; V2 follows the setting).
fn light() -> bool {
    let mut v = 0u32;
    let mut n = 4u32;
    // SAFETY: reads one DWORD into a 4-byte buffer.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut v).cast()),
            Some(&mut n),
        )
    };
    r.is_ok() && v != 0
}

// Keep the cloaked HWND and device for the next open, but release the
// previous panel's textures once the quick-reopen window has passed.
pub(super) fn retire_panel(ui: &Ui, host: &mut Host<'_>) -> Result<()> {
    host.set_tree(glass_ui::Node::leaf(1, 1, glass_ui::Paint::Empty)?)?;
    ui.trim_unmounted();
    Ok(())
}

impl<'a> App<'a> {
    fn theme(&self) -> Theme {
        Theme::configured(light(), self.model.more.settings.feature("glass"))
    }
    fn mode_colour(&self) -> u32 {
        let s = &self.model.status;
        s.mode().map_or(0, |m| mode_look(mode_title(&s.name(m))).0)
    }

    fn timeout(&self) -> Duration {
        let mut t = Duration::from_millis(1000);
        let now = Instant::now();
        for d in [self.config_due, self.clear_switch, self.liquid]
            .into_iter()
            .flatten()
        {
            t = t.min(d.saturating_duration_since(now));
        }
        // Batches wake the loop when they complete; their safety net is the latest wait.
        let closing = [
            self.panel.as_ref().and_then(|p| p.closing.as_ref()),
            self.popup.as_ref().and_then(|p| p.s.closing.as_ref()),
        ];
        for b in closing.into_iter().flatten().chain(&self.settle) {
            t = t.min(b.left());
        }
        if let Some(p) = self.popup.as_ref().filter(|p| p.s.closing.is_none()) {
            t = t.min(p.due(now));
        }
        // Focus went to the taskbar: look again soon, in case it moves on (Start, another app).
        if self.panel_lost_focus() {
            t = t.min(Duration::from_millis(100));
        }
        if let Some(d) = self.more_timeout() {
            t = t.min(d);
        }
        t
    }

    fn panel_lost_focus(&self) -> bool {
        self.panel
            .as_ref()
            .and_then(|p| p.focus.as_ref())
            .is_some_and(MenuFocus::lost)
    }

    fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    fn step(&mut self, signals: &[HANDLE], config: Option<HANDLE>) -> Result<()> {
        while let Some((w, e)) = self.pump()? {
            let _ = self.on_ui(w, e);
        }
        // A click outside closes the panel (V1). Not when the taskbar took focus: that may be
        // the press on our own icon, whose click toggles it below.
        if self.panel_lost_focus() && !taskbar_foreground() {
            self.guard
                .blurred(self.started.elapsed().as_millis() as u64);
            self.close_panel();
        }
        let msgs: Vec<Msg> = INBOX.with(|i| i.borrow_mut().drain(..).collect());
        for m in msgs {
            let _ = self.on_msg(m);
        }
        for (i, h) in signals.iter().enumerate() {
            if !fired(*h, i < 2) {
                continue;
            }
            match i {
                0 => self.send(Cmd::Event(Event::GameStart)),
                1 => self.send(Cmd::Event(Event::GameStop)),
                _ => {
                    if let Some(c) = config {
                        // SAFETY: re-arms our own change notification.
                        let _ = unsafe { FindNextChangeNotification(c) };
                    }
                    // G-Helper writes in bursts: wait for it to settle (V1: 800 ms).
                    self.config_due = Some(Instant::now() + Duration::from_millis(800));
                }
            }
        }
        while let Ok((r, s)) = self.replies.try_recv() {
            // A paired plan completion redraws in finish_switch after the
            // Active tag and outcome are final. Avoid rebuilding the entire
            // home page once more with the intermediate switching state.
            let completes_panel = matches!(r.as_slice(),
                [Reply::Queued { id, .. }, Reply::Done(d)] if *id == d.id)
                && self.popup.as_ref().is_none_or(|p| p.switching.is_none())
                && self
                    .model
                    .switching
                    .as_ref()
                    .is_some_and(|sw| sw.id.is_none());
            self.on_status(s, !completes_panel);
            for r in r {
                let _ = self.on_reply(r);
            }
        }
        while let Ok(b) = self.back.try_recv() {
            let _ = self.on_back(b);
        }
        let _ = self.more_step();
        let _ = self.more_tick();
        let _ = self.advice_step();
        let r = self.timers();
        self.trim_when_idle();
        r
    }

    /// V1 parity: with nothing on screen the working set goes back to Windows (idle under
    /// 15 MB, not 25-50), again every 5 minutes as idle work regrows it. The next open faults
    /// its pages back from the standby list (proof: ui::tests::open_after_trim).
    fn trim_when_idle(&mut self) {
        let shown = self.panel.is_some()
            || self.popup.is_some()
            || super::note::showing()
            || super::palette::showing();
        if !shown
            && let Some((host, since)) = self.parked.as_mut()
            && since
                .is_some_and(|t| t.elapsed() >= Duration::from_secs(glass_sys::memory::QUIET_SECS))
        {
            *since = None;
            if retire_panel(self.ui, host).is_err() {
                self.parked = None;
            }
        }
        if shown {
            self.trimmed = None;
        } else if self
            .trimmed
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(300))
        {
            crate::extras::os::trim_self();
            self.trimmed = Some(Instant::now());
        }
    }

    fn pump(&mut self) -> Result<Option<(Which, Ui_)>> {
        let mut list: Vec<(&mut Input, &mut Host<'a>, &[usize])> = Vec::new();
        let mut which = Vec::new();
        if let Some(p) = self.panel.as_mut().filter(|p| p.closing.is_none()) {
            list.push((&mut p.input, &mut p.host, &p.keys));
            which.push(Which::Panel);
        }
        if let Some(p) = self.popup.as_mut().filter(|p| p.s.closing.is_none()) {
            list.push((&mut p.s.input, &mut p.s.host, &p.s.keys));
            which.push(Which::Popup);
        }
        Ok(Input::pump(&mut list)?.map(|(i, e)| (which[i], e)))
    }

    fn timers(&mut self) -> Result<()> {
        let now = Instant::now();
        if self.config_due.is_some_and(|d| now >= d) {
            self.config_due = None;
            self.send(Cmd::Event(Event::ConfigChanged));
        }
        if settled(&mut self.settle) {
            self.trim_panel()?;
        }
        if self.liquid.is_some_and(|d| now >= d) {
            self.liquid = None;
            self.liquid_tail()?;
        }
        if self.clear_switch.is_some_and(|d| now >= d) {
            self.clear_switch = None;
            self.model.switching = None;
            self.redraw_panel()?;
        }
        if self
            .panel
            .as_ref()
            .is_some_and(|p| p.closing.as_ref().is_some_and(glass_ui::Done::finished))
            && let Some(p) = self.panel.take()
        {
            // Not in a game: a game gets our graphics memory back (on_status drops it). Not
            // while a page change still moves the plate either: the next open would freeze it.
            let moving = !std::mem::take(&mut self.settle).is_empty();
            if !self.model.status.game && !moving {
                super::art::release();
                p.host.park();
                self.ui.trim_idle();
                self.parked = Some((p.host, Some(Instant::now())));
            } else {
                super::art::release();
            }
        }
        if self
            .popup
            .as_ref()
            .is_some_and(|p| p.s.closing.as_ref().is_some_and(glass_ui::Done::finished))
        {
            self.popup = None;
        }
        // Fresh stats every 2 s: the tray tip and an open panel follow them.
        if now - self.stats_at >= Duration::from_secs(2) {
            self.stats_at = now;
            let before = stat_cells(&self.model);
            self.model.stats = self.sampler.snapshot();
            self.model.now_ms = hw::now_ms();
            if self.panel.is_some() {
                self.count_from(Some(before));
            }
            let _ = self.tray(NIM_MODIFY);
            if self.panel.as_ref().is_some_and(|p| p.closing.is_none()) {
                self.redraw_panel()?;
            }
            self.maybe_suggest();
            self.show_held()?;
        }
        // The popup's countdown (its line runs on the compositor, see `countdown`).
        let mut close = false;
        let mut redraw = false;
        let popup_ui = self.ui;
        let mut ran_out = None;
        if let Some(p) = self.popup.as_mut().filter(|p| p.s.closing.is_none()) {
            // A popup redraw, capture change or another overlay may swallow
            // WM_MOUSELEAVE. Reconcile the held countdown on its normal tick.
            if let Some(at) = p.hovered_at {
                let mut cursor = POINT::default();
                // SAFETY: read-only pointer hit test against our popup only.
                let outside = unsafe {
                    GetCursorPos(&mut cursor).is_ok() && WindowFromPoint(cursor) != p.s.host.hwnd()
                };
                if outside {
                    p.paused += now.saturating_duration_since(at);
                    p.hovered_at = None;
                    p.s.hover = None;
                    p.countdown(now);
                    redraw = true;
                }
            }
            let left = p.left(now);
            if left <= 0. {
                ran_out = Some(p.card.group);
            }
            let secs = (left.max(0.) * p.card.timeout_ms as f32 / 1000.).ceil() as u64;
            if secs != p.secs && p.switching.is_none() {
                p.secs = secs;
                if p.card.tiles.is_some() {
                    redraw = true;
                } else {
                    let label = card::countdown_label(
                        popup_ui,
                        Theme::new(light()),
                        p.hovered_at.is_some(),
                        secs,
                    )?;
                    redraw |= p.s.host.replace(card::TIME, label).is_err();
                }
            }
            close = left <= 0. || p.close_at.is_some_and(|c| now >= c);
        }
        if close {
            self.dismiss();
            if let Some(g) = ran_out {
                self.more_timed_out(g);
            }
        } else if redraw {
            self.redraw_popup()?;
        }
        Ok(())
    }

    // ---- Tray ----

    fn tray(&mut self, op: NOTIFY_ICON_MESSAGE) -> Result<()> {
        let s = &self.model.status;
        let mode = s.mode().map(|m| mode_title(&s.name(m)).to_owned());
        let x = &self.model.more;
        let awake = x.awake.is_some() || x.v2.awake.is_some() || x.v2.awake_auto.is_some();
        let key = format!("{mode:?}{}{awake}", s.held());
        if op != NIM_DELETE && (self.icon.0.is_invalid() || self.icon.1 != key) {
            let (colour, glyph) = mode_look(mode.as_deref().unwrap_or(""));
            // V1: a white dot while the limit is held at 100 %, amber while staying awake.
            let dot = if s.held() {
                Some(0xffff_ffff)
            } else if awake {
                Some(look::AMBER)
            } else {
                None
            };
            let new = make_icon(self.ui, colour, glyph, dot, 1., 0.)?;
            let to = (colour, glyph, dot);
            // The morph plays for a new mode (not a dot), on a tray icon that is already there.
            if let Some(from) = self.more.look.filter(|f| (f.0, f.1) != (colour, glyph))
                && op == NIM_MODIFY
                && !self.icon.0.is_invalid()
                && self.more.tray_motion.live
            {
                let speed = self.more.tray_motion.speed.max(0.5);
                self.more.morph = Some((Instant::now(), from, to, 400. / speed));
                self.more.morph_frame = None;
            }
            self.more.look = Some(to);
            // SAFETY: our own previous icon, no longer used once replaced.
            unsafe {
                if !self.icon.0.is_invalid() {
                    let _ = DestroyIcon(self.icon.0);
                }
            }
            self.icon = (new, key);
        }
        let mut tip = mode.unwrap_or_else(|| "G-Helper unavailable".into());
        if let Some(p) = self.model.percent() {
            tip += &format!("{DOT}{p}%");
        }
        if let Some(t) = self.model.stats.cpu_temp_c {
            tip += &format!("{DOT}CPU {}°C", t.value);
        }
        if s.trip {
            tip += &format!("{DOT}trip charge");
        } else if s.calib > 0 {
            tip += &format!("{DOT}calibrating");
        }
        if awake {
            tip += &format!("{DOT}staying awake");
        }
        if self.preview {
            tip += &format!("{DOT}preview");
        }
        if self.v1 {
            tip += &format!("{DOT}V1 running");
        }
        let mut d = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            // A morph frame while one plays.
            hIcon: if self.more.frame.is_invalid() {
                self.icon.0
            } else {
                self.more.frame
            },
            ..Default::default()
        };
        for (i, c) in tip.encode_utf16().take(63).enumerate() {
            d.szTip[i] = c;
        }
        // SAFETY: a fully initialised NOTIFYICONDATAW for our own window.
        unsafe {
            // An add at sign-in can come before the tray is ready (and no TaskbarCreated
            // follows): the 2 s refresh then finds no icon to modify, so add it again.
            if !Shell_NotifyIconW(op, &d).as_bool() && op == NIM_MODIFY {
                let _ = Shell_NotifyIconW(NIM_ADD, &d);
            }
        }
        Ok(())
    }

    /// V1's styled tray menu (tray_menu.rs) at the pointer, on its own thread; the pick comes
    /// back as `Back::Menu`.
    fn menu(&mut self) -> Result<()> {
        if self.in_game() {
            return Ok(());
        }
        let mut head = self.model.friendly();
        if let Some(p) = self.model.percent() {
            head = format!("{head}{DOT}{p}%");
        }
        self.more_motion();
        let mut p = POINT::default();
        // SAFETY: writes one local POINT.
        unsafe { GetCursorPos(&mut p)? };
        let (back, wake) = (self.back_tx.clone(), self.wake);
        let theme = self.theme();
        if !super::tray_menu::open(head, theme, [p.x, p.y], self.motion, move |pick| {
            let _ = back.send(Back::Menu(pick));
            wake.now();
        }) {
            self.more.store.log("tray_menu_thread", 0);
            let pick = self.plain_menu()?;
            self.menu_pick(pick)?;
        }
        Ok(())
    }

    /// The plain Windows menu (V2's first one): right-click never does nothing when the styled
    /// one can't open.
    fn plain_menu(&mut self) -> Result<Option<super::tray_menu::Pick>> {
        use super::tray_menu::Pick;
        let head = format!("ModePicker{DOT}{}", self.model.friendly());
        // SAFETY: a menu we create, show modally for our own window and destroy.
        let cmd = unsafe {
            let m = CreatePopupMenu()?;
            AppendMenuW(m, MF_STRING | MF_GRAYED, 0, &HSTRING::from(head))?;
            AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null())?;
            AppendMenuW(m, MF_STRING, 1, w!("Open control panel"))?;
            AppendMenuW(m, MF_STRING, 4, w!("Settings"))?;
            AppendMenuW(m, MF_STRING, 2, w!("Open G-Helper"))?;
            AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null())?;
            AppendMenuW(m, MF_STRING, 3, w!("Quit mode picker"))?;
            let mut p = POINT::default();
            GetCursorPos(&mut p)?;
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(
                m,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                p.x,
                p.y,
                None,
                self.hwnd,
                None,
            );
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(m);
            cmd.0
        };
        Ok(match cmd {
            1 => Some(Pick::Panel),
            2 => Some(Pick::GHelper),
            3 => Some(Pick::Quit),
            4 => Some(Pick::Settings),
            _ => None,
        })
    }

    fn menu_pick(&mut self, pick: Option<super::tray_menu::Pick>) -> Result<()> {
        use super::tray_menu::Pick;
        match pick {
            Some(Pick::Panel) => self.open_panel()?,
            Some(Pick::GHelper) => self.act(Act::GHelper)?,
            Some(Pick::Quit) => self.quit = true,
            Some(Pick::Settings) => {
                self.open_panel()?;
                self.show_view(View::Alerts)?;
            }
            None => {}
        }
        Ok(())
    }

    fn on_msg(&mut self, m: Msg) -> Result<()> {
        let now = self.started.elapsed().as_millis() as u64;
        match m {
            Msg::TrayLeft => {
                let open = self.panel.as_ref().is_some_and(|p| p.closing.is_none());
                match self.guard.click(now, open) {
                    TrayClick::Close => self.close_panel(),
                    TrayClick::Open => {
                        // Reverse a closing Home in place. A moving subpage
                        // still needs a clean tree to avoid stranding its plate.
                        if self.model.view != View::Home || !self.settle.is_empty() {
                            self.panel = None;
                        }
                        self.open_panel()?
                    }
                    TrayClick::Ignore => {}
                }
            }
            Msg::TrayRight => self.menu()?,
            Msg::Taskbar => {
                self.icon.1.clear();
                self.tray(NIM_ADD)?;
            }
            Msg::Ac(ac) => {
                if self.ac.is_some_and(|a| a != ac) {
                    self.send(Cmd::Event(Event::Ac(ac)));
                }
                self.ac = Some(ac);
            }
            Msg::Percent(p) => {
                if let Some(old) = self.pct.filter(|o| *o != p) {
                    self.send(Cmd::Event(Event::Percent(old, p)));
                }
                self.pct = Some(p);
            }
            Msg::Resume => {
                self.send(Cmd::Event(Event::Resume));
                self.more_resume();
            }
            Msg::EndSession => self.quit = true,
            Msg::Mode(slot) => self.send(Cmd::Mode(slot)),
            Msg::Hotkey(id) => self.hotkey(id)?,
        }
        Ok(())
    }

    // ---- Worker answers ----

    fn on_status(&mut self, s: Status, redraw: bool) {
        let new_mode = s.mode() != self.model.status.mode();
        let changed = new_mode || s.held() != self.model.status.held();
        // Power source or a game changed: the animation settings resolve again (battery-simple,
        // games pause them).
        let supply_changed = s.ac != self.model.status.ac;
        let power = supply_changed || s.game != self.model.status.game;
        if s.game {
            self.parked = None;
        }
        if let Some(m) = s.mode() {
            self.sampler.set_mode(m);
        }
        self.model.status = s;
        if changed {
            let _ = self.tray(NIM_MODIFY);
        }
        if new_mode && let Some(m) = self.model.status.mode() {
            let c = self.mode_colour();
            self.more_mode(m, c);
        }
        if power {
            self.resolve_motion(supply_changed);
        }
        if redraw {
            let _ = self.redraw_panel();
        }
        if self.model.status.game && self.panel.is_none() {
            super::art::release();
        }
    }

    fn on_reply(&mut self, r: Reply) -> Result<()> {
        match r {
            Reply::Queued { id, screen } => {
                if let Some(s) = self.switching_mut().filter(|s| s.id.is_none()) {
                    s.id = Some(id);
                    if screen {
                        s.line += &format!("{DOT}RTX left on: a screen uses it");
                    }
                }
            }
            Reply::Unavailable => {
                if let Some(s) = self.switching_mut() {
                    s.line = "G-Helper unavailable".into();
                    s.done = true;
                }
                self.finish_switch(false)?;
            }
            Reply::Done(d) => {
                let mine = self.switching_mut().is_some_and(|s| s.id == Some(d.id));
                if d.request.mode.is_some()
                    && matches!(d.outcome, core::Outcome::Confirmed | core::Outcome::Already)
                {
                    let low = mine
                        && self
                            .switching_mut()
                            .is_some_and(|s| s.plan == core::Plan::LowPowerCharging);
                    self.plan_side(low);
                }
                if mine {
                    let status = self.model.status.clone();
                    let mut ok = false;
                    if let Some(s) = self.switching_mut() {
                        let (mut line, good) = result_line(plan_title(s.plan), &d, &status);
                        // A held RTX may legally leave a power-only switch.
                        // Never imply that Eco was applied in that case.
                        if good
                            && matches!(
                                s.plan,
                                core::Plan::Silent
                                    | core::Plan::LowPowerCharging
                                    | core::Plan::MaxBattery
                            )
                            && status.gpu() != core::ECO
                        {
                            line = format!("{}{DOT}Eco skipped, GPU unchanged", plan_title(s.plan));
                        }
                        (s.line, s.done, s.ok) = (line, true, good);
                        ok = good;
                    }
                    self.finish_switch(ok)?;
                } else if d.request.mode.is_none() && d.request.gpu.is_some() {
                    self.gpu_done(&d)?;
                }
            }
            Reply::Gpu { target, step, apps } => {
                self.gpu_target = Some(target);
                if let Some(c) = card::gpu(step, target, &apps) {
                    self.show_card(c)?;
                }
            }
            Reply::Limit(r) => self.show_card(card::limit(&r))?,
            Reply::Trip { on, ok } => {
                let c = card::trip(&self.model, on, ok);
                self.show_card(c)?;
            }
            Reply::Notice(n) => self.notice(n)?,
        }
        Ok(())
    }

    /// Corner popups never cover a game (V1 Defer / ClearAlert): plug and unplug ones are stale
    /// by the end and dropped; warnings wait for it to end and show then if still true.
    fn notice(&mut self, n: Notice) -> Result<()> {
        self.more_notice(&n);
        let group = notice_group(&n);
        // Settings › Alerts: "Plug / unplug popup" and "Battery warnings".
        let feature = match group {
            "source" => "plug",
            "battery" => "battery",
            _ => "",
        };
        if !feature.is_empty() && !self.model.more.settings.feature(feature) {
            return Ok(());
        }
        if group == "source" {
            self.held.clear(); // a power change makes held warnings stale
        } else {
            self.held.retain(|h| notice_group(h) != group);
        }
        if !self.in_game() {
            return self.show_card(card::notice(&n, &self.model));
        }
        if group != "source" {
            self.held.push(n);
        }
        Ok(())
    }

    fn in_game(&self) -> bool {
        self.model.status.game || hw::game_screen()
    }

    /// A held warning, once the game is gone and nothing else is showing.
    fn show_held(&mut self) -> Result<()> {
        if self.held.is_empty() || self.popup.is_some() || self.in_game() {
            return Ok(());
        }
        let n = self.held.remove(0);
        match after_game(n, self.model.ac(), self.model.percent().map(i32::from)) {
            Some(n) => self.show_card(card::notice(&n, &self.model)),
            None => Ok(()),
        }
    }

    fn gpu_done(&mut self, d: &core::Done) -> Result<()> {
        let name = |g: Option<i32>| match g {
            Some(core::ECO) => "Eco",
            Some(core::ULTIMATE) => "Ultimate",
            _ => "Standard",
        };
        let g = d.request.gpu;
        let c = match d.outcome {
            Outcome::RestartNeeded => card::restart(g),
            Outcome::Blocked if g == Some(core::ECO) && !self.model.status.game => {
                card::screen_block()
            }
            Outcome::Blocked => card::game_block(),
            Outcome::Confirmed | Outcome::Already => Card::info(
                format!("GPU MODE{DOT}{}", name(g).to_uppercase()),
                format!("{} is on", name(g)),
                vec![card::ok("G-Helper confirmed")],
            ),
            Outcome::Failed(core::Fault::Preview) => Card::info(
                "GPU MODE",
                format!("Preview{DOT}nothing changed"),
                vec![card::ok("Preview mode never changes the GPU")],
            ),
            _ => Card::info(
                "GPU MODE",
                "No confirmation",
                vec![card::ok(format!("G-Helper didn't confirm {}", name(g)))],
            ),
        };
        self.show_card(c)
    }

    fn switching_mut(&mut self) -> Option<&mut Switching> {
        match self.popup.as_mut().and_then(|p| p.switching.as_mut()) {
            Some(s) => Some(s),
            None => self.model.switching.as_mut(),
        }
    }

    /// V1: the popup closes 1.6 s after a confirmed pick, 5 s after a failed one; the panel's
    /// footer goes back to normal after a while.
    fn finish_switch(&mut self, ok: bool) -> Result<()> {
        let now = Instant::now();
        if let Some(p) = self.popup.as_mut().filter(|p| p.switching.is_some()) {
            p.close_at = Some(now + Duration::from_millis(if ok { 1600 } else { 5000 }));
            self.redraw_popup()?;
        } else if self.model.switching.is_some() {
            self.clear_switch = Some(now + Duration::from_secs(if ok { 4 } else { 8 }));
            self.redraw_panel()?;
        }
        Ok(())
    }

    // ---- Clicks ----

    fn on_ui(&mut self, w: Which, e: Ui_) -> Result<()> {
        match e {
            Ui_::Hover(h) => self.hover(w, h),
            Ui_::Focus(id) => {
                if let Some(p) = self.panel.as_mut().filter(|_| w == Which::Panel) {
                    p.scroll_to(id)?;
                }
                self.hover(w, Some(id))
            }
            Ui_::Activate(id) => {
                self.press(w, None)?;
                self.slide_done(w)?;
                let act = match w {
                    Which::Panel => self.panel.as_ref().and_then(|p| p.frame.act(id)),
                    Which::Popup => self.popup.as_ref().and_then(|p| p.s.frame.act(id)),
                };
                match act {
                    Some(a) => self.act_from(a, w),
                    None => Ok(()),
                }
            }
            Ui_::Close => match w {
                Which::Panel if self.model.view != View::Home => {
                    self.show_view(self.model.view.back())
                }
                Which::Panel => {
                    self.close_panel();
                    Ok(())
                }
                Which::Popup => {
                    self.dismiss();
                    Ok(())
                }
            },
            Ui_::Character(c) if w == Which::Panel && self.model.view == View::Ask => {
                self.advice_key(c)
            }
            // Typing on the Notes page searches them.
            Ui_::Character(c) if w == Which::Panel && self.model.view == View::Notes => {
                self.note_char(c)
            }
            Ui_::Character(c) if w == Which::Panel && self.model.view == View::Home => {
                let ch = char::from_u32(u32::from(c)).unwrap_or(' ');
                if let Some(d) = ch.to_digit(10).filter(|d| *d >= 1) {
                    if let Some((p, _)) = self.model.plans().get(d as usize - 1) {
                        return self.act(Act::Plan(*p));
                    }
                } else if ch.eq_ignore_ascii_case(&'h') {
                    return self.show_view(View::History);
                }
                Ok(())
            }
            // Volume sliders follow the pointer and the wheel; other targets press down.
            Ui_::Press(id) => {
                self.press(w, Some(id))?;
                self.slide(w, id, None)
            }
            Ui_::Drag(id, ..) => self.slide(w, id, None),
            // Input reports Release after just 4 physical pixels of movement.
            // An X press ending on that same button is still a click at high DPI.
            Ui_::Release(id)
                if w == Which::Panel
                    && self
                        .panel
                        .as_ref()
                        .is_some_and(|p| p.frame.close_release(id, p.input.position())) =>
            {
                self.press(w, None)?;
                self.close_panel();
                Ok(())
            }
            Ui_::Release(_) | Ui_::Cancel => {
                self.press(w, None)?;
                self.slide_done(w)
            }
            // The wheel sets a volume slider under the pointer, else scrolls a long page.
            Ui_::Wheel(id, d) => {
                let motion = self.motion;
                if let Some(p) = self.panel.as_mut().filter(|_| w == Which::Panel)
                    && !matches!(p.frame.act(id), Some(Act::Volume(_)))
                {
                    let s = p.host.scale();
                    if let Some(sc) = p.input.scroller() {
                        sc.wheel(i32::from(d), d % 120 != 0, s, motion)?;
                    }
                    return Ok(());
                }
                self.slide(w, id, Some(d))
            }
            _ => Ok(()),
        }
    }

    /// Press feedback: the target scales down on the Press spring while held (0.96 rows,
    /// 0.94 tiles) and springs back on release; a toggle's knob stretches instead.
    fn press(&mut self, w: Which, id: Option<usize>) -> Result<()> {
        let motion = self.motion;
        let s = match w {
            Which::Panel => self.panel.as_mut(),
            Which::Popup => self.popup.as_mut().map(|p| &mut p.s),
        };
        let Some(s) = s.filter(|s| s.closing.is_none()) else {
            return Ok(());
        };
        if let Some(old) = s.pressed.take() {
            let _ = s.host.press(old, false, 1., motion);
        }
        let knob = |s: &Surface, id| s.frame.marks.knobs.iter().any(|k| k.0 == id);
        let was = self.model.motion.pressed.take();
        if let Some(id) = id
            && let Some(hit) = s.frame.hits.iter().find(|h| h.id == id)
        {
            if w == Which::Panel && knob(s, id) {
                self.model.motion.pressed = Some(id);
            } else if !matches!(hit.act, Act::Volume(_)) && !motion.instant {
                let depth = if hit.r[3] >= 70 { 0.94 } else { 0.96 };
                let _ = s.host.press(id, true, depth, motion);
                s.pressed = Some(id);
            }
        }
        if was != self.model.motion.pressed {
            // The held knob stretches on the Press spring.
            self.redraw_spring(Preset::Press)?;
        }
        Ok(())
    }

    fn hover(&mut self, w: Which, h: Option<usize>) -> Result<()> {
        match w {
            Which::Panel => {
                let (ui, t) = (self.ui, self.theme());
                if let Some(p) = self.panel.as_mut().filter(|p| p.hover != h) {
                    let old = std::mem::replace(&mut p.hover, h);
                    if tint_hover(p, old, h, self.motion) {
                        plan_hover(ui, t, p, old, h, self.motion);
                        return Ok(());
                    }
                    return self.redraw_panel();
                }
            }
            Which::Popup => {
                let now = Instant::now();
                if let Some(p) = self.popup.as_mut().filter(|p| p.s.hover != h) {
                    // The countdown waits while the pointer is on the popup.
                    match (p.hovered_at, h) {
                        (None, Some(_)) => {
                            p.hovered_at = Some(now);
                            p.countdown(now);
                        }
                        (Some(at), None) => {
                            p.paused += now - at;
                            p.hovered_at = None;
                            p.countdown(now);
                        }
                        _ => {}
                    }
                    let old = std::mem::replace(&mut p.s.hover, h);
                    if old.is_some() == h.is_some() && tint_hover(&p.s, old, h, self.motion) {
                        return Ok(());
                    }
                    return self.redraw_popup();
                }
            }
        }
        Ok(())
    }

    fn act_from(&mut self, a: Act, w: Which) -> Result<()> {
        // A plan picked on a plug/unplug popup is for that power source.
        if let (Which::Popup, Act::Plan(plan)) = (w, &a) {
            let Some(p) = self.popup.as_mut() else {
                return Ok(());
            };
            if p.switching.as_ref().is_some_and(|s| !s.done) {
                return Ok(());
            }
            let ac = p.card.tiles.as_ref().map_or(self.model.ac(), |t| t.ac);
            let last = self
                .model
                .status
                .mode()
                .map(|m| mode_title(&self.model.status.name(m)).to_owned());
            p.switching = Some(Switching {
                plan: *plan,
                id: None,
                line: pending_line(plan_title(*plan), last.as_deref()),
                done: false,
                ok: false,
            });
            // A missing worker reply must not pin the card indefinitely.
            // This only dismisses the view. It never retries a plan change.
            p.close_at = Some(Instant::now() + Duration::from_secs(30));
            p.countdown(Instant::now());
            self.send(Cmd::Plan(*plan, Some(ac)));
            return self.redraw_popup();
        }
        self.act(a)
    }

    fn act(&mut self, a: Act) -> Result<()> {
        if self.more_act(&a)? {
            return Ok(());
        }
        let m = &self.model;
        match a {
            Act::Close => self.close_panel(),
            Act::Back => self.show_view(m.view.back())?,
            Act::Open(v) => self.show_view(v)?,
            Act::GHelper => {
                self.close_panel();
                if !self.preview {
                    // It walks every process: off the UI thread, so the close fade stays smooth.
                    let (back, wake) = (self.back_tx.clone(), self.wake);
                    std::thread::spawn(move || {
                        if !open_ghelper() {
                            let _ = back.send(Back::NoGHelper);
                            wake.now();
                        }
                    });
                }
            }
            Act::Plan(p) => {
                // One request at a time (V1 ignored picks while one was pending).
                if m.switching.as_ref().is_some_and(|s| !s.done) {
                    return Ok(());
                }
                let last = m
                    .status
                    .mode()
                    .map(|x| mode_title(&m.status.name(x)).to_owned());
                let ac = m.ac();
                self.model.switching = Some(Switching {
                    plan: p,
                    id: None,
                    line: pending_line(plan_title(p), last.as_deref()),
                    done: false,
                    ok: false,
                });
                self.clear_switch = None;
                self.send(Cmd::Plan(p, Some(ac)));
                // Settings › Motion › Plan switch: its own switch and speed.
                let m = std::mem::replace(&mut self.motion, self.more.plan_motion);
                let r = self.redraw_panel();
                self.motion = m;
                r?;
            }
            Act::Gpu(g) => {
                if g != m.status.gpu() {
                    self.close_panel();
                    self.send(Cmd::Gpu(g));
                }
            }
            Act::GpuConfirm(g) => {
                self.dismiss();
                self.gpu_target = Some(g);
                self.send(Cmd::GpuConfirm(g));
            }
            Act::Limit(_) | Act::Trip(_) => {
                let c = command(&a, m);
                self.close_panel();
                if let Some(c) = c {
                    self.send(c);
                }
            }
            Act::CalibAsk => {
                let c = if m.status.calib > 0 {
                    card::calibration(m, m.status.calib)
                } else {
                    card::calib_confirm(m)
                };
                self.close_panel();
                self.show_card(c)?;
            }
            Act::CalibStart | Act::CalibCancel => {
                let c = command(&a, m);
                self.dismiss();
                if let Some(c) = c {
                    self.send(c);
                }
            }
            Act::Keep(name) => {
                let kept = &mut self.model.tune.kept;
                match kept.iter().position(|k| k.eq_ignore_ascii_case(&name)) {
                    Some(i) => {
                        kept.remove(i);
                    }
                    None => kept.push(name),
                }
                self.redraw_panel()?;
            }
            Act::Tune(perf) => {
                if m.status.game {
                    return self.show_card(card::game_block());
                }
                let names: Vec<String> = self
                    .tune_list(perf)
                    .iter()
                    .map(|h| h.label.clone())
                    .collect();
                let (over, head, desc) = if perf {
                    ("PERFORMANCE", "Free memory and go fast?", "Turbo")
                } else {
                    (
                        "BATTERY",
                        "Free memory and save power?",
                        "Silent, RTX off if no app uses it",
                    )
                };
                self.show_card(card::confirm_close(
                    over,
                    head,
                    &names,
                    "Do it",
                    desc,
                    Act::TuneRun(perf),
                ))?;
            }
            Act::TuneRun(perf) => {
                self.dismiss();
                self.run_tune(perf);
            }
            Act::ToggleStep(i) => {
                if let Some(s) = self
                    .model
                    .tune
                    .review
                    .as_mut()
                    .and_then(|p| p.steps.get_mut(i))
                    .filter(|s| s.can_apply())
                {
                    s.selected = !s.selected;
                }
                self.redraw_panel()?;
            }
            Act::ApplyAsk => {
                let Some(p) = &m.tune.review else {
                    return Ok(());
                };
                match p.closing() {
                    Some(apps) => {
                        let names: Vec<String> = apps.iter().map(|h| h.label.clone()).collect();
                        self.show_card(card::confirm_close(
                            "PLAN",
                            "Apply this plan?",
                            &names,
                            "Apply selected",
                            "Makes the selected changes",
                            Act::ApplyRun,
                        ))?;
                    }
                    None => self.act(Act::ApplyRun)?,
                }
            }
            Act::ApplyRun => {
                self.dismiss();
                self.apply_plan();
                self.redraw_panel()?;
            }
            Act::RunCheck => self.start_check()?,
            Act::Finding(i) => {
                self.model.tune.check.pick = Some(i);
                self.show_view(View::Finding)?;
            }
            Act::Source(uri) => {
                if uri.starts_with("https://") {
                    shell_open(&uri);
                }
            }
            Act::FixAsk => {
                if let Some(f) = self.finding() {
                    let (what, warn) = check::fix_info(&f);
                    self.show_card(card::fix_confirm(&what, &warn))?;
                }
            }
            Act::FixRun => {
                self.dismiss();
                self.run_fix();
            }
            Act::PasteKey => {
                self.model.tune.key_note = Some(self.paste_key());
                self.refresh_ai();
                self.redraw_panel()?;
            }
            Act::TestKey if self.preview => {
                self.model.tune.key_note = Some("Preview: Gemini off".into());
                self.redraw_panel()?;
            }
            Act::TestKey => {
                self.model.tune.key_note = Some("Testing…".into());
                let (g, back, wake) = (self.gemini.clone(), self.back_tx.clone(), self.wake);
                std::thread::spawn(move || {
                    let r = g
                        .lock()
                        .map_or_else(|_| "Test failed".into(), |mut g| g.test());
                    let _ = back.send(Back::KeyTest(r));
                    wake.now();
                });
                self.redraw_panel()?;
            }
            Act::RemoveKey => {
                self.model.tune.key_note = Some(if self.preview {
                    format!("Preview{DOT}the key stays")
                } else if ai::set_key(None) {
                    "Key removed".into()
                } else {
                    "Windows wouldn't remove it".into()
                });
                self.refresh_ai();
                self.redraw_panel()?;
            }
            Act::ShowSent => {
                if let Some(sn) = &m.tune.check.snap {
                    let file = std::env::temp_dir()
                        .join(format!("modepicker-snapshot-{}.txt", hw::now_ms()));
                    if std::fs::write(&file, &sn.text).is_ok() {
                        shell_open(&file.to_string_lossy());
                        // The editor has read it by then: what was sent doesn't stay in %TEMP%.
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_secs(20));
                            let _ = std::fs::remove_file(file);
                        });
                    }
                }
            }
            Act::PickRun(i) => {
                self.model.run_pick = Some(i);
                self.redraw_panel()?;
            }
            Act::Dismiss => self.dismiss(),
            Act::Ai(t) => self.advice_tap(t)?,
            // The extras' own (handled by more_act above).
            _ => {}
        }
        Ok(())
    }

    /// Never waits on Gemini: a background call holds it for up to 45 s, so a busy lock keeps
    /// the last values (each call's answer refreshes them again).
    fn refresh_ai(&mut self) {
        let t = &mut self.model.tune;
        t.key_saved = ai::key_saved();
        if self.preview {
            (t.ai_off, t.paused) = (Some(ai::Problem::Preview), false);
        } else if let Ok(g) = self.gemini.try_lock() {
            t.ai_off = g.unavailable();
            t.paused = g.paused();
        }
    }

    /// V1 PasteKey: the key from the clipboard, checked, saved, then the clipboard cleared.
    fn paste_key(&self) -> String {
        if self.preview {
            return format!("Preview{DOT}the key isn't saved");
        }
        let text = clipboard(self.hwnd).unwrap_or_default();
        let text = text.trim().trim_matches([
            '"', '\'', ' ', '`', '\u{201c}', '\u{201d}', '\u{2018}', '\u{2019}',
        ]);
        if text.is_empty() {
            return "The clipboard is empty: copy the key first".into();
        }
        if text.chars().any(char::is_whitespace) {
            return "That has spaces or several lines: copy just the key".into();
        }
        if !scrub::looks_like_key(text) {
            return format!(
                "That doesn't look like a key ({} characters)",
                text.chars().count()
            );
        }
        if !ai::set_key(Some(text)) {
            return "Windows wouldn't save it".into();
        }
        // SAFETY: clears the clipboard we just read from, through our own window.
        unsafe {
            if OpenClipboard(Some(self.hwnd)).is_ok() {
                let _ = EmptyClipboard();
                let _ = CloseClipboard();
            }
        }
        "Saved. Tap Test the key to check it".into()
    }

    fn finding(&self) -> Option<check::Finding> {
        let ck = &self.model.tune.check;
        ck.result.as_ref()?.findings.get(ck.pick?).cloned()
    }

    fn run_mode(&self) -> RunMode {
        if self.preview {
            RunMode::Preview
        } else {
            RunMode::Live
        }
    }

    fn tune_list(&self, perf: bool) -> Vec<Hog> {
        let Some(apps) = self.model.stats.apps.as_ref() else {
            return Vec::new();
        };
        let mach = machine(&self.model, &active_app());
        let from = if perf {
            &apps.value.memory
        } else {
            &apps.value.cpu
        };
        planner::closeable(&mach, from, perf, 6, false)
    }

    /// V1 RunTune: Turbo (or Silent, Eco if nothing is on the RTX), then ask the apps to close.
    fn run_tune(&mut self, perf: bool) {
        let go = self.tune_list(perf);
        let n = go.len();
        let mut steps = vec![planner::Step {
            title: if perf { "Turbo" } else { "Silent" }.into(),
            why: String::new(),
            action: Some(planner::Action::Mode(if perf {
                core::TURBO
            } else {
                core::SILENT
            })),
            selected: true,
        }];
        if self.model.status.gpu() != core::ULTIMATE {
            steps.push(planner::Step {
                title: "GPU".into(),
                why: String::new(),
                action: Some(planner::Action::Gpu { eco: !perf }),
                selected: true,
            });
        }
        if n > 0 {
            steps.push(planner::Step {
                title: "Close apps".into(),
                why: String::new(),
                action: Some(planner::Action::Close(go)),
                selected: true,
            });
        }
        let plan = planner::Plan { steps };
        let mut hwr = Remote {
            tx: self.tx.clone(),
            preview: self.preview,
        };
        let (run, back, wake) = (self.run_mode(), self.back_tx.clone(), self.wake);
        let gate = crate::extras::os::Gate::new(!self.preview);
        std::thread::spawn(move || {
            let r = planner::apply(&plan, run, &mut hwr, Duration::from_millis(500));
            // V1 CloseAndFree: once the apps had time to close, page out the rest (not the
            // app in front) and report what came free.
            let freed = (n > 0 && matches!(r, planner::Applied::Done(_)))
                .then(|| {
                    std::thread::sleep(Duration::from_secs(3));
                    let front = crate::extras::os::front_window().map(|w| w.1);
                    crate::extras::os::trim_memory(gate, front)
                })
                .flatten();
            let _ = back.send(Back::Tuned(perf, r, n, freed));
            wake.now();
        });
    }

    fn apply_plan(&mut self) {
        if self.model.status.game {
            let _ = self.show_card(card::game_block());
            return;
        }
        let Some(plan) = self.model.tune.take_review() else {
            return;
        };
        let titles: Vec<String> = plan.steps.iter().map(|s| s.title.clone()).collect();
        let mut hwr = Remote {
            tx: self.tx.clone(),
            preview: self.preview,
        };
        let (run, back, wake) = (self.run_mode(), self.back_tx.clone(), self.wake);
        std::thread::spawn(move || {
            let r = planner::apply(&plan, run, &mut hwr, Duration::from_millis(500));
            let _ = back.send(Back::Applied(r, titles));
            wake.now();
        });
    }

    /// The plan page asks once the apps are measured (V1 Measured, then AskAi).
    fn maybe_suggest(&mut self) {
        let t = &self.model.tune;
        if self.model.view != View::Plan
            || t.suggestion.is_some()
            || t.asking
            || t.applying
            || self.model.stats.apps.is_none()
        {
            return;
        }
        self.model.tune.asking = true;
        let mach = machine(&self.model, &active_app());
        if self.preview {
            // Rules only: preview never calls Gemini.
            let s = (!mach.game_running).then(|| planner::Suggestion {
                plan: planner::build(&mach, &planner::rules(&mach)),
                source: planner::Source::Rules(Some(ai::Problem::Preview)),
            });
            let _ = self.back_tx.send(Back::Suggested(s));
            return self.wake.now();
        }
        // The shared cloud layer (a provider picked at random, caps, cool-downs).
        let (g, back, wake) = (self.advice.cloud.clone(), self.back_tx.clone(), self.wake);
        std::thread::spawn(move || {
            let r = g.lock().and_then(|mut g| planner::suggest(&mut g, &mach));
            let _ = back.send(Back::Suggested(r));
            wake.now();
        });
    }

    /// V1 StartCheck: read this PC (about 20 s), then ask Gemini (up to 30 s).
    fn start_check(&mut self) -> Result<()> {
        if self.model.tune.check.stage.is_some() {
            return Ok(());
        }
        if self.model.status.game {
            return self.show_card(card::game_block());
        }
        let ck = &mut self.model.tune.check;
        *ck = super::Check {
            stage: Some(format!("Reading this PC{DOT}about 20 seconds")),
            ..super::Check::default()
        };
        let mach = machine(&self.model, &active_app());
        let (g, back, wake) = (self.gemini.clone(), self.back_tx.clone(), self.wake);
        let preview = self.preview;
        std::thread::spawn(move || {
            let sn = check::collect(&mach, has_window);
            let _ = back.send(Back::Collected(sn.clone()));
            wake.now();
            let (r, note) = if preview {
                (None, Some("Preview: Gemini off".into()))
            } else {
                g.lock()
                    .map_or((None, Some("The check failed".into())), |mut g| {
                        check::ask(&mut g, &sn)
                    })
            };
            let _ = back.send(Back::Asked(r, note));
            wake.now();
        });
        self.redraw_panel()
    }

    fn run_fix(&mut self) {
        let (Some(f), Some(sn), Some(i)) = (
            self.finding(),
            self.model.tune.check.snap.clone(),
            self.model.tune.check.pick,
        ) else {
            return;
        };
        let (what, _) = check::fix_info(&f);
        let (run, game, back, wake) = (
            self.run_mode(),
            self.model.status.game,
            self.back_tx.clone(),
            self.wake,
        );
        std::thread::spawn(move || {
            let r = check::run_fix(&f, &sn, run, game);
            let _ = back.send(Back::Fixed(i, r, what));
            wake.now();
        });
    }

    fn on_back(&mut self, b: Back) -> Result<()> {
        match b {
            Back::Suggested(s) => {
                let t = &mut self.model.tune;
                t.asking = false;
                t.review = s.as_ref().map(|s| s.plan.clone());
                t.suggestion = Some(s);
                self.refresh_ai();
            }
            Back::Applied(r, titles) => {
                self.model.tune.applying = false;
                self.show_card(card::applied(&r, &titles))?;
            }
            Back::NoGHelper => self.show_card(Card::info(
                "G-HELPER",
                "Couldn't find G-Helper",
                vec![card::ok(r"It isn't in Downloads\GHelper or Program Files")],
            ))?,
            Back::More(d) => self.more_back(d)?,
            Back::Menu(Ok(pick)) => self.menu_pick(pick)?,
            Back::Menu(Err(code)) => {
                // A fixed kind and the HRESULT only (errors.log never holds names).
                self.more.store.log("tray_menu", code.into());
                let pick = self.plain_menu()?;
                self.menu_pick(pick)?;
            }
            Back::Tuned(perf, r, n, freed) => {
                let freed = freed
                    .filter(|(a, b)| b > a)
                    .map_or(String::new(), |(a, b)| {
                        format!("{DOT}{} more free", size((b - a) << 20))
                    });
                let c = match r {
                    planner::Applied::Done(_) => {
                        let over = if perf {
                            "PERFORMANCE DONE"
                        } else {
                            "BATTERY DONE"
                        };
                        let head = if perf { "Turbo is on" } else { "Silent is on" };
                        Card::info(
                            over,
                            head,
                            vec![card::ok(format!(
                                "Asked {n} {} to close{freed}",
                                if n == 1 { "app" } else { "apps" }
                            ))],
                        )
                    }
                    r => card::applied(&r, &[]),
                };
                self.show_card(c)?;
            }
            Back::Collected(sn) => {
                let ck = &mut self.model.tune.check;
                ck.snap = Some(sn);
                // The last known state: the check thread is about to hold the lock.
                ck.stage = self
                    .model
                    .tune
                    .ai_off
                    .is_none()
                    .then(|| format!("Asking Gemini{DOT}up to 30 seconds"));
            }
            Back::Asked(r, note) => {
                let ck = &mut self.model.tune.check;
                ck.stage = None;
                ck.result = r;
                ck.note = note;
                self.refresh_ai();
            }
            Back::Fixed(i, r, what) => {
                if matches!(r, check::FixOutcome::Done(_))
                    && let Some(f) = self
                        .model
                        .tune
                        .check
                        .result
                        .as_mut()
                        .and_then(|r| r.findings.get_mut(i))
                {
                    f.fix = None;
                }
                self.show_card(card::fixed(&r, &what))?;
            }
            Back::KeyTest(s) => {
                self.model.tune.key_note = Some(s);
                self.refresh_ai();
            }
        }
        self.redraw_panel()
    }

    // ---- The panel ----

    fn work_area(&self) -> RECT {
        work_area()
    }

    /// The panel's window made once at start and parked (cloaked), so even the first open is a
    /// reuse. Not while a game runs: the first open then builds it.
    fn prewarm(&mut self) {
        if self.model.status.game {
            return;
        }
        let t = self.theme();
        let area = self.work_area();
        fit_panel(&mut self.model.max_h, area, primary_scale());
        if let Ok(f) = panel::render(self.ui, t, &self.model, None, 0)
            && let Ok(host) = self.ui.host(Kind::Popup, &f.tree, 0, false)
        {
            host.park();
            self.parked = Some((host, Some(Instant::now())));
        }
    }

    fn open_panel(&mut self) -> Result<()> {
        if let Some(p) = self.panel.as_mut() {
            // Opened again while it closes: it turns back from where it is.
            if p.closing.take().is_some() {
                p.focus = Some(p.host.show_menu()?);
                let _ = p.host.transition(look::ROOT, PANEL_IN, false, self.motion);
                if self.model.view != View::Home {
                    self.show_view(View::Home)?;
                }
            }
            return Ok(());
        }
        self.settle.clear();
        look::load_glass();
        self.more_motion();
        let m = &mut self.model;
        m.view = View::Home;
        m.run_pick = None;
        m.stats = self.sampler.snapshot();
        m.now_ms = hw::now_ms();
        // The numbers count up from zero from the first frame on.
        self.count_from(None);
        let t = self.theme();
        // A parked window already knows its DPI. Fit before rendering so the first
        // open and work-area changes do not install a full stale panel first.
        let wa = self.work_area();
        let scale = if let Some((h, _)) = self.parked.as_mut() {
            h.sync_dpi()?;
            h.scale()
        } else {
            primary_scale()
        };
        fit_panel(&mut self.model.max_h, wa, scale);
        let mut frame = panel::render(self.ui, t, &self.model, None, 0)?;
        let mut host = match self.parked.take() {
            Some((mut h, _)) => {
                h.set_tree(frame.tree.clone())?;
                h
            }
            None => self.ui.host(Kind::Popup, &frame.tree, 0, false)?,
        };
        let s = host.scale();
        // A fresh host only has a reliable scale after creation.
        if fit_panel(&mut self.model.max_h, wa, s) {
            frame = panel::render(self.ui, t, &self.model, None, 0)?;
            host.set_tree(frame.tree.clone())?;
        }
        host.place(panel_origin_in(&frame, s, wa), 0., 0)?;
        look::unclip_body(&host)?;
        frame.install(&host)?;
        let focus = host.show_menu()?;
        super::art::loops(&host, &frame, self.more.plan_motion.live);
        let _ = host.transition(look::ROOT, PANEL_IN, false, self.motion);
        // Rows cascade in under the rise (reduce motion: the panel's fade only).
        if !self.motion.instant && !self.motion.fade {
            for (k, y) in &frame.marks.rows {
                let _ = host.transition(*k, look::row_in(*y), false, self.motion);
            }
        }
        self.panel = Some(Surface {
            keys: frame.keys(),
            host,
            frame,
            input: Input::default(),
            hover: None,
            focus: Some(focus),
            closing: None,
            pressed: None,
            bound: None,
        });
        if let Some(p) = self.panel.as_mut() {
            p.bind_scroll()?;
        }
        self.sound_request();
        Ok(())
    }

    fn close_panel(&mut self) {
        let motion = self.motion;
        let Some(p) = self.panel.as_mut().filter(|p| p.closing.is_none()) else {
            return;
        };
        let out = p
            .host
            .batched(|h| h.transition(look::ROOT, PANEL_OUT, true, motion));
        match out {
            Ok(b) => {
                p.closing = Some(b);
                p.focus = None;
            }
            Err(_) => self.panel = None,
        }
        // `settle` stays: the window is not parked while the plate still moves.
        self.liquid = None;
        self.model.motion = Default::default();
    }

    fn show_view(&mut self, v: View) -> Result<()> {
        if v == View::Plan && self.model.view != View::Review {
            self.model.tune.suggestion = None;
        }
        if matches!(v, View::Tune | View::Key | View::Check | View::Plan) {
            self.refresh_ai();
        }
        if v.wants_apps() {
            self.sampler.want_apps();
        }
        self.more_view(v);
        if self.panel.is_none() {
            return Ok(());
        }
        let t = self.theme();
        // The old page's rows learn to leave like a page (same keys and look, no animation).
        self.model.motion.page_out = true;
        let leaving = panel::render(self.ui, t, &self.model, None, 0);
        self.model.motion.page_out = false;
        if let (Some(p), Ok(f)) = (self.panel.as_mut(), leaving)
            && let Some(pad) = p.frame.tree.size().1.checked_sub(f.tree.size().1)
            && f.tree.size().0 == p.frame.tree.size().0
        {
            p.host.set_tree(f.padded(pad)?.tree)?;
        }
        self.model.view = v;
        // The new page's rows come in from the right, 30 ms apart; the old ones leave left.
        self.model.motion.page_in = true;
        let next = panel::render(self.ui, t, &self.model, None, 0);
        self.model.motion.page_in = false;
        if let Some(p) = self.panel.as_mut() {
            p.hover = None;
        }
        self.present(next?, self.motion)?;
        self.maybe_suggest();
        Ok(())
    }

    /// Re-renders the open panel for new data or hover: every change animates (FLIP, entrances,
    /// exits, label crossfades); a plan change is the owner's "Liquid" pick.
    fn redraw_panel(&mut self) -> Result<()> {
        if self.more.drag.is_some() {
            return Ok(());
        }
        let t = self.theme();
        let Some(p) = self.panel.as_ref().filter(|p| p.closing.is_none()) else {
            return Ok(());
        };
        let (hover, was) = (p.hover, p.frame.marks.blob);
        let plan = self.more.plan_motion;
        // When the cell is unchanged its old position produces exactly the
        // normal selector. Render once even on a change of plan.
        if plan.live {
            self.model.motion.blob_tail = was;
        }
        let frame = panel::render(self.ui, t, &self.model, hover, 0);
        self.model.motion.blob_tail = None;
        let f = frame?;
        let mut motion = self.motion;
        if let (Some(a), Some(b)) = (was, f.marks.blob)
            && a != b
            && !plan.instant
        {
            motion = plan;
            if plan.live {
                // Liquid: the lead edge reaches the new cell first; the tail follows 20 % later.
                self.liquid = Some(Instant::now() + Duration::from_secs_f32(0.09 / plan.speed));
            }
        }
        self.present(f, motion)
    }
    /// Re-renders with `preset` for the layout springs (a switch's knob, a segment's pill).
    pub(super) fn redraw_spring(&mut self, preset: Preset) -> Result<()> {
        let keep = self.motion;
        self.motion.preset = preset;
        let r = self.redraw_panel();
        self.motion = keep;
        r
    }
    /// Liquid, second half: the blob's tail follows onto the new cell.
    fn liquid_tail(&mut self) -> Result<()> {
        let t = self.theme();
        let Some(p) = self.panel.as_ref().filter(|p| p.closing.is_none()) else {
            return Ok(());
        };
        let f = panel::render(self.ui, t, &self.model, p.hover, 0)?;
        self.present(f, self.more.plan_motion)
    }

    /// Shows `next` on the open panel. Same height: animates in place. Taller: the window grows
    /// upwards first, the old page pushed down inside it, and the new one animates into place.
    /// Shorter: it animates inside the old height and the window trims once the compositor
    /// says the animation completed (`trim_panel`), bottom edge still.
    fn present(&mut self, next: Frame, motion: Motion) -> Result<()> {
        let Some(p) = self.panel.as_mut().filter(|p| p.closing.is_none()) else {
            return Ok(());
        };
        let (shown, batch) =
            animate_page(&mut p.host, &p.frame, next, motion, !self.settle.is_empty())?;
        self.settle.extend(batch);
        let old = std::mem::replace(&mut p.frame, shown);
        p.frame.install(&p.host)?;
        p.bind_scroll()?;
        p.keys = p.frame.keys();
        if p.pressed.is_some_and(|k| !p.keys.contains(&k)) {
            p.pressed = None;
        }
        plan_change(&mut p.host, &old, &p.frame, self.more.plan_motion);
        Ok(())
    }

    /// Re-renders without animating (a slider's layout catching up with its drag).
    fn sync_panel(&mut self) -> Result<()> {
        let t = self.theme();
        let Some(p) = self.panel.as_ref().filter(|p| p.closing.is_none()) else {
            return Ok(());
        };
        let f = panel::render(self.ui, t, &self.model, p.hover, 0)?;
        let Some(p) = self.panel.as_mut() else {
            return Ok(());
        };
        // A slider can update during a page transition. Only a real size
        // change needs the bottom-anchored resize and trim path.
        if f.tree.size() != p.frame.tree.size() {
            return self.redraw_panel();
        }
        p.host.set_tree(f.tree.clone())?;
        f.install(&p.host)?;
        super::art::loops(&p.host, &f, self.more.plan_motion.live);
        p.keys = f.keys();
        p.frame = f;
        p.bind_scroll()
    }
    /// The shorter page finished animating: the window drops the empty room above it.
    fn trim_panel(&mut self) -> Result<()> {
        let t = self.theme();
        let Some(p) = self.panel.as_ref().filter(|p| p.closing.is_none()) else {
            return Ok(());
        };
        let f = panel::render(self.ui, t, &self.model, p.hover, 0)?;
        let Some(p) = self.panel.as_mut() else {
            return Ok(());
        };
        look::unclip_body(&p.host)?;
        if f.tree.size() == p.frame.tree.size() {
            return Ok(());
        }
        // One step: the window moves down and drops the room above in the same commit.
        let at = panel_origin(&f, p.host.scale());
        p.host.set_tree_at(f.tree.clone(), at)?;
        f.install(&p.host)?;
        super::art::loops(&p.host, &f, self.more.plan_motion.live);
        p.keys = f.keys();
        p.frame = f;
        p.bind_scroll()
    }

    // ---- Popups ----

    fn show_card(&mut self, c: Card) -> Result<()> {
        if self.in_game() {
            return Ok(());
        }
        if self.popup.is_some() {
            self.popup = None;
        }
        self.more_motion();
        let t = self.theme();
        let f = card::render(
            self.ui,
            t,
            &c,
            &self.model,
            None,
            None,
            1.,
            c.timeout_ms / 1000,
        )?;
        // Kind::Bar never takes focus from the app you are in (V1 popups didn't either).
        let mut host = self.ui.host(Kind::Bar, &f.tree, 0, false)?;
        let s = host.scale();
        let wa = self.work_area();
        let (w, _) = f.tree.size();
        let px = |v: u32| (v as f32 * s).round() as i32;
        host.place(
            [wa.right - px(w - OUTER + 16), wa.top + px(12) - px(OUTER)],
            0.,
            0,
        )?;
        f.install(&host)?;
        host.show_inactive()?;
        let _ = host.transition(look::ROOT, POPUP_IN, false, self.motion);
        let now = Instant::now();
        let popup = Popup {
            s: Surface {
                keys: f.keys(),
                host,
                frame: f,
                input: Input::default(),
                hover: None,
                focus: None,
                closing: None,
                pressed: None,
                bound: None,
            },
            secs: c.timeout_ms / 1000,
            card: c,
            shown: now,
            paused: Duration::ZERO,
            hovered_at: None,
            close_at: None,
            switching: None,
        };
        popup.countdown(now);
        self.popup = Some(popup);
        Ok(())
    }

    fn redraw_popup(&mut self) -> Result<()> {
        let t = self.theme();
        let Some(p) = self.popup.as_mut().filter(|p| p.s.closing.is_none()) else {
            return Ok(());
        };
        let f = card::render(
            self.ui,
            t,
            &p.card,
            &self.model,
            p.s.hover,
            p.switching.as_ref(),
            1.,
            p.secs,
        )?;
        p.s.host.animate_tree(f.tree.clone(), self.motion)?;
        f.install(&p.s.host)?;
        p.s.keys = f.keys();
        p.s.frame = f;
        Ok(())
    }

    fn dismiss(&mut self) {
        let motion = self.motion;
        let Some(p) = self.popup.as_mut().filter(|p| p.s.closing.is_none()) else {
            return;
        };
        match p
            .s
            .host
            .batched(|h| h.transition(look::ROOT, POPUP_OUT, true, motion))
        {
            Ok(b) => p.s.closing = Some(b),
            Err(_) => self.popup = None,
        }
    }
}

/// Hover fills tint (100 ms in, 200 ms out) instead of a re-render when only fills change.
fn tint_hover(s: &Surface, old: Option<usize>, new: Option<usize>, motion: Motion) -> bool {
    if !s.frame.fill_only(old, new) {
        return false;
    }
    for h in &s.frame.hovers {
        let (to, ms) = if Some(h.id) == new {
            (h.on, 100.)
        } else if Some(h.id) == old {
            (h.off, 200.)
        } else {
            continue;
        };
        let _ = s.host.tint_to(h.key, to, ms, Curve::Out, motion);
    }
    true
}

/// Hovering a plan icon names its plan beside the track: one fixed-width label sprite swapped
/// (no re-render) that fades in rising 4 px (label swap: 150 ms).
fn plan_hover(
    ui: &Ui,
    t: Theme,
    s: &mut Surface,
    old: Option<usize>,
    new: Option<usize>,
    motion: Motion,
) {
    let Some((key, w, rest)) = s.frame.marks.plan_label else {
        return;
    };
    let plan = |id: Option<usize>| match id
        .filter(|i| s.frame.marks.plan_icons.contains(i))
        .and_then(|i| s.frame.act(i))
    {
        Some(Act::Plan(p)) => Some(p),
        _ => None,
    };
    let (a, b) = (plan(old), plan(new));
    if a == b {
        return;
    }
    if let Ok(n) = panel::plan_label(ui, t, b.map_or(rest, plan_title), w)
        && s.host.replace(key, n).is_ok()
    {
        let swap = Appear {
            ms: 150.,
            delay: 0.,
            offset: [0., 4.],
            scale: 1.,
            curve: Curve::Out,
        };
        let _ = s.host.transition(key, swap, false, motion);
    }
}

/// The plan in force changed (owner "Liquid"): its colours tint over 450 ms on the Standard
/// curve, the big icon pops from 0.6 on the Bouncy spring and the name and description slide in
/// from the side it moved to.
pub(super) fn plan_change(host: &mut Host, old: &Frame, new: &Frame, motion: Motion) {
    super::art::loops(host, new, motion.live);
    for (k, c) in &new.marks.tints {
        if old.marks.tints.iter().any(|(ok, oc)| ok == k && oc != c) {
            let _ = host.tint_to(*k, *c, 450., Curve::Standard, motion);
        }
    }
    let (Some(a), Some(b)) = (old.marks.plan, new.marks.plan) else {
        return;
    };
    if a == b || !motion.live {
        return;
    }

    let side = if b > a { 12. } else { -12. };
    // The title sits only 8 DIP from Active. Keep its motion inside that gap.
    for (i, k) in new.marks.names.iter().enumerate() {
        let _ = host.slide_content(*k, if i == 0 { side / 3. } else { side }, motion);
    }
}

// ---- Small Windows helpers ----

fn primary_scale() -> f32 {
    glass_sys::preview::display().percent as f32 / 100.
}
fn fit_panel(height: &mut u32, area: RECT, scale: f32) -> bool {
    let available = ((area.bottom - area.top) as f32 / scale) as u32;
    std::mem::replace(height, available) != available
}

fn work_area() -> RECT {
    glass_sys::desktop::work_area().unwrap_or(RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    })
}

/// The window grows before its glass, and shrinks only when the glass lands.
/// Watch the actual card bounds: a padded page can grow without resizing its window.
pub(super) fn animate_page(
    host: &mut Host,
    old: &Frame,
    next: Frame,
    motion: Motion,
    waiting: bool,
) -> Result<(Frame, Option<glass_ui::Done>)> {
    let (oh, nh) = (old.tree.size().1, next.tree.size().1);
    let shown = if nh > oh {
        let at = panel_origin(&next, host.scale());
        host.set_tree_at(old.padded(nh - oh)?.tree, at)?;
        next
    } else {
        next.padded(oh - nh)?
    };
    let tree = shown.tree.clone();
    let batch = if old.card != shown.card || waiting {
        let done = host.batched(|h| h.animate_tree(tree, motion))?;
        look::clip_to_plate(host)?;
        Some(done)
    } else {
        host.animate_tree(tree, motion)?;
        None
    };
    Ok((shown, batch))
}

/// Every batch of a page change (and what joined it) has landed: the window may trim.
pub(super) fn settled(batches: &mut Vec<glass_ui::Done>) -> bool {
    // Done::left() returns zero after completion. Keeping even one finished
    // hover batch in the wait list spins the UI thread for the remaining resize.
    let moving = !batches.is_empty();
    batches.retain(|b| !b.finished());
    moving && batches.is_empty()
}

/// Bottom-right of the work area, 12 DIP in (V1).
pub(super) fn panel_origin(f: &Frame, s: f32) -> [i32; 2] {
    panel_origin_in(f, s, work_area())
}
fn panel_origin_in(f: &Frame, s: f32, wa: RECT) -> [i32; 2] {
    let (w, h) = f.tree.size();
    let px = |v: u32| (v as f32 * s).round() as i32;
    [
        wa.right - px(w - OUTER + 12),
        wa.bottom - px(h - OUTER + 12),
    ]
}

/// The mode glyph in its colour, 0.78 of the icon at `scale` 1, with a dot (white while the limit
/// is held, amber while staying awake), turned `turn` degrees (the morph, V1).
fn make_icon(
    ui: &Ui,
    colour: u32,
    glyph: char,
    dot: Option<u32>,
    scale: f32,
    turn: f32,
) -> Result<HICON> {
    // SAFETY: reads a system metric.
    let side = (unsafe { GetSystemMetrics(SM_CXSMICON) } as u32).clamp(16, 64);
    let g = look::relief(ui, glyph, (25. * scale).clamp(4., 30.), colour)?;
    let (gw, gh) = g.size();
    let mut kids = vec![(
        (32u32.saturating_sub(gw)) / 2,
        (32u32.saturating_sub(gh)) / 2,
        g,
    )];
    if let Some(dc) = dot {
        let dot = |d: u32, c: u32| {
            glass_ui::Node::leaf(
                d,
                d,
                glass_ui::Paint::Rect {
                    argb: c,
                    radius: d as f32 / 2.,
                    border: None,
                },
            )
        };
        kids.push((20, 20, dot(12, 0xff1a1a20)?));
        kids.push((22, 22, dot(8, dc)?));
    }
    let node = glass_ui::Node::leaf(32, 32, glass_ui::Paint::Empty)?.with_children(kids)?;
    let px = ui.offscreen(&node, side * 100 / 32)?;
    let n = ((px.len() / 4) as f64).sqrt() as u32;
    let px = turned(&px, n as usize, turn);
    // Icons want straight alpha.
    let mut straight = px;
    for p in straight.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = (u32::from(*c) * 255 / a).min(255) as u8;
            }
        }
    }
    // SAFETY: a top-down 32-bit DIB of n x n filled from our buffer, a matching mask, both freed
    // after CreateIconIndirect copies them.
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: n as i32,
                biHeight: -(n as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0)?;
        std::ptr::copy_nonoverlapping(straight.as_ptr(), bits.cast::<u8>(), (n * n * 4) as usize);
        let mask = CreateBitmap(n as i32, n as i32, 1, 1, None);
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            hbmMask: mask,
            hbmColor: color,
            ..Default::default()
        });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        Ok(icon?)
    }
}

/// A square premultiplied BGRA picture turned `deg` degrees about its centre (bilinear).
fn turned(px: &[u8], n: usize, deg: f32) -> Vec<u8> {
    if deg.abs() < 0.01 || n < 2 || px.len() < n * n * 4 {
        return px.to_vec();
    }
    let (sin, cos) = deg.to_radians().sin_cos();
    let mid = (n - 1) as f32 / 2.;
    let last = (n - 1) as f32;
    let mut out = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 - mid, y as f32 - mid);
            // Where this pixel comes from in the upright picture.
            let (sx, sy) = (cos * dx + sin * dy + mid, -sin * dx + cos * dy + mid);
            if !(-0.5..=last + 0.5).contains(&sx) || !(-0.5..=last + 0.5).contains(&sy) {
                continue;
            }
            let (sx, sy) = (sx.clamp(0., last), sy.clamp(0., last));
            let (x0, y0) = (sx as usize, sy as usize);
            let (x1, y1) = ((x0 + 1).min(n - 1), (y0 + 1).min(n - 1));
            let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
            for c in 0..4 {
                let at = |xx: usize, yy: usize| f32::from(px[(yy * n + xx) * 4 + c]);
                let v = at(x0, y0) * (1. - fx) * (1. - fy)
                    + at(x1, y0) * fx * (1. - fy)
                    + at(x0, y1) * (1. - fx) * fy
                    + at(x1, y1) * fx * fy;
                out[(y * n + x) * 4 + c] = v.round() as u8;
            }
        }
    }
    out
}

/// The exe name (no extension) of a process, or "".
fn exe_name(pid: u32) -> String {
    exe_path(pid)
        .file_stem()
        .map_or(String::new(), |s| s.to_string_lossy().into_owned())
}

/// A process's exe path (empty when it can't be read).
fn exe_path(pid: u32) -> std::path::PathBuf {
    // SAFETY: a limited query handle, closed before returning; the buffer is sized for the call.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return Default::default();
        };
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n)
            .is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return Default::default();
        }
        String::from_utf16_lossy(&buf[..n as usize]).into()
    }
}

/// The app you are working in, never asked to close by Optimise or a plan (V1 ActiveApp): the
/// first real app window from the top of the stack, so it still works while our own panel or
/// the taskbar has focus. Windows' parts, this app and GlassV2's apps (beside our exe) are skipped.
fn active_app() -> String {
    let me = std::env::current_exe().ok();
    let ours = me.as_deref().and_then(std::path::Path::parent);
    front_app(
        z_order().into_iter().map(|pid| (pid, exe_path(pid))),
        std::process::id(),
        ours,
    )
}

/// The taskbar (or Windows 11's hidden-icons flyout) has focus: a tray icon is being pressed.
fn taskbar_foreground() -> bool {
    let mut class = [0u16; 64];
    // SAFETY: reads the class name of the current foreground window into a sized buffer.
    let n = unsafe { GetClassNameW(GetForegroundWindow(), &mut class) }.max(0) as usize;
    is_taskbar(&String::from_utf16_lossy(&class[..n]))
}
pub(super) fn is_taskbar(class: &str) -> bool {
    matches!(
        class,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
    )
}

/// The first app in z-order (pid, exe path) that is not ours, not beside our exe, not Windows'.
fn front_app(
    wins: impl IntoIterator<Item = (u32, std::path::PathBuf)>,
    me: u32,
    ours: Option<&std::path::Path>,
) -> String {
    wins.into_iter()
        .filter(|(pid, path)| *pid != me && (ours.is_none() || path.parent() != ours))
        .filter_map(|(_, path)| Some(path.file_stem()?.to_string_lossy().into_owned()))
        .find(|name| !stats::is_protected(name))
        .unwrap_or_default()
}

/// Top-level app windows front to back: shown, not minimised, unowned, titled, not cloaked, not
/// the desktop or taskbar. Only process ids leave here (no titles).
fn z_order() -> Vec<u32> {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let mut out = Vec::new();
    // SAFETY: a read-only z-order walk, bounded against windows changing under it.
    unsafe {
        let mut h = GetTopWindow(None).ok();
        for _ in 0..300 {
            let Some(w) = h else { break };
            h = GetWindow(w, GW_HWNDNEXT).ok();
            let mut class = [0u16; 64];
            let n = GetClassNameW(w, &mut class).max(0) as usize;
            let mut cloaked = 0u32;
            if !IsWindowVisible(w).as_bool()
                || IsIconic(w).as_bool()
                || GetWindow(w, GW_OWNER).is_ok()
                || GetWindowTextLengthW(w) == 0
                || matches!(
                    String::from_utf16_lossy(&class[..n]).as_str(),
                    "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                )
                || (DwmGetWindowAttribute(w, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).is_ok()
                    && cloaked != 0)
            {
                continue;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(w, Some(&mut pid));
            out.push(pid);
        }
    }
    out
}

/// Every top-level window (shown or not) with its process id.
fn all_windows() -> Vec<(HWND, u32)> {
    unsafe extern "system" fn visit(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let mut pid = 0;
        // SAFETY: EnumWindows runs this synchronously while the Vec lives in the caller.
        unsafe {
            GetWindowThreadProcessId(h, Some(&mut pid));
            (*(l.0 as *mut Vec<(HWND, u32)>)).push((h, pid));
        }
        true.into()
    }
    let mut v: Vec<(HWND, u32)> = Vec::new();
    // SAFETY: the Vec outlives the synchronous enumeration.
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM((&raw mut v) as isize));
    }
    v
}

fn title(h: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: the buffer bounds the copy.
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Whether an app shows a window, for the System check (never its title: owner's privacy rule).
fn has_window(h: &Hog) -> bool {
    let wins = glass_sys::desktop::windows().unwrap_or_default();
    wins.iter()
        .any(|w| exe_name(w.pid).eq_ignore_ascii_case(&h.name))
}

/// Asks the apps' windows to close (they can still ask to save): V1 Hogs.Close.
fn close_apps(apps: &[Hog]) -> bool {
    let front = active_app();
    let wins = glass_sys::desktop::windows().unwrap_or_default();
    for w in wins {
        // Main windows only (V1 MainWindowHandle): an owned dialog is left to its app.
        // SAFETY: reads another window's owner.
        if unsafe { GetWindow(w.hwnd, GW_OWNER) }.is_ok() {
            continue;
        }
        let exe = exe_name(w.pid);
        if !exe.eq_ignore_ascii_case(&front)
            && apps
                .iter()
                .any(|a| a.name.eq_ignore_ascii_case(&exe) && !stats::spared(a))
        {
            // SAFETY: a polite close request to another app's top-level window.
            unsafe {
                let _ = PostMessageW(Some(w.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
    true
}

/// V1 GHelper.Open: show its window when it runs, else start it from where it usually lives.
fn open_ghelper() -> bool {
    if hw::game_screen() {
        return false;
    }
    let pids: Vec<u32> = stats::Windows::default()
        .processes()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.name.eq_ignore_ascii_case("GHelper"))
        .map(|p| p.pid)
        .collect();
    if !pids.is_empty() {
        if let Some((h, _)) = all_windows()
            .into_iter()
            .find(|(h, pid)| pids.contains(pid) && title(*h).starts_with("G-Helper"))
        {
            // SAFETY: restores and fronts G-Helper's own window.
            unsafe {
                let _ = ShowWindow(h, SW_RESTORE);
                let _ = SetForegroundWindow(h);
            }
            return true;
        }
        return false;
    }
    let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from);
    let pf = std::env::var_os("ProgramFiles").map(std::path::PathBuf::from);
    let exe = [
        home.map(|h| h.join(r"Downloads\GHelper\GHelper.exe")),
        pf.map(|p| p.join(r"GHelper\GHelper.exe")),
    ]
    .into_iter()
    .flatten()
    .find(|p| p.exists());
    match exe {
        Some(p) => {
            shell_open(&p.to_string_lossy());
            true
        }
        None => false,
    }
}

fn shell_open(target: &str) {
    // SAFETY: asks the shell to open a link or file; nothing is returned or kept.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(target),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn clipboard(hwnd: HWND) -> Option<String> {
    // SAFETY: opens, locks, copies and releases the clipboard's text through our own window.
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let text = (|| {
            let h = GetClipboardData(13 /* CF_UNICODETEXT */).ok()?;
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g).cast::<u16>();
            if p.is_null() {
                return None;
            }
            let size = GlobalSize(g) / 2;
            let s = std::slice::from_raw_parts(p, size);
            let n = s.iter().position(|&c| c == 0).unwrap_or(size);
            let t = String::from_utf16_lossy(&s[..n]);
            let _ = GlobalUnlock(g);
            Some(t)
        })();
        let _ = CloseClipboard();
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn cold_and_parked_panel_fit_once_at_double_scale() {
        let mut height = 1000;
        let area = RECT {
            left: 0,
            top: 60,
            right: 2880,
            bottom: 1800,
        };
        assert!(fit_panel(&mut height, area, 2.));
        assert_eq!(height, 870);
        assert!(!fit_panel(&mut height, area, 2.));
        assert!(fit_panel(&mut height, area, 1.75));
        assert_eq!(height, 994);
        let actual = work_area();
        fit_panel(&mut height, actual, primary_scale());
        assert!(!fit_panel(&mut height, actual, primary_scale()));
    }

    /// `--mode` exits 0 only when G-Helper took the plan; a timeout is never success.
    #[test]
    fn mode_cli_exit_is_the_outcome() {
        assert!(landed(Outcome::Confirmed) && landed(Outcome::Already));
        for o in [
            Outcome::TimedOut,
            Outcome::Replaced,
            Outcome::Skipped,
            Outcome::Blocked,
            Outcome::Failed(core::Fault::Preview),
        ] {
            assert!(!landed(o), "{o:?}");
        }
    }

    /// The tray morph's turn: upright stays the same; a quarter turn moves a corner pixel.
    #[test]
    fn icon_turns_about_its_centre() {
        let n = 4;
        let mut px = vec![0u8; n * n * 4];
        px[..4].copy_from_slice(&[10, 20, 30, 255]);
        assert_eq!(turned(&px, n, 0.), px);
        let q = turned(&px, n, 90.);
        // Clockwise on screen (y down): top-left goes to top-right.
        assert_eq!(&q[(n - 1) * 4..n * 4], &[10, 20, 30, 255]);
        assert_eq!(q.iter().filter(|b| **b != 0).count(), 4);
    }

    /// The wait that wakes the UI must leave a Games signal for step() to see, once.
    #[test]
    fn game_signal_survives_the_wait_and_fires_once() -> Result<()> {
        assert_eq!(game_signal(false, GAME_START), Some(GAME_START));
        assert_eq!(game_signal(true, GAME_STOP), None);
        let h = event(game_signal(true, GAME_START))?;
        // SAFETY: our own unnamed event, closed below.
        unsafe { SetEvent(h)? };
        Input::wait_events(None, &[h], Duration::ZERO)?;
        assert!(fired(h, true), "the wait must not swallow it");
        assert!(!fired(h, true), "reset after one look");
        // SAFETY: closed once.
        unsafe { CloseHandle(h)? };
        Ok(())
    }

    #[test]
    fn front_app_skips_us_our_family_and_windows() {
        let ours = Path::new(r"C:\Program Files\GlassV2");
        let w = |pid, p: &str| (pid, PathBuf::from(p));
        let wins = [
            w(7, r"C:\Program Files\GlassV2\ModePickerV2.exe"), // our panel, in front
            w(8, r"C:\Program Files\GlassV2\glass-bar.exe"),    // a GlassV2 app
            w(9, r"C:\Windows\explorer.exe"),                   // Windows' own
            w(10, ""),                                          // unreadable
            w(11, r"C:\Apps\Code\Code.exe"),
            w(12, r"C:\Apps\chrome.exe"),
        ];
        assert_eq!(front_app(wins.clone(), 7, Some(ours)), "Code");
        assert_eq!(front_app(wins[..4].to_vec(), 7, Some(ours)), "");
    }
}
