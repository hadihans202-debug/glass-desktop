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
use glass_sys::sounds::Sound as Chime;
use glass_ui::Tone;
use glass_ui::{Appear, Curve, Event as Ui_, Host, Input, Kind, MenuFocus, Motion, Preset, Ui};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Storage::FileSystem::*,
    System::{
        DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*, Power::*, RemoteDesktop::*,
        Threading::*,
    },
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows::core::{GUID, HSTRING, PCWSTR, PWSTR, w};

pub type Result<T> = look::Result<T>;

mod advice;
mod lid;
mod more;
mod more2;
mod run_use;
pub(super) mod timed;
mod touch;

const WM_TRAY: u32 = WM_APP + 1;
/// The worker or a background job has something for the UI thread.
const WM_WAKE: u32 = WM_APP + 2;
const AC_SOURCE: GUID = GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548);
const LID_SWITCH: GUID = GUID::from_u128(0xba3e0f4d_b817_4094_a2d1_d56379e6a0f3);
const BATTERY_PCT: GUID = GUID::from_u128(0xa7ad8041_b45a_4cae_87a3_eecbb468a9e1);
enum Msg {
    TrayLeft,
    TrayRight,
    Ac(bool),
    Percent(i32),
    Resume,
    Unlock,
    LidClosed(bool),
    Taskbar,
    EndSession,
    /// `--mode <slot> [--gpu <0|1>]` forwarded by a second start.
    Mode(i32, Option<i32>),
    /// How far a timer or a download is, from the bar (`picker_link::LID`).
    Lid(usize, isize),
    /// What a game brought along, plugged in and on battery (`picker_link::GAME`).
    Game(u32, u32),
    /// Ctrl+Alt+N / T / F4 / S.
    Hotkey(i32),
}
thread_local! {
    static INBOX: RefCell<VecDeque<Msg>> = const { RefCell::new(VecDeque::new()) };
    static TASKBAR: Cell<u32> = const { Cell::new(0) };
    static MODE_MSG: Cell<u32> = const { Cell::new(0) };
    /// `picker_link`'s two: the lid light's progress, a game's profile.
    static LINKS: Cell<[u32; 2]> = const { Cell::new([0; 2]) };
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
                PBT_APMSUSPEND => {
                    // A heat pause must not sleep with the PC: end it before this returns.
                    let tx = END.with(|e| e.borrow().as_ref().map(|e| e.0.clone()));
                    if let Some(tx) = tx {
                        let (done, ended) = mpsc::channel();
                        if tx.send(Cmd::Sleep(done)).is_ok() {
                            let _ = ended.recv_timeout(Duration::from_secs(2));
                        }
                    }
                }
                PBT_POWERSETTINGCHANGE => {
                    // SAFETY: for PBT_POWERSETTINGCHANGE Windows passes a POWERBROADCAST_SETTING
                    // valid for this call; all three settings carry one DWORD.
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
                    } else if v.0 == LID_SWITCH {
                        push(Msg::LidClosed(v.1 == 0));
                    }
                }
                _ => {}
            }
            LRESULT(1)
        }
        WM_WTSSESSION_CHANGE => {
            if w.0 as u32 == WTS_SESSION_UNLOCK {
                push(Msg::Unlock);
            }
            LRESULT(0)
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
            push(Msg::Mode(w.0 as i32, gpu_arg(l.0 as i32 - 1)));
            LRESULT(0)
        }
        m if m != 0 && m == LINKS.get()[0] => {
            push(Msg::Lid(w.0, l.0));
            LRESULT(0)
        }
        m if m != 0 && m == LINKS.get()[1] => {
            push(Msg::Game(w.0 as u32, l.0 as u32));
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
    /// The scale it was placed at.
    scale: f32,
    /// The running look at C:. It stops when this goes, however the panel goes.
    space: Option<glass_sys::space::Scan>,
    /// When the page last turned, the rows it left behind (none if they had gone before it), and
    /// `Wave::top`.
    turned: Option<(Instant, Vec<usize>, u32)>,
    /// The wheel moved the rows last: the hover follows what they bring under the pointer.
    wheeled: bool,
}
impl Surface<'_> {
    /// Rows the wheel moves pass under a pointer that stands still, and Windows says nothing:
    /// ask what it is over now, as if it had moved.
    fn hover_again(&mut self) {
        let moved = self.input.scroller().is_some_and(|s| s.changed());
        // (Mid-press the rows belong to the press.)
        if !moved || !self.wheeled || self.pressed.is_some() {
            return;
        }
        if let Some(at) = self.pointer() {
            self.ask_hover(at);
        }
    }
    /// The pointer's place on the screen, while it is on this window.
    fn pointer(&self) -> Option<POINT> {
        let mut at = POINT::default();
        // SAFETY: a read-only hit test of the pointer against our own window.
        let on =
            unsafe { GetCursorPos(&mut at).is_ok() && WindowFromPoint(at) == self.host.hwnd() };
        on.then_some(at)
    }
    /// The hover of the screen point `at`, by the way of a real pointer move.
    fn ask_hover(&self, mut at: POINT) {
        // SAFETY: a mouse message to our own window on this thread, without pointers.
        unsafe {
            if ScreenToClient(self.host.hwnd(), &mut at).as_bool() {
                let l = LPARAM((at.y << 16 | at.x & 0xffff) as isize);
                let _ = PostMessageW(Some(self.host.hwnd()), WM_MOUSEMOVE, WPARAM(0), l);
            }
        }
    }
    /// Hands the frame's scrolling band (a page taller than the screen) to the input, so the
    /// wheel scrolls it and clicks land on the moved rows; a new page starts at its top.
    fn bind_scroll(&mut self) -> Result<()> {
        let ids = self.frame.scroll.map(|s| (s.1, s.2));
        if ids != self.bound {
            self.input.viewport(&self.host, 0, None)?;
            self.bound = ids;
        }
        let top = self.frame.scroll.map_or(0, |s| s.0);
        // Rows melt under the header and at the foot while more lie beyond.
        self.input.soft_edges(look::SOFT);
        Ok(self.input.viewport(&self.host, top, ids)?)
    }
    /// The page got shorter and is scrolled less far than the `was` (DIP) before: its rows glide
    /// down to there with the page's own spring (the scroll itself steps).
    fn ease_scroll(&mut self, was: f32, motion: Motion) -> Result<()> {
        use windows::Foundation::{IReference, PropertyValue};
        use windows_core::{Interface, h};
        // (The sampled position is not at its new end yet: the limit is.)
        let now =
            (self.input.scroller()).map_or(Ok(0.), |s| s.position().map(|p| p.min(s.limit())))?;
        let by = was * self.host.scale() - now;
        // (With Reduce motion the rows step: nothing slides.)
        let still = motion.instant || motion.fade;
        let Some((_, _, rows)) = self.frame.scroll.filter(|_| by > 1. && !still) else {
            return Ok(());
        };
        let layer = self.host.layer(rows)?;
        let glide = layer.Compositor()?.CreateSpringScalarAnimation()?;
        let (period, damping) = motion.preset.params();
        glide.SetPeriod(windows::Foundation::TimeSpan {
            Duration: (period / motion.speed / std::f32::consts::TAU * 1e7) as i64,
        })?;
        glide.SetDampingRatio(damping)?;
        let share = |v| PropertyValue::CreateSingle(v)?.cast::<IReference<f32>>();
        glide.SetInitialValue(&share(by / layer.Size()?.Y.max(1.))?)?;
        glide.SetFinalValue(&share(0.)?)?;
        layer.StartAnimation(h!("AnchorPoint.Y"), &glide)?;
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

struct Popup<'a> {
    s: Surface<'a>,
    /// Picked as it opened, and kept.
    tone: Tone,
    card: Card,
    shown: Instant,
    /// Time spent hovered (the countdown waits while the pointer is on it).
    paused: Duration,
    hovered_at: Option<Instant>,
    close_at: Option<Instant>,
    switching: Option<Switching>,
    secs: u64,
    /// It stands left of the panel, not in the corner.
    aside: bool,
}
/// A lower page comes: the card can't shrink over rows still to be read, so what goes fades out
/// first (`turn_out`) and the page comes when that is done (`land_turn`).
struct Turning {
    done: glass_ui::Done,
    gone: Vec<usize>,
    /// Where the page that comes will be scrolled to (physical px).
    back_to: Option<f32>,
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
        // (A picture still owed: soon, so the ink follows it. Only in the card's first moments.)
        let new = now.saturating_duration_since(self.shown) < Duration::from_secs(2);
        let close = if new && self.s.host.tone().is_none() {
            close.min(Duration::from_millis(100))
        } else {
            close
        };
        let ms = (self.left(now).max(0.) * self.card.timeout_ms as f32) as u64;
        let step = ms % 1000;
        close.min(Duration::from_millis(step + 1))
    }
    /// Runs the countdown line on the compositor from where it is: towards empty over the time
    /// left, or held while hovered, switching or closing. With reduce motion (or no animations)
    /// nothing glides: it takes its new length with each new second.
    fn countdown(&self, now: Instant, motion: Motion) {
        let left = self.left(now).clamp(0., 1.);
        let held =
            self.hovered_at.is_some() || self.switching.is_some() || self.s.closing.is_some();
        let (to, ms, curve) = if steps(motion) {
            (left, 0., Curve::Linear)
        } else if held {
            // (While a plan switches no time runs, and the line fills up again.)
            (left, 200., Curve::Out)
        } else {
            (0., left * self.card.timeout_ms as f32, Curve::Linear)
        };
        let run = (self.s.host).fill_track_to(card::LINE, to, ms, curve, motion);
        debug_assert!(run.is_ok(), "the countdown line does not run: {run:?}");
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

/// A card, `(size, beside the panel)`, takes over the picture of the one it replaces only in
/// that card's very place, and only if that one has a picture.
pub(super) type Place = ((u32, u32), bool);
pub(super) fn hands_over(old: Place, pictured: bool, new: Place) -> bool {
    pictured && old == new
}

/// The countdown line goes on in steps, with the seconds beside it.
fn steps(motion: Motion) -> bool {
    motion.fade || motion.instant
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
    /// When the panel last began to close (see `by_panel`).
    panel_closed: Option<Instant>,
    turning: Option<Turning>,
    popup: Option<Popup<'a>>,
    /// The window a card left as it went to its other place (`step_card`), on its way out.
    going: Option<(Host<'a>, glass_ui::Done)>,
    /// The panel opened under the card in the corner: that one goes aside on the next pass, so
    /// the panel's first frame does not wait for the card's new window.
    card_due: bool,
    guard: TrayGuard,
    started: Instant,
    gpu_target: Option<i32>,
    icon: (HICON, String),
    stats_at: Instant,
    /// All outstanding resizes, including a return to Home inside a padded window. The
    /// window trims only when the last one lands: trimming earlier snaps the card to its
    /// end shape. One closed before that is not parked (see `timers`).
    settle: Vec<glass_ui::Done>,
    /// The glass value's change count the open windows were last drawn for.
    glass: (u32, u64),
    /// The panel is dark with white ink or light with dark ink: picked as it opens, and kept.
    tone: Tone,
    /// Liquid plan switch: when the blob's tail follows its lead edge.
    liquid: Option<Instant>,
    config_due: Option<Instant>,
    clear_switch: Option<Instant>,
    /// A plan icon held down (`timed`).
    hold: timed::Hold,
    run_reader: run_use::Reader,
    ac: Option<bool>,
    pct: Option<i32>,
    /// Warnings that came while a game held the screen, shown after it if still true.
    held: Vec<Notice>,
    /// Cards that came while Grab was open, shown once it has closed.
    grabbed: Vec<Card>,
    /// Grab is open, or a Glass window is being used (`hw::screen_taken`).
    grab: fn() -> bool,
    quit: bool,
    more: more::More,
    lid: lid::State,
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
    let number = |name: &str| {
        let i = args.iter().position(|a| a == name)?;
        args.get(i + 1)?.parse::<i32>().ok()
    };
    if let Some(slot) = number("--mode") {
        let gpu = number("--gpu").and_then(gpu_arg);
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
        } else if forward_mode(slot, gpu) {
            Ok(())
        } else {
            switch_and_exit(slot, gpu)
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
    // Before the device is built: the lens' privacy check starts with it.
    glass_sys::tint::load();
    glass_ui::glass_surface(Some(glass_ui::GlassSurface::PANEL));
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
        panel_closed: None,
        turning: None,
        going: None,
        card_due: false,
        popup: None,
        guard: TrayGuard::default(),
        started: Instant::now(),
        gpu_target: None,
        icon: (HICON::default(), String::new()),
        stats_at: Instant::now(),
        settle: Vec::new(),
        glass: look_epoch(),
        tone: Tone::windows(),
        liquid: None,
        config_due: None,
        clear_switch: None,
        hold: Default::default(),
        run_reader: Default::default(),
        ac: None,
        pct: None,
        held: Vec::new(),
        grabbed: Vec::new(),
        grab: hw::screen_taken,
        quit: false,
        trimmed: None,
        parked: None,
        more: more::More::new(preview, wake),
        lid: lid::State::default(),
        advice: advice::Advice::new(preview),
    };
    app.tray(NIM_ADD)?;
    look::load_glass();
    app.prewarm();
    app.more_start();
    app.advice_start();
    // SAFETY: registrations for our own window; Windows sends the current value once at once.
    unsafe {
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        for g in [AC_SOURCE, BATTERY_PCT, LID_SWITCH] {
            let _ =
                RegisterPowerSettingNotification(HANDLE(hwnd.0), &g, DEVICE_NOTIFY_WINDOW_HANDLE);
        }
    }
    // A screen change wakes the loop, so paused drawing resumes at once.
    let _screen = glass_sys::screen::subscribe(move || wake.now());
    let config = config_watch();
    // A dragged glass slider arrives as a window message; its saved file by event, no polling.
    let _glass = glass_core::settings_dir()
        .and_then(|d| glass_sys::preview::Changes::new(&d, glass_sys::tint::load).ok());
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
    let signals: Vec<HANDLE> = config.into_iter().chain(app.lid_signals()).collect();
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
        let stepped = app.step(config);
        if stepped.is_err() {
            app.more_stop(); // paused apps are resumed on this way out too
        }
        stepped?;
        if app.panel.is_some() && !app.model.status.game {
            if !glass_sys::screen::off() {
                super::art::tick();
            }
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

/// `--gpu`: Eco or Standard. Ultimate needs a restart, so nobody gets it without being asked.
fn gpu_arg(gpu: i32) -> Option<i32> {
    [core::ECO, core::STANDARD].contains(&gpu).then_some(gpu)
}

/// Hands `--mode` to the instance already running (its worker owns every write); false if none.
/// The GPU goes along as one more than its number; 0: the one that pairs with the mode.
fn forward_mode(slot: i32, gpu: Option<i32>) -> bool {
    // SAFETY: finds our own hidden window by class and title and posts it a number.
    unsafe {
        let msg = RegisterWindowMessageW(MODE_NAME);
        msg != 0
            && FindWindowW(CLASS, w!("ModePicker V2")).is_ok_and(|h| {
                let gpu = LPARAM(gpu.map_or(0, |g| g as isize + 1));
                PostMessageW(Some(h), msg, WPARAM(slot as usize), gpu).is_ok()
            })
    }
}

const V1_EXE: &str = r"C:\Program Files\G14 Tools\ModePicker\ModePicker.exe";

/// V1 `--mode <slot>`: switch with `gpu` or the one that pairs with it, wait for G-Helper, exit.
/// The exit code is the truth: a timed-out or refused switch is a failure.
fn switch_and_exit(slot: i32, gpu: Option<i32>) -> Result<()> {
    let mut p = hw::picker(Arc::default());
    let (id, _) = p.switch(slot, gpu);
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

/// A held "Going to hibernate" whose reason has gone: it was asked with nobody here for 5 minutes,
/// and someone has been since.
fn stale_hibernate(group: &str, idle_s: u64) -> bool {
    group == "hibernate" && idle_s < 300
}
#[test]
fn a_held_hibernate_card_needs_him_still_away() {
    assert!(stale_hibernate(card::awake_away().group, 3));
    assert!(!stale_hibernate(card::awake_away().group, 400));
    assert!(!stale_hibernate("advisor", 3));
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
        use glass_sys::picker_link;
        LINKS.set([picker_link::LID, picker_link::GAME].map(picker_link::message));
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
        // The bar and the Games window are never elevated either.
        for msg in LINKS.get() {
            let _ = ChangeWindowMessageFilterEx(hwnd, msg, MSGFLT_ALLOW, None);
        }
        // Elevated, Explorer's (medium) tray clicks and its restart broadcast are dropped
        // by UIPI unless allowed: the icon would do nothing, or vanish after Explorer restarts.
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_TRAY, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(hwnd, TASKBAR.get(), MSGFLT_ALLOW, None);
        Ok(hwnd)
    }
}

/// Our popups, tray menu, note and palette are not "outside" the panel.
fn pointer_on_own_window() -> bool {
    let (mut at, mut pid) = (POINT::default(), 0u32);
    // SAFETY: read-only pointer, hit test and owner process queries.
    unsafe {
        if GetCursorPos(&mut at).is_ok() {
            GetWindowThreadProcessId(WindowFromPoint(at), Some(&mut pid));
        }
        pid == GetCurrentProcessId()
    }
}

/// Whether a handle is signalled.
fn fired(h: HANDLE) -> bool {
    // SAFETY: non-blocking check of our own handle.
    unsafe { WaitForSingleObject(h, 0) == WAIT_OBJECT_0 }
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

// Keep the cloaked HWND and device for the next open, but release the
// previous panel's textures once the quick-reopen window has passed.
pub(super) fn retire_panel(ui: &Ui, host: &mut Host<'_>) -> Result<()> {
    host.set_tree(glass_ui::Node::leaf(1, 1, glass_ui::Paint::Empty)?)?;
    ui.trim_unmounted();
    Ok(())
}

impl<'a> App<'a> {
    fn theme(&self) -> Theme {
        let light = self.tone == Tone::Light;
        Theme::configured(light, self.model.more.settings.feature("glass"))
    }
    /// The open page in the panel's window, which keeps one height (the work area's) so that a
    /// page change never moves it: a window moves a frame before its content does.
    fn page(&self, hover: Option<usize>) -> Result<Frame> {
        panel::render(self.ui, self.theme(), &self.model, hover, self.model.max_h)
    }
    fn mode_colour(&self) -> u32 {
        let s = &self.model.status;
        s.mode().map_or(0, |m| mode_look(mode_title(&s.name(m))).0)
    }

    fn timeout(&self) -> Duration {
        let mut t = Duration::from_millis(1000);
        let now = Instant::now();
        let hold = self.hold.at();
        for d in [self.config_due, self.clear_switch, self.liquid, hold]
            .into_iter()
            .flatten()
        {
            t = t.min(d.saturating_duration_since(now));
        }
        if self.card_due {
            return Duration::ZERO;
        }
        // Batches wake the loop when they complete; their safety net is the latest wait.
        // (A turn under a closing panel waits for that one.)
        let closing = self.panel.as_ref().and_then(|p| p.closing.as_ref());
        let turning = self.turning.as_ref().filter(|_| closing.is_none());
        let closing = [
            closing,
            turning.map(|t| &t.done),
            self.popup.as_ref().and_then(|p| p.s.closing.as_ref()),
            self.going.as_ref().map(|g| &g.1),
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
        if let Some(d) = self.lid_due() {
            t = t.min(d);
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

    fn step(&mut self, config: Option<HANDLE>) -> Result<()> {
        if std::mem::take(&mut self.card_due) {
            self.step_card(true);
        }
        if let Some(p) = self.panel.as_mut().filter(|p| p.closing.is_none()) {
            p.hover_again();
        }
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
        // The bar, Dock and empty desktop never take the focus: a hook sees those presses.
        if self.more.away.pressed() && !pointer_on_own_window() {
            self.guard
                .blurred(self.started.elapsed().as_millis() as u64);
            self.close_panel();
        }
        let msgs: Vec<Msg> = INBOX.with(|i| i.borrow_mut().drain(..).collect());
        for m in msgs {
            let _ = self.on_msg(m);
        }
        if let Some(c) = config
            && fired(c)
        {
            // SAFETY: re-arms our own change notification.
            let _ = unsafe { FindNextChangeNotification(c) };
            // G-Helper writes in bursts: wait for it to settle (V1: 800 ms).
            self.config_due = Some(Instant::now() + Duration::from_millis(800));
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
                    .is_some_and(|sw| sw.id.is_none() && !sw.done);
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
        self.game_step();
        let _ = self.lid_step();
        let _ = self.advice_step();
        let r = self.timers();
        let _ = self.follow_glass();
        let _ = self.retone_card();
        let panel = self
            .panel
            .as_ref()
            .filter(|p| p.closing.is_none())
            .map(|p| p.host.hwnd().0 as isize);
        self.more
            .away
            // The sampled flag: this runs on every loop step, the full check is too dear for it.
            .watch(wants_watch(panel, self.preview, || self.model.status.game));
        self.sampler
            .watch(self.panel.is_some() || self.popup.is_some());
        self.trim_when_idle();
        r
    }

    /// V1 parity: with nothing on screen the working set goes back to Windows (idle under
    /// 15 MB, not 25-50), again every 5 minutes as idle work regrows it. The next open faults
    /// its pages back from the standby list (proof: ui::tests::open_after_trim).
    fn trim_when_idle(&mut self) {
        let shown = self.panel.is_some()
            || self.popup.is_some()
            || self.going.is_some()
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
        // (Mid-turn the rows on it are no longer the page's.)
        let still = self.turning.is_none();
        if let Some(p) = (self.panel.as_mut()).filter(|p| p.closing.is_none() && still) {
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
            self.lid_read();
        }
        if settled(&mut self.settle) {
            self.trim_panel()?;
            // The chip board came in as it was last seen: now the chips move.
            if self.model.view == View::Gpu
                && self.model.more.board != Some(self.model.status.gpu())
            {
                self.redraw_panel()?;
            }
        }
        if self.liquid.is_some_and(|d| now >= d) {
            self.liquid = None;
            self.liquid_tail()?;
        }
        self.hold_step(now)?;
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
            // while a page change still moves the plate either: the engine's mid-move reflow is
            // unproven for a parked, cloaked window and for a DPI change while parked.
            let moving = !std::mem::take(&mut self.settle).is_empty();
            super::pictures::stop(&p.host);
            panel::use_stop(&p.host, &p.frame);
            // Closed mid-turn: the next open finds the same rows, and the engine shows them only
            // as they stand.
            for k in self.turning.take().into_iter().flat_map(|t| t.gone) {
                // (Their slide too, not only the fade.)
                let _ = p.host.transition(k, Appear::NONE, false, self.motion);
            }
            if !self.model.status.game && !moving {
                super::art::release();
                p.host.park();
                p.host.out_of_reads(false);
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
        self.going = self.going.take().filter(|g| !g.1.finished());
        self.land_turn()?;
        // The panel it stood beside is gone: back to the corner, never from under the pointer.
        if self.popup.as_ref().is_some_and(|p| {
            p.aside
                && p.hovered_at.is_none()
                && p.close_at.is_none()
                && !self.by_panel(p.s.frame.tree.size(), p.s.host.scale())
        }) {
            self.step_card(false);
        }
        // Fresh stats every 2 s: the tray tip and an open panel follow them.
        if now - self.stats_at >= Duration::from_secs(2) {
            self.stats_at = now;
            let before = counted(&self.model);
            let order = self.apps_shown();
            self.hold_apps();
            self.model.stats = self.sampler.snapshot();
            self.model.now_ms = hw::now_ms();
            if self.panel.is_some() {
                self.count_from(Some(before));
                self.pass_apps(&order);
            }
            let _ = self.tray(NIM_MODIFY);
            let open = self.panel.as_ref().is_some_and(|p| p.closing.is_none());
            // One ask lasts a minute: a live list asks on for as long as it shows, unless the
            // screen is off.
            if open
                && !glass_sys::screen::off()
                && wants_again(self.model.view, self.model.stats.apps.is_some())
            {
                self.sampler.want_apps();
            }
            if open {
                self.redraw_panel()?;
            }
            if open
                && self.model.view == View::Apps
                && !self.model.status.game
                && !glass_sys::screen::off()
            {
                self.calm_look();
            }
            if open && is_live(self.model.view) {
                self.icon_look();
            }
            if fans_live(self.model.view, open, glass_sys::screen::off()) {
                self.read_fan_speeds();
            }
            self.maybe_suggest();
            self.show_held()?;
        }
        // The popup's countdown (its line runs on the compositor, see `countdown`).
        let mut close = false;
        let mut redraw = false;
        let (popup_ui, theme, motion) = (self.ui, self.theme(), self.motion);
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
                    p.countdown(now, motion);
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
                if steps(motion) {
                    p.countdown(now, motion);
                }
                if p.card.tiles.is_some() {
                    redraw = true;
                } else {
                    let label = card::countdown_label(
                        popup_ui,
                        theme.toned(p.tone),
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
            let dot = badge(awake, s.held());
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
            self.more.tray_sent = None;
        }
        let mut tip = self.model.friendly();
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
        } else if s.heat_pause {
            tip += &format!("{DOT}charging paused, hot");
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
        if op == NIM_MODIFY && !tray_stale(self.more.tray_sent.as_deref(), &tip) {
            return Ok(());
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
            let mut sent = Shell_NotifyIconW(op, &d).as_bool();
            if !sent && op == NIM_MODIFY {
                sent = Shell_NotifyIconW(NIM_ADD, &d).as_bool();
            }
            self.more.tray_sent = sent.then_some(tip);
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
        look::load_glass();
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
        // Also reached when the styled menu fails later, by which time a game may be up.
        if self.in_game() {
            return Ok(None);
        }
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
                self.open_on(View::Alerts)?;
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
                        // Reverse a closing Home in place; a closing sub-page is rebuilt as Home.
                        if self.model.view != View::Home {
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
                self.sampler.poke();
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
                self.sampler.poke();
                self.send(Cmd::Event(Event::Resume));
                self.more_resume();
                self.lid_again();
            }
            Msg::Unlock => self.lid_again(),
            Msg::LidClosed(closed) => self.lid.closed = closed,
            Msg::EndSession => self.quit = true,
            Msg::Mode(slot, gpu) => self.send(Cmd::Mode(slot, gpu)),
            Msg::Lid(kind, value) => self.lid_hear(kind, value),
            Msg::Game(on_charger, on_battery) => self.more.v2.game = (on_charger, on_battery),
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
            self.going = None;
            self.space_look(None);
            self.forget_runs();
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
                // A finished line (a footer note) is not waiting for an id.
                if let Some(s) = self.switching_mut().filter(|s| s.id.is_none() && !s.done) {
                    s.id = Some(id);
                    if screen {
                        s.line += &format!("{DOT}RTX left on: a screen uses it");
                    }
                }
            }
            Reply::Unavailable => {
                if let Some(s) = self.switching_mut() {
                    s.line = "G-Helper unavailable".into();
                    (s.done, s.ok) = (true, false);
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
                    let actual = d.actual.map(|m| self.model.title_of(m));
                    let mut ok = false;
                    if let Some(s) = self.switching_mut() {
                        let (mut line, good) = result_line(plan_title(s.plan), &d, actual);
                        // A held RTX may legally leave a power-only switch.
                        // Never imply that Eco was applied in that case.
                        if good && saves_gpu(s.plan) && status.gpu() != core::ECO {
                            line = format!("{}{DOT}Eco skipped, GPU unchanged", plan_title(s.plan));
                        }
                        (s.line, s.done, s.ok) = (line, true, good);
                        ok = good;
                    }
                    self.finish_switch(ok)?;
                } else if d.request.origin == core::Origin::Back {
                    self.timed_over(&d)?;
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
            Reply::Limit(r) => {
                if matches!(r, Err(core::LimitError::Device(_))) {
                    self.sound(Chime::Error);
                }
                self.show_card(card::limit(&r))?;
            }
            Reply::Trip { on, ok } => {
                if !ok {
                    self.sound(Chime::Error);
                }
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
        if !self.in_game() && !(self.grab)() {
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

    /// Glass sounds, for what he did here, once it took or failed. The sound's own thread looks
    /// at the switch, a game and a call; previews and tests are silent.
    fn sound(&self, s: Chime) {
        if self.more.gate.allow() {
            glass_sys::sounds::play(s);
        }
    }
    /// The same for a switch: on, or off.
    fn toggle_sound(&self, on: bool) {
        self.sound(if on {
            Chime::ToggleOn
        } else {
            Chime::ToggleOff
        });
    }

    /// A held card or warning, once the game or Grab is gone and nothing else is showing.
    fn show_held(&mut self) -> Result<()> {
        if self.held.is_empty() && self.grabbed.is_empty()
            || self.popup.is_some()
            || self.in_game()
            || (self.grab)()
        {
            return Ok(());
        }
        if !self.grabbed.is_empty() {
            let c = self.grabbed.remove(0);
            let c = if stale_hibernate(c.group, crate::extras::os::idle_s()) {
                self.more.timeout = None;
                card::awake_using()
            } else {
                c
            };
            return self.show_card(c);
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
            _ => {
                self.sound(Chime::Error);
                Card::info(
                    "GPU MODE",
                    "No confirmation",
                    vec![card::ok(format!("G-Helper didn't confirm {}", name(g)))],
                )
            }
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
        if !ok {
            self.sound(Chime::Error);
        }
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
                    p.wheeled = false;
                    p.scroll_to(id)?;
                }
                self.hover(w, Some(id))
            }
            Ui_::Activate(id) => {
                self.press(w, None)?;
                self.slide_done(w)?;
                if self.hold.end() {
                    return Ok(());
                }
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
                // Esc ends a hotkey recording, then clears a note search, then goes back.
                Which::Panel if self.stop_recording() => self.redraw_panel(),
                Which::Panel
                    if self.model.view == View::Notes
                        && !self.model.more.v2.note_query.is_empty() =>
                {
                    self.model.more.v2.note_query.clear();
                    self.redraw_panel()
                }
                Which::Panel if self.model.view != View::Home => {
                    let to = self.back_view();
                    self.show_view(to)
                }
                Which::Panel if self.model.timing.is_some() => self.time_plan(None),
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
                } else if ch.eq_ignore_ascii_case(&'t') {
                    // On a focused plan icon, what holding it does.
                    let at = self.panel.as_ref().and_then(|p| p.hover);
                    if let Some(plan) = at.and_then(|id| self.plan_at(id)) {
                        return self.time_plan(Some(plan));
                    }
                }
                Ok(())
            }
            // Volume sliders follow the pointer and the wheel; other targets press down.
            Ui_::Press(id) => {
                // On the typing pages Space and Enter belong to the text, not the clicked row.
                if let Some(p) = self.panel.as_mut().filter(|_| w == Which::Panel)
                    && matches!(self.model.view, View::Notes | View::Ask)
                {
                    p.input.set_navigation_focus(None);
                }
                let plan = (w == Which::Panel).then(|| self.plan_at(id)).flatten();
                self.hold.press(plan, Instant::now());
                self.press(w, Some(id))?;
                self.slide(w, id, None)
            }
            Ui_::Context(id) if w == Which::Panel => match self.plan_at(id) {
                Some(plan) => self.time_plan(Some(plan)),
                None => Ok(()),
            },
            Ui_::Move(id) if w == Which::Panel => self.touch(Some(id)),
            Ui_::Drag(id, ..) => {
                self.touch((w == Which::Panel).then_some(id))?;
                self.slide(w, id, None)
            }
            Ui_::Release(_) | Ui_::Cancel => {
                self.hold.end();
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
                    p.wheeled = true;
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
            } else if !matches!(hit.act, Act::Volume(_) | Act::SpaceName | Act::GraphTouch)
                && !motion.instant
            {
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
                self.touch(h)?;
                let (ui, t) = (self.ui, self.theme());
                if let Some(p) = self.panel.as_mut().filter(|p| p.hover != h) {
                    let old = std::mem::replace(&mut p.hover, h);
                    if tint_hover(p, old, h, self.motion) {
                        plan_hover(ui, t, &mut p.host, &p.frame, old, h, self.motion);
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
                            p.countdown(now, self.motion);
                        }
                        (Some(at), None) => {
                            p.paused += now - at;
                            p.hovered_at = None;
                            p.countdown(now, self.motion);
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
            let last = self.model.status.mode().map(|m| self.model.title_of(m));
            p.switching = Some(Switching {
                plan: *plan,
                id: None,
                line: pending_line(*plan, last.as_deref(), self.model.status.gpu()),
                done: false,
                ok: false,
            });
            // A missing worker reply must not pin the card indefinitely.
            // This only dismisses the view. It never retries a plan change.
            p.close_at = Some(Instant::now() + Duration::from_secs(30));
            p.countdown(Instant::now(), self.motion);
            self.send(Cmd::Plan(*plan, Some(ac)));
            return self.redraw_popup();
        }
        // A popup's button to a page: the panel opens on it.
        if let (Which::Popup, Act::Open(v)) = (w, &a) {
            let v = *v;
            self.dismiss();
            // A card left up when a game started must not bring the panel over it.
            if self.in_game() {
                return Ok(());
            }
            return self.open_on(v);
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
            Act::Back => {
                let to = self.back_view();
                self.show_view(to)?;
            }
            Act::Open(v) => {
                note_from(&mut self.more.trail, m.view, v);
                self.show_view(v)?;
            }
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
            Act::Timing(plan) => self.time_plan(plan)?,
            Act::Plan(p) | Act::PlanFor(p, _) => {
                // One request at a time (V1 ignored picks while one was pending).
                if m.switching.as_ref().is_some_and(|s| !s.done) {
                    return Ok(());
                }
                let last = m.status.mode().map(|x| m.title_of(x));
                let ask = command(&a, m);
                self.model.switching = Some(Switching {
                    plan: p,
                    id: None,
                    line: pending_line(p, last.as_deref(), m.status.gpu()),
                    done: false,
                    ok: false,
                });
                self.model.timing = None;
                self.clear_switch = None;
                if let Some(c) = ask {
                    self.send(c);
                }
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
                // His own pick ends a heat pause; none starts for half an hour.
                self.more.heat.by_hand(hw::now_ms());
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
                self.pick_run(i)?;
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
            return;
        }
        if let Ok(g) = self.gemini.try_lock() {
            t.ai_off = g.unavailable();
            t.paused = g.paused();
        }
        // The other providers' keys count too; also saves the day count and cool-downs.
        self.advice_usage();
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

    /// V1 StartCheck: read this PC (about 20 s), then ask Gemini with web search, else the
    /// other AI providers (up to 45 s).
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
        let (cloud, preview) = (self.advice.cloud.clone(), self.preview);
        std::thread::spawn(move || {
            let titles = ::ai::Net::window_titles(&::ai::Live(glass_sys::app_names::known));
            let sn = check::collect(&mach, has_window, &titles);
            let _ = back.send(Back::Collected(sn.clone()));
            wake.now();
            let (r, note) = if preview {
                (None, Some("Preview: Gemini off".into()))
            } else {
                // Both are held only if Gemini fails: this order, and the UI only try-locks them.
                match g.lock() {
                    Ok(mut g) => check::ask(&mut g, || cloud.lock(), &sn),
                    Err(_) => (None, Some("The check failed".into())),
                }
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
                if let planner::Applied::Stopped { game: false, .. } = r {
                    self.sound(Chime::Error);
                }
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
                self.model.tune.check.snap = Some(sn);
                // The last known state: the check thread is about to hold the locks.
                let asking = self.model.tune.ai_off.is_none() || panel::cloud(&self.model);
                self.model.tune.check.stage =
                    asking.then(|| format!("Asking AI{DOT}up to 45 seconds"));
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
        let area = self.work_area();
        fit_panel(&mut self.model.max_h, area, primary_scale());
        if let Ok(f) = self.page(None)
            && let Ok(host) = self.ui.host(Kind::Popup, &f.tree, 0, false)
        {
            host.park();
            super::pictures::stop(&host);
            self.parked = Some((host, Some(Instant::now())));
        }
    }

    fn open_panel(&mut self) -> Result<()> {
        self.open_on(View::Home)
    }
    /// The panel, open on `v` from its first frame on.
    fn open_on(&mut self, v: View) -> Result<()> {
        self.card_due = self.popup.as_ref().is_some_and(|p| !p.aside);
        if let Some(p) = self.panel.as_mut() {
            // Opened again while it closes: it turns back from where it is.
            let was_closing = p.closing.take().is_some();
            if was_closing {
                p.host.out_of_reads(false);
                // Batches that landed while it closed skipped their trim (`trim_panel`).
                if self.settle.is_empty() {
                    self.trim_panel()?;
                }
                let Some(p) = self.panel.as_mut() else {
                    return Ok(());
                };
                p.focus = Some(p.host.show_menu()?);
                let _ = p.host.transition(look::ROOT, PANEL_IN, false, self.motion);
            }
            // "Open control panel" leaves an open page as it is.
            if v != View::Home || (was_closing && self.model.view != View::Home) {
                self.show_view(v)?;
            }
            return Ok(());
        }
        self.settle.clear();
        self.turning = None;
        look::load_glass();
        self.more_motion();
        self.start_note_timer();
        let m = &mut self.model;
        self.more.trail.clear();
        self.more.tab_scroll.clear();
        m.view = View::Home;
        m.run_pick = None;
        m.timing = None;
        m.stats = self.sampler.last();
        m.now_ms = hw::now_ms();
        // The numbers count up from zero from the first frame on.
        if v == View::Home {
            self.count_from(None);
        } else {
            // Home is never drawn on the way to another page (B141).
            self.enters(v, View::Home);
            self.model.view = v;
            self.count_page(v);
        }
        self.tone = Tone::windows();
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
        // The level may have changed while the panel was closed: the first frame says the one
        // that holds now (the device and apps follow with the full read).
        if let Some(s) = self.model.more.sound.as_mut()
            && let Ok((level, muted)) = glass_sys::status::master_volume()
        {
            (s.volume, s.muted) = ((level * 100.).round().clamp(0., 100.) as u8, muted);
        }
        let mut frame = self.page(None)?;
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
            frame = self.page(None)?;
            host.set_tree(frame.tree.clone())?;
        }
        let at = panel_origin(&frame, s);
        host.place(at, 0., 0)?;
        // Dark or light goes by what lies behind, known before the first frame shows.
        let tone = look::tone_behind(self.theme(), &frame, s, at);
        if std::mem::replace(&mut self.tone, tone) != tone {
            frame = self.page(None)?;
            host.set_tree(frame.tree.clone())?;
        }
        host.hit_area(&[frame.area()])?;
        look::unclip_body(&host)?;
        frame.install(&host)?;
        let focus = host.show_menu()?;
        super::art::loops(&host, &frame, self.more.plan_motion.live);
        timed::timed_ring(&host, None, &frame, self.motion)?;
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
            input: click_input(),
            hover: None,
            focus: Some(focus),
            closing: None,
            pressed: None,
            bound: None,
            scale: s,
            space: None,
            turned: None,
            wheeled: false,
        });
        if let Some(p) = self.panel.as_mut() {
            p.bind_scroll()?;
            p.input.report_moves(p.frame.marks.touch.is_some());
        }
        if v == View::Space {
            // The look at the disk starts only with a panel to stop it.
            self.space_view(v);
            self.redraw_panel()?;
        }
        self.sound_request();
        self.count_sizes();
        self.maybe_suggest();
        Ok(())
    }

    fn close_panel(&mut self) {
        let v2 = &mut self.model.more.v2;
        v2.apps_more = false;
        v2.held = None;
        v2.held_live.clear();
        v2.passed.clear();
        self.card_due = false;
        self.stop_recording();
        self.space_look(None);
        self.forget_runs();
        self.model.touch_at = None;
        self.sampler.want_gpu(false);
        let motion = self.motion;
        let Some(p) = self.panel.as_mut().filter(|p| p.closing.is_none()) else {
            return;
        };
        // Its window is as tall as the screen: a card that goes to the corner now would take the
        // closing panel into its glass.
        p.host.out_of_reads(true);
        let out = p.host.batched(|h| h.leave(look::ROOT, PANEL_OUT, motion));
        self.panel_closed = Some(Instant::now());
        match out {
            Ok(b) => {
                p.closing = Some(b);
                p.focus = None;
            }
            Err(_) => self.panel = None,
        }
        // `settle` stays: a reopen that turns the panel back still trims once the plate lands.
        self.liquid = None;
        self.model.motion = Default::default();
    }

    fn back_view(&mut self) -> View {
        let here = self.model.view;
        match self.more.trail.iter().position(|t| t.0 == here) {
            Some(i) => self.more.trail.remove(i).1,
            None => here.back(),
        }
    }

    /// What opening `v` after `old` asks for and lets go, before it is drawn.
    fn enters(&mut self, v: View, old: View) {
        if v == View::Plan && old != View::Review {
            self.model.tune.suggestion = None;
        }
        if matches!(v, View::Tune | View::Key | View::Check | View::Plan) {
            self.refresh_ai();
        }
        if v.wants_apps() {
            self.sampler.want_apps();
        }
        self.model.timing = None;
        if v != View::Apps {
            self.model.more.v2.apps_more = false;
            self.model.more.v2.held = None;
        }
        if v != old {
            self.model.more.v2.passed.clear();
            self.model.more.v2.held_live.clear();
        }
        self.model.touch_at = None;
        self.sampler.want_gpu(v == View::Gpu);
        if v != View::Session {
            self.forget_runs();
        }
        self.more_view(v);
        self.space_view(v);
    }

    /// Turns to `v`. A lower page lets the old rows leave first.
    fn show_view(&mut self, v: View) -> Result<()> {
        if v == View::Home {
            self.more.trail.clear();
        }
        if v != View::Hotkeys {
            self.stop_recording();
        }
        let old = self.model.view;
        // The page as it stands: opening the next one changes what this one would show.
        let mut leaving = self.panel.is_some().then(|| self.model.clone());
        let at = self
            .panel
            .as_mut()
            .and_then(|p| p.input.scroller())
            .and_then(|s| s.position().ok())
            .unwrap_or(0.);
        let back_to = (old != v)
            .then(|| tab_scroll(&mut self.more.tab_scroll, old, at, v))
            .flatten();
        self.enters(v, old);
        if self.panel.is_none() {
            return Ok(());
        }
        // The new page's rows come in from the right, the old ones leave left (`animate_page`).
        self.model.view = v;
        if old != v {
            // What counted up was the old page's; a live page's number counts up from zero.
            self.count_page(v);
        }
        if let Some(t) = &mut self.turning {
            // What went is still going: the page that stands open then is the one that comes.
            if old != v {
                t.back_to = back_to;
            }
            self.maybe_suggest();
            return Ok(());
        }
        let next = self.page(None)?;
        let Some(p) = self.panel.as_mut() else {
            return Ok(());
        };
        let (hover, down) = (p.hover, next.card[1] as i32 - p.frame.card[1] as i32);
        let motion = self.motion;
        // (Tabs keep their header and its pill, and old rows are cut under it: with full motion
        // they need no wait.)
        let waits = motion.fade || !(is_tab(old) && is_tab(v));
        if old != v && waits && !motion.instant && down > 0 && p.closing.is_none() {
            p.hover = None;
            self.turning = Some(turn_out(p, &next, back_to, motion)?);
            self.maybe_suggest();
            return Ok(());
        }
        // The old page's rows learn to leave like a page (same keys and look, no animation).
        let leaving = leaving.as_mut().map(|m| {
            m.motion.page_out = Some(down);
            panel::render(self.ui, self.theme(), m, hover, m.max_h)
        });
        if let (Some(p), Some(Ok(f))) = (self.panel.as_mut(), leaving)
            && f.card == p.frame.card
            && f.tree.size() == p.frame.tree.size()
        {
            p.host.set_tree(f.tree)?;
        }
        if let Some(p) = self.panel.as_mut() {
            p.hover = None;
        }
        self.present_page(next, self.motion, old != v, back_to.unwrap_or(0.), false)?;
        if let Some(y) = back_to
            && let Some(s) = self.panel.as_mut().and_then(|p| p.input.scroller())
        {
            s.drag_to(y)?;
        }
        self.maybe_suggest();
        Ok(())
    }
    /// What `turn_out` took away is gone: the page that is open now comes in at its own height.
    fn land_turn(&mut self) -> Result<()> {
        let open = self.panel.as_ref().is_some_and(|p| p.closing.is_none());
        let Some(t) = self.turning.take_if(|t| open && t.done.finished()) else {
            return Ok(());
        };
        // Its number counts from now: nobody saw it yet.
        self.count_page(self.model.view);
        let (next, motion) = (self.page(None)?, self.motion);
        self.present_page(next, motion, true, t.back_to.unwrap_or(0.), true)?;
        let Some(p) = self.panel.as_mut() else {
            return Ok(());
        };
        if let (Some(y), Some(s)) = (t.back_to, p.input.scroller()) {
            s.drag_to(y)?;
        }
        // Back on the page they were of, or on one that has them too: they come in again.
        for &(k, _) in p.frame.marks.rows.iter().filter(|r| t.gone.contains(&r.0)) {
            p.host.transition(k, Appear::ENTER, false, motion)?;
        }
        Ok(())
    }

    /// Re-renders the open panel for new data or hover: every change animates (FLIP, entrances,
    /// exits, label crossfades); a plan change is the owner's "Liquid" pick.
    fn redraw_panel(&mut self) -> Result<()> {
        // (Mid-turn the page is drawn when it comes, with what is known then.)
        if self.more.drag.is_some() || self.turning.is_some() {
            return Ok(());
        }
        self.reseat()?;
        let Some(p) = self.panel.as_ref().filter(|p| p.closing.is_none()) else {
            return Ok(());
        };
        // Only a mode the open panel really draws counts as seen.
        if self.model.view == View::Gpu && self.settle.is_empty() {
            self.model.more.board = Some(self.model.status.gpu());
        }
        let (hover, was) = (p.hover, p.frame.marks.blob);
        let plan = self.more.plan_motion;
        // When the cell is unchanged its old position produces exactly the
        // normal selector. Render once even on a change of plan.
        if plan.live {
            self.model.motion.blob_tail = was;
        }
        let frame = self.page(hover);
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
        let Some(p) = self.panel.as_ref().filter(|p| p.closing.is_none()) else {
            return Ok(());
        };
        let f = self.page(p.hover)?;
        self.present(f, self.more.plan_motion)
    }

    /// Shows `next` on the open panel: it animates in place, bottom edge still, whatever its
    /// height. Once the compositor says the animation completed, clicks above a shorter card
    /// go through again (`trim_panel`).
    fn present(&mut self, next: Frame, motion: Motion) -> Result<()> {
        self.present_page(next, motion, false, 0., false)
    }
    /// `turn`: another page (its rows come in as one).
    /// `back_to`: where a turned page will be scrolled to (physical px).
    /// `bare`: as in `Wave`.
    fn present_page(
        &mut self,
        next: Frame,
        motion: Motion,
        turn: bool,
        back_to: f32,
        bare: bool,
    ) -> Result<()> {
        let still = self.turning.is_none();
        let Some(p) = (self.panel.as_mut()).filter(|p| p.closing.is_none() && still) else {
            return Ok(());
        };
        let ran = p.turned.as_ref().map_or(f32::MAX, |(at, ..)| {
            at.elapsed().as_secs_f32() * 1000. * motion.speed
        });
        let going = match &p.turned {
            Some((_, left, _)) if ran < look::PAGE_GONE => left.as_slice(),
            _ => &[],
        };
        let since = if turn { 0. } else { ran };
        let top = p.turned.as_ref().map_or(0, |t| t.2);
        let scrolled = p.input.scroller().and_then(|s| s.position().ok());
        let scrolled = scrolled.unwrap_or(0.) / p.host.scale();
        let lands = if turn {
            back_to / p.host.scale()
        } else {
            scrolled
        };
        let waiting = !self.settle.is_empty();
        let (shown, batch) = animate_page(
            &mut p.host,
            &p.frame,
            next,
            motion,
            waiting,
            Wave {
                since,
                going,
                scrolled,
                lands,
                top,
                bare,
            },
        )?;
        self.settle.extend(batch);
        let old = std::mem::replace(&mut p.frame, shown);
        if turn {
            // (Before a bare turn the old rows went already: coming back they enter like any other.)
            let left = if bare {
                Vec::new()
            } else {
                old.marks.rows.iter().map(|r| r.0).collect()
            };
            p.turned = Some((Instant::now(), left, wave_top(&old, &p.frame)));
        }
        p.frame.install(&p.host)?;
        p.bind_scroll()?;
        // A new soft edge set the band's clip to the new height: rows still sliding show again.
        if let Some((_, vp, _)) = p.frame.scroll
            && p.frame.card[3] < old.card[3]
        {
            look::open_band(&p.host, vp, old.card[3] - p.frame.card[3])?;
        }
        look::drop_hops(&p.host, &old, &p.frame, motion)?;
        if !turn {
            p.ease_scroll(scrolled, motion)?;
        }
        p.keys = p.frame.keys();
        if p.pressed.is_some_and(|k| !p.keys.contains(&k)) {
            p.pressed = None;
        }
        plan_change(&mut p.host, &old, &p.frame, self.more.plan_motion);
        panel::use_moves(&p.host, &old, &p.frame, motion)?;
        // Only the battery log's graph follows the pointer.
        p.input.report_moves(p.frame.marks.touch.is_some());
        Ok(())
    }

    /// The glass slider moved, here or in another Glass process, or its saved file or Windows'
    /// look changed: the open windows take the new inner fills (glass-ui retunes the plates
    /// itself), and cross-fade when their tone is another one now.
    fn follow_glass(&mut self) -> Result<()> {
        let now = look_epoch();
        if std::mem::replace(&mut self.glass, now) == now {
            return Ok(());
        }
        let (solid, motion) = (glass_sys::tint::solid(), self.motion);
        let was = self.tone;
        if let Some(p) = self.panel.as_ref().filter(|p| p.closing.is_none()) {
            self.tone = look::still_tone(p.host.tone(), solid, was);
        }
        if let Some(p) = self.popup.as_mut().filter(|p| p.s.closing.is_none()) {
            p.tone = look::still_tone(p.s.host.tone(), solid, p.tone);
        }
        self.lay_panel((self.tone != was).then_some(motion))?;
        self.redraw_popup()
    }

    /// The screen's scale changed under the open panel: fitted and placed again.
    fn reseat(&mut self) -> Result<()> {
        let Some((s, hover)) = self
            .panel
            .as_ref()
            .filter(|p| p.closing.is_none() && p.scale != p.host.scale())
            .map(|p| (p.host.scale(), p.hover))
        else {
            return Ok(());
        };
        let area = self.work_area();
        fit_panel(&mut self.model.max_h, area, s);
        let f = self.page(hover)?;
        if let Some(p) = self.panel.as_mut() {
            p.scale = s;
            p.host.set_tree_at(f.tree.clone(), panel_origin(&f, s))?;
            p.host.hit_area(&[f.area()])?;
            p.frame = f;
            // The scroll and its soft edges are measured in pixels.
            p.bind_scroll()?;
        }
        Ok(())
    }

    /// Re-renders without animating (a slider's layout catching up with its drag).
    fn sync_panel(&mut self) -> Result<()> {
        self.lay_panel(None)
    }
    /// `turned`: from dark to light or back, so ink and glass cross-fade.
    fn lay_panel(&mut self, turned: Option<Motion>) -> Result<()> {
        let still = self.turning.is_none();
        let Some(p) = (self.panel.as_ref()).filter(|p| p.closing.is_none() && still) else {
            return Ok(());
        };
        let f = self.page(p.hover)?;
        let Some(p) = self.panel.as_mut() else {
            return Ok(());
        };
        // A slider can update during a page transition. Only a real size
        // change needs the animated resize.
        if f.card != p.frame.card {
            return self.redraw_panel();
        }
        match turned {
            Some(motion) => p.host.retone(f.tree.clone(), motion)?,
            None => drop(p.host.set_tree(f.tree.clone())?),
        }
        f.install(&p.host)?;
        super::art::loops(&p.host, &f, self.more.plan_motion.live);
        timed::timed_ring(&p.host, Some(&p.frame), &f, self.motion)?;
        p.keys = f.keys();
        p.frame = f;
        p.bind_scroll()
    }
    /// The page finished animating: only the card takes clicks, the room above it lets them
    /// through.
    fn trim_panel(&mut self) -> Result<()> {
        let Some(p) = self.panel.as_ref().filter(|p| p.closing.is_none()) else {
            return Ok(());
        };
        look::unclip_body(&p.host)?;
        look::uncut_rows(&p.host, &p.frame)?;
        Ok(p.host.hit_area(&[p.frame.area()])?)
    }

    // ---- Popups ----

    /// A card of this size (DIP) stands beside the panel: the panel is open, or closed a moment
    /// ago with the pointer still on the corner. A click on its way to a header button must not
    /// land on a card's button.
    fn by_panel(&self, (w, h): (u32, u32), s: f32) -> bool {
        let just = |t: Instant| t.elapsed() < Duration::from_secs(2);
        let open = self.panel.as_ref().is_some_and(|p| p.closing.is_none());
        let closed = self.panel_closed.is_some_and(just);
        let pointer = || {
            let mut at = POINT::default();
            // SAFETY: read-only pointer position.
            unsafe { GetCursorPos(&mut at) }.ok().map(|()| at)
        };
        let [x, y] = card_origin(self.work_area(), w, s, false);
        let px = |v: u32| (v as f32 * s).round() as i32;
        let card = RECT {
            left: x,
            top: y,
            right: x + px(w),
            bottom: y + px(h),
        };
        beside_panel(open, closed, pointer, card)
    }
    /// The panel opened under a card in the corner, or the one it stood beside closed: the card
    /// goes over to where it belongs now. That is a window of its own, which has read what lies
    /// behind it before it shows; the old one leaves as it comes, so there is always a card.
    fn step_card(&mut self, aside: bool) {
        let motion = self.motion;
        let moves = |p: &mut Popup| p.s.closing.is_none() && p.aside != aside;
        let Some(mut p) = self.popup.take_if(moves) else {
            return;
        };
        let now = Instant::now();
        if let Some(at) = p.hovered_at.take() {
            p.paused += now.saturating_duration_since(at);
        }
        let (left, sw) = (p.left(now), p.switching.as_ref());
        let new = self.raise_card(&p.card, sw, left, p.secs, Some(aside), |_| ());
        let Ok((s, tone, _)) = new else {
            return;
        };
        // Both the same way: the old one starts off to where the new one lands.
        let way = if aside { -1. } else { 1. };
        let enter = Appear {
            offset: [-12. * way, 0.],
            ..POPUP_IN
        };
        let _ = s.host.transition(look::ROOT, enter, false, motion);
        let mut old = std::mem::replace(&mut p.s, s).host;
        (p.tone, p.aside) = (tone, aside);
        p.countdown(now, motion);
        self.popup = Some(p);
        let out = Appear {
            offset: [8. * way, 0.],
            ..POPUP_OUT
        };
        let done = old.batched(|h| h.leave(look::ROOT, out, motion));
        self.going = done.ok().map(|done| (old, done));
    }

    fn show_card(&mut self, c: Card) -> Result<()> {
        if self.in_game() {
            return Ok(());
        }
        // Over Grab it would lie on what is being picked there.
        if (self.grab)() {
            more::keep(&mut self.grabbed, c);
            return Ok(());
        }
        let mut replaced = self.popup.take();
        let going = self.going.take();
        self.more_motion();
        // A card can come before the panel was ever opened: take the switches as they are now.
        look::load_glass();
        let secs = c.timeout_ms / 1000;
        // The card it replaces stays until this one shows if this one takes over its picture.
        // Any other is gone before the screen is read, or it would be in this one's background.
        let had = replaced.is_some() || going.is_some();
        drop(going);
        let placed = |new| {
            replaced = replaced.take().filter(|p| {
                let old = (p.s.frame.tree.size(), p.aside);
                hands_over(old, p.s.host.tone().is_some(), new)
            });
            if had && replaced.is_none() {
                let _ = glass_ui::flush_frame();
            }
        };
        let (s, tone, aside) = self.raise_card(&c, None, 1., secs, None, placed)?;
        drop(replaced);
        let _ = (s.host).transition(look::ROOT, POPUP_IN, false, self.motion);
        let now = Instant::now();
        let popup = Popup {
            s,
            tone,
            secs,
            card: c,
            shown: now,
            paused: Duration::ZERO,
            hovered_at: None,
            close_at: None,
            switching: None,
            aside,
        };
        popup.countdown(now, self.motion);
        self.popup = Some(popup);
        Ok(())
    }
    /// A card's own window, placed (`aside`; None: where it belongs now), with its ink picked
    /// from what lies behind that place, and shown. `placed` hears its size and place before the
    /// screen is read.
    fn raise_card(
        &self,
        card: &Card,
        switching: Option<&Switching>,
        left: f32,
        secs: u64,
        aside: Option<bool>,
        placed: impl FnOnce(Place),
    ) -> Result<(Surface<'a>, Tone, bool)> {
        let _live = look::LiveGlass::on();
        let mut tone = Tone::windows();
        let t = self.theme();
        let draw = |tone| {
            let t = t.toned(tone);
            card::render(self.ui, t, card, &self.model, None, switching, left, secs)
        };
        let mut f = draw(tone)?;
        // Kind::Bar never takes focus from the app you are in (V1 popups didn't either).
        // (A test's window is a hidden one: it refuses to show, which is no error there.)
        let percent = if cfg!(test) { 200 } else { 0 };
        let mut host = self.ui.host(Kind::Bar, &f.tree, percent, false)?;
        let s = host.scale();
        let aside = aside.unwrap_or_else(|| self.by_panel(f.tree.size(), s));
        let at = card_origin(self.work_area(), f.tree.size().0, s, aside);
        host.place(at, 0., 0)?;
        placed((f.tree.size(), aside));
        let behind = look::tone_behind(t, &f, s, at);
        if std::mem::replace(&mut tone, behind) != behind {
            f = draw(tone)?;
            host.set_tree(f.tree.clone())?;
        }
        f.install(&host)?;
        let shown = host.show_inactive();
        if !cfg!(test) {
            shown?;
        }
        let s = Surface {
            keys: f.keys(),
            host,
            frame: f,
            input: click_input(),
            hover: None,
            focus: None,
            closing: None,
            pressed: None,
            bound: None,
            scale: s,
            space: None,
            turned: None,
            wheeled: false,
        };
        Ok((s, tone, aside))
    }

    /// A picture that came after the card showed says what really lies behind it.
    fn retone_card(&mut self) -> Result<()> {
        let Some(p) = self.popup.as_mut().filter(|p| p.s.closing.is_none()) else {
            return Ok(());
        };
        let next = look::still_tone(p.s.host.tone(), false, p.tone);
        if std::mem::replace(&mut p.tone, next) == next {
            return Ok(());
        }
        self.draw_popup(true)
    }

    fn redraw_popup(&mut self) -> Result<()> {
        self.draw_popup(false)
    }

    /// `retone`: the card's ink changes, so it crossfades.
    fn draw_popup(&mut self, retone: bool) -> Result<()> {
        let _live = look::LiveGlass::on();
        let t = self.theme();
        let Some(p) = self.popup.as_mut().filter(|p| p.s.closing.is_none()) else {
            return Ok(());
        };
        let now = Instant::now();
        let f = card::render(
            self.ui,
            t.toned(p.tone),
            &p.card,
            &self.model,
            p.s.hover,
            p.switching.as_ref(),
            p.left(now),
            p.secs,
        )?;
        if retone {
            p.s.host.retone(f.tree.clone(), self.motion)?;
        } else {
            p.s.host.animate_tree(f.tree.clone(), self.motion)?;
        }
        f.install(&p.s.host)?;
        // The render put the line where it is now: it runs on from there.
        p.countdown(now, self.motion);
        p.s.keys = f.keys();
        p.s.frame = f;
        Ok(())
    }

    fn dismiss(&mut self) {
        let motion = self.motion;
        let Some(p) = self.popup.as_mut().filter(|p| p.s.closing.is_none()) else {
            return;
        };
        match p.s.host.batched(|h| h.leave(look::ROOT, POPUP_OUT, motion)) {
            Ok(b) => {
                p.s.closing = Some(b);
                p.countdown(Instant::now(), motion);
            }
            Err(_) => self.popup = None,
        }
    }
}

/// The rows that are not on the page `next` leave from the top down, close together (as under a
/// card that grows): the next page waits for the last of them.
fn turn_out(
    p: &mut Surface,
    next: &Frame,
    back_to: Option<f32>,
    motion: Motion,
) -> Result<Turning> {
    let stays: std::collections::HashSet<usize> = next.marks.rows.iter().map(|r| r.0).collect();
    let mut gone = p.frame.marks.rows.clone();
    gone.retain(|r| !stays.contains(&r.0));
    let scrolled = p.input.scroller().and_then(|s| s.position().ok());
    let scrolled = scrolled.unwrap_or(0.) / p.host.scale();
    let band = p.frame.scroll.map_or(u32::MAX, |s| s.0);
    let top = p.frame.card[1];
    let done = p.host.batched(|h| {
        gone.iter().try_for_each(|&(k, y)| {
            let seen = seen_at(top + y, band, scrolled) - top as i32;
            let out = Appear {
                delay: look::GROW * look::lag(seen),
                scale: 1.,
                ..look::PAGE_OUT
            };
            h.transition(k, out, true, motion)
        })
    })?;
    let gone = gone.iter().map(|r| r.0).collect();
    Ok(Turning {
        done,
        gone,
        back_to,
    })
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

/// Hovering a plan icon says on the card's two lines what that plan would set, and its time
/// left: fixed-width label sprites swapped (no re-render) that fade in rising 4 px (label
/// swap: 150 ms). The status and the big name stay the plan in force's. The line under Cleanup's
/// map says the pointed block's name the same way.
pub(super) fn plan_hover(
    ui: &Ui,
    t: Theme,
    host: &mut Host,
    frame: &Frame,
    old: Option<usize>,
    new: Option<usize>,
    motion: Motion,
) {
    let plan = |id: Option<usize>| match id
        .filter(|i| frame.marks.plan_icons.contains(i))
        .and_then(|i| frame.act(i))
    {
        Some(Act::Plan(p)) => Some(p),
        _ => None,
    };
    let mut swap = |key, label: Result<glass_ui::Node>| {
        if let Ok(n) = label
            && host.replace(key, n).is_ok()
        {
            let swap = Appear {
                ms: 150.,
                delay: 0.,
                offset: [0., 4.],
                scale: 1.,
                curve: Curve::Out,
            };
            let _ = host.transition(key, swap, false, motion);
        }
    };
    if let Some(key) = frame.marks.block_line {
        let (was, now) = (frame.marks.block(old), frame.marks.block(new));
        if was != now {
            swap(key, panel::space::block_label(ui, t, now));
        }
    }
    let (a, b) = (plan(old), plan(new));
    if a == b {
        return;
    }
    let p = &frame.marks.preview;
    let ([line, sets, time], [was_line, was_sets, was_time]) = (p.texts(b), p.texts(a));
    if line != was_line {
        swap(p.line, panel::line_label(ui, t, line));
    }
    if sets != was_sets {
        swap(p.sets, panel::line_label(ui, t, sets));
    }
    if time != was_time {
        swap(p.time, panel::time_label(ui, t, time));
    }
}

/// The plan in force changed (owner "Liquid"): its colours tint over 450 ms on the Standard
/// curve, the big icon pops from 0.6 on the Bouncy spring and the name and description slide in
/// from the side it moved to.
pub(super) fn plan_change(host: &mut Host, old: &Frame, new: &Frame, motion: Motion) {
    super::art::loops(host, new, motion.live);
    let _ = timed::timed_ring(host, Some(old), new, motion);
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

/// Where a render stands in the last page turn: ms since it (0: this render turns the page),
/// and the rows still on their way out.
pub(super) struct Wave<'a> {
    pub since: f32,
    pub going: &'a [usize],
    /// How far the page before was scrolled (DIP).
    pub scrolled: f32,
    /// Where this page is scrolled once it stands (DIP): a tab comes back where it was left.
    pub lands: f32,
    /// `wave_top` of that turn (`animate_page` finds it itself for the render that turns).
    pub top: u32,
    /// This render turns to a page whose old rows have gone already (`turn_out`).
    pub bare: bool,
}
/// A page turn's wave goes down from the lower of the two cards' tops. Above it is only room the
/// card makes on its way up: no old row to wait for, and measured from the new top it stood
/// empty until the wave had come all the way down to the old page.
fn wave_top(old: &Frame, next: &Frame) -> u32 {
    old.card[1].max(next.card[1])
}

/// Where a place `y` down the card is seen: in a scrolling band (from `band` down), higher up.
fn seen_at(y: u32, band: u32, lands: f32) -> i32 {
    y as i32 - if y >= band { lands as i32 } else { 0 }
}

/// The rows of a scrolling page leave in the wave too, each on its own: the engine carries the
/// whole band out (`look::BAND_OUT`), so it gives them no exit.
/// Returns what leaves, for `look::keep_leaving` once the tree has changed.
fn band_out(
    host: &Host,
    old: &Frame,
    next: &Frame,
    motion: Motion,
    wave: &Wave,
) -> Result<Vec<look::Leaving>> {
    let mut leaves = Vec::new();
    let Some((top, vp, _)) = old.scroll else {
        return Ok(leaves);
    };
    let stays = next.scroll.is_some_and(|s| s.1 == vp);
    let pace = if next.card[1] < old.card[1] {
        look::GROW
    } else {
        1.
    };
    if wave.since > 0. || wave.bare || stays || motion.instant || motion.fade {
        return Ok(leaves);
    }
    let bottom = (old.card[1] + old.card[3]) as i32;
    for &(k, y) in &old.marks.rows {
        let y = (y + old.card[1]) as i32;
        let shown = y - wave.scrolled as i32;
        // The header is not in the band, and what lies below it is not seen.
        if y >= top as i32 && shown < bottom {
            let out = Appear {
                delay: pace * look::lag(shown - wave.top as i32),
                ..look::PAGE_OUT
            };
            host.transition(k, out, true, motion)?;
            leaves.push((host.layer(k)?.clone(), out.delay));
        }
    }
    Ok(leaves)
}

/// Rows that go while their page stays (a choice that takes others away) fade out riding along
/// with the row above them: standing still, the rows that slide down lay on top of them.
/// Returns their layers and ways, for after the tree has changed.
fn rows_out(
    host: &Host,
    old: &Frame,
    next: &Frame,
    motion: Motion,
    wave: &Wave,
) -> Result<Vec<Ride>> {
    let mut out = Vec::new();
    if wave.since <= 0. || motion.instant || motion.fade {
        return Ok(out);
    }
    let stays: std::collections::HashSet<usize> = next.marks.rows.iter().map(|r| r.0).collect();
    for &(k, y) in old.marks.rows.iter().filter(|r| !stays.contains(&r.0)) {
        let [by, under] = slid(next, old, y).map(|v| -v);
        if by != 0 {
            let layer = host.layer(k)?;
            // The row under it goes less far down (it stays): this one must not ride over it.
            let below = (old.marks.rows.iter()).filter(|r| r.1 > y && stays.contains(&r.0));
            if let Some(below) = below.min_by_key(|r| r.1).filter(|_| under < by) {
                look::cut_at_row(layer, host.layer(below.0)?)?;
            }
            let (at, size) = (layer.Offset()?, layer.Size()?);
            let bounds = |by: i32| glass_ui::Bounds {
                origin: [at.X, at.Y + by as f32 * host.scale()],
                size: [size.X, size.Y],
            };
            out.push((layer.clone(), bounds(0), bounds(by)));
        }
    }
    Ok(out)
}
/// A leaving row's layer, where it stood and where it rides to.
type Ride = (
    windows::UI::Composition::ContainerVisual,
    glass_ui::Bounds,
    glass_ui::Bounds,
);

/// The rows that came with `next` enter from the top down (`look::row_due`), whatever the
/// engine made each one wait for on its own: that let lower rows in before the ones above.
fn rows_in(host: &mut Host, old: &Frame, next: &Frame, motion: Motion, wave: &Wave) -> Result<()> {
    if motion.instant {
        return Ok(());
    }
    let turning = wave.since < look::PAGE_DONE;
    let band_comes = turning
        && next
            .scroll
            .is_some_and(|s| old.scroll.map(|o| o.1) != Some(s.1));
    if let Some((_, vp, _)) = next.scroll
        && band_comes
    {
        // Its rows come in themselves.
        host.seed(vp, 1., 1.)?;
    }
    let was: std::collections::HashSet<usize> = old.marks.rows.iter().map(|r| r.0).collect();
    // A row that comes back while it leaves turns round where it is; in a band that comes in
    // anew its layer is new too, and enters like any other.
    let new = |k: usize| !was.contains(&k) && (band_comes || !wave.going.contains(&k));
    let mut rows: Vec<_> = next.marks.rows.iter().filter(|r| new(r.0)).collect();
    rows.sort_by_key(|r| r.1);
    let first = rows.first().map_or(0, |r| r.1);
    // Where a row of the card lies in the wave (later data goes by the card alone).
    let top = if turning { wave.top } else { next.card[1] };
    // The room the card makes over the page it leaves.
    let room = top as i32 - next.card[1] as i32;
    let (band, lands) = match next.scroll {
        Some((band, vp, content)) => {
            let over = host.layer(content)?.Size()?.Y - host.layer(vp)?.Size()?.Y;
            (band, wave.lands.min(over.max(0.) / host.scale()))
        }
        None => (u32::MAX, 0.),
    };
    let seen = |y: u32| seen_at(next.card[1] + y, band, lands);
    let at = |y: u32| seen(y) - top as i32;
    let tall = |k| -> Result<u32> { Ok((host.layer(k)?.Size()?.Y / host.scale()) as u32) };
    let spans = if room > 0 { rows.as_slice() } else { &[] };
    let spans = spans.iter().map(|r| Ok((r.1, r.1 + tall(r.0)?)));
    let spans = spans.collect::<Result<Vec<(u32, u32)>>>()?;
    for &&(k, y) in &rows {
        // Data that came later changed the card's height, and the rows above slide to their new
        // place: this one goes along with them, or they lie on top of each other on the way.
        let [by, below] = if wave.since > 0. {
            slid(old, next, y)
        } else {
            [0; 2]
        };
        // The rows above and below move apart and this one goes between them: room first.
        let apart = by < below;
        let due = look::row_due(at(y), at(first), wave.since);
        if let Some(mut a) = due.or(apart.then_some(Appear::ENTER)) {
            if turning {
                let tall = (host.layer(k)?.Size()?.Y / host.scale()) as u32;
                // The lowest it is on its way: a row that rides up starts over old rows.
                let foot = at(y + tall) - by.min(0);
                if room > 0 {
                    let under = |y| seen(y) - next.card[1] as i32;
                    // What lies on a card comes with it, never before.
                    let on = spans.iter().filter(|s| s.0 <= y && s.1 >= y + tall);
                    let (y, end) = on.min_by_key(|s| s.0).copied().unwrap_or((y, y + tall));
                    let (foot, tall) = (foot.max(at(end) - by.min(0)), end - y);
                    let page = next.card[3] as i32 - room;
                    let mut due = look::grown_due(under(y), foot, room, page, motion);
                    if foot <= 0 && !wave.going.is_empty() {
                        // Turned again at once: the page before the last one still leaves here.
                        due = due.max(look::CROSS + look::lag(under(y + tall)));
                    }
                    a.delay = (due - wave.since).max(look::lag(at(y)) - look::lag(at(first)));
                } else if wave.bare {
                    // No old rows to wait for: only the wave's own steps.
                    a.delay -= look::CROSS;
                } else {
                    // A tall row lies over old rows further down, which leave later: it waits
                    // for the lowest of them.
                    a.delay += look::lag(foot) - look::lag(at(y));
                }
                a.delay -= host.held(k);
            }
            if apart {
                let room = look::ROOM + look::lag(y as i32) - look::lag(first as i32);
                a.delay = a.delay.max(room - host.held(k));
            }
            // With reduce motion nothing scales a row back up.
            host.seed(k, if motion.fade { 1. } else { a.scale }, 0.)?;
            host.transition(k, a, false, motion)?;
        }
        if by != 0 {
            let layer = host.layer(k)?;
            let (at, size) = (layer.Offset()?, layer.Size()?);
            let bounds = |y| glass_ui::Bounds {
                origin: [at.X, y],
                size: [size.X, size.Y],
            };
            let from = bounds(at.Y - by as f32 * host.scale());
            host.flip(k, (from, bounds(at.Y)), motion)?;
        }
    }
    Ok(())
}
/// How far (DIP, down) the nearest rows above and below `y` that stood on the page before move
/// with `next`.
fn slid(old: &Frame, next: &Frame, y: u32) -> [i32; 2] {
    // Rows of a scrolling page are placed in its band, not on the card.
    // shortcut: a page that begins or stops to scroll is not followed; give it `Canvas::band` if
    // late data on it ever shows an overlap.
    let banded = next.scroll.is_some();
    if old.scroll.map(|s| s.1) != next.scroll.map(|s| s.1) {
        return [0; 2];
    }
    let up = if banded && y >= next.head {
        0
    } else {
        next.card[1] as i32 - old.card[1] as i32
    };
    let was = |k| old.marks.rows.iter().find(|r| r.0 == k).map(|r| r.1);
    let kept = || (next.marks.rows.iter()).filter_map(|r| Some((r.1, was(r.0)?)));
    let moved = |(now, was)| up + now as i32 - was as i32;
    let above = kept().filter(|r| r.0 <= y).max_by_key(|r| r.0);
    let above = above.map_or(0, moved);
    let below = kept().filter(|r| r.0 > y).min_by_key(|r| r.0);
    [above, below.map_or(above, moved)]
}

/// The page animates to its new height at the bottom of a window that keeps its own.
/// Watch the actual card bounds: they change without a resize of the window.
pub(super) fn animate_page(
    host: &mut Host,
    old: &Frame,
    next: Frame,
    motion: Motion,
    waiting: bool,
    mut wave: Wave,
) -> Result<(Frame, Option<glass_ui::Done>)> {
    if wave.since <= 0. {
        wave.top = wave_top(old, &next);
    }
    let tree = next.tree.clone();
    let leaves = band_out(host, old, &next, motion, &wave);
    let rides = rows_out(host, old, &next, motion, &wave)?;
    let mut hidden = Vec::new();
    if wave.bare {
        for r in &old.marks.rows {
            if next.marks.rows.iter().all(|n| n.0 != r.0) {
                hidden.push(host.layer(r.0)?.clone());
            }
        }
    }
    let ride = || {
        look::keep_gone(&hidden)?;
        let mut go = rides.iter();
        go.try_for_each(|(l, from, to)| -> Result<()> {
            Ok(glass_ui::Transform::new(l)?.flip(*from, *to, motion)?)
        })
    };
    let mut rows = Ok(());
    let turns = wave.since <= 0. && !motion.instant;
    if turns {
        look::cut_by_header(host, old, &next, true)?;
    }
    let batch = if old.card != next.card || waiting {
        // A window region cuts what is drawn too: none until the taller card has landed.
        if !waiting {
            host.hit_area(&[])?;
        }
        let done = host.batched(|h| {
            h.animate_tree(tree, motion)?;
            rows = leaves
                .and_then(|l| look::keep_leaving(&l, motion))
                .and_then(|()| ride())
                .and_then(|()| rows_in(h, old, &next, motion, &wave));
            Ok(())
        })?;
        look::clip_to_plate(host, &next.tree)?;
        if let Some((_, vp, _)) = next.scroll
            && next.card[3] < old.card[3]
        {
            look::open_band(host, vp, old.card[3] - next.card[3])?;
        }
        Some(done)
    } else {
        host.animate_tree(tree, motion)?;
        rows = leaves
            .and_then(|l| look::keep_leaving(&l, motion))
            .and_then(|()| ride())
            .and_then(|()| rows_in(host, old, &next, motion, &wave));
        None
    };
    rows?;
    look::picks_in(host, old, &next, motion)?;
    if turns {
        look::cut_by_header(host, &next, old, false)?;
    }
    Ok((next, batch))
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
    let wa = work_area();
    let (w, h) = f.tree.size();
    let px = |v: u32| (v as f32 * s).round() as i32;
    [
        wa.right - px(w - OUTER + 12),
        wa.bottom - px(h - OUTER + 12),
    ]
}

/// A card stands beside the panel: it is open, or closed just now with the pointer still where
/// the card would come.
fn beside_panel(
    open: bool,
    just_closed: bool,
    pointer: impl FnOnce() -> Option<POINT>,
    card: RECT,
) -> bool {
    open || just_closed
        && pointer().is_some_and(|at| {
            (card.left..card.right).contains(&at.x) && (card.top..card.bottom).contains(&at.y)
        })
}

#[test]
fn a_card_goes_to_the_corner_once_the_pointer_has_left_it() {
    let card = RECT {
        left: 100,
        top: 0,
        right: 200,
        bottom: 80,
    };
    let at = |x, y| move || Some(POINT { x, y });
    assert!(beside_panel(true, false, at(0, 0), card));
    assert!(beside_panel(false, true, at(150, 40), card));
    assert!(!beside_panel(false, true, at(50, 40), card));
    assert!(!beside_panel(false, false, at(150, 40), card));
}

/// A card `w` wide (its shadow included): top right under the menu bar, 16 DIP from the edge (V1),
/// or as far left of the open panel (`aside`), never on its header. No room is kept for an app's
/// banner: the bar's banner steps aside for a card (`bar::center`).
pub(super) fn card_origin(wa: RECT, w: u32, s: f32, aside: bool) -> [i32; 2] {
    let px = |v: u32| (v as f32 * s).round() as i32;
    let panel = if aside { 12 + panel::W } else { 0 };
    let x = wa.right - px(panel + 16 + w - OUTER);
    [x.max(wa.left - px(OUTER)), wa.top + px(12) - px(OUTER)]
}

/// The tray icon's badge: an amber moon while staying awake, which wins over the white dot of
/// a limit held at 100 %.
fn badge(awake: bool, held: bool) -> Option<u32> {
    if awake {
        Some(look::AMBER)
    } else if held {
        Some(0xffff_ffff)
    } else {
        None
    }
}

/// The icon's 32 px picture before the turn.
fn icon_node(
    ui: &Ui,
    colour: u32,
    glyph: char,
    dot: Option<u32>,
    scale: f32,
) -> Result<glass_ui::Node> {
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
        if dc == look::AMBER {
            // Stay awake: a filled crescent on a wider ring (the font's moon is a hairline at
            // 16 px): an amber disc with a ring-coloured bite out of its top right.
            kids.push((14, 14, dot(18, 0xff1a1a20)?));
            kids.push((17, 17, dot(12, dc)?));
            kids.push((22, 15, dot(9, 0xff1a1a20)?));
        } else {
            kids.push((20, 20, dot(12, 0xff1a1a20)?));
            kids.push((22, 22, dot(8, dc)?));
        }
    }
    Ok(glass_ui::Node::leaf(32, 32, glass_ui::Paint::Empty)?.with_children(kids)?)
}

/// The mode glyph in its colour, 0.78 of the icon at `scale` 1, with its badge (a white dot
/// while the limit is held, an amber moon while staying awake), turned `turn` degrees (the morph, V1).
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
    let node = icon_node(ui, colour, glyph, dot, scale)?;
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

/// A tab of a strip (Settings, admin, Cleanup): switching between them is not going somewhere.
fn is_tab(v: View) -> bool {
    panel::is_settings_tab(v)
        || super::admin::TABS.iter().any(|t| t.0 == v)
        || panel::space::TABS.iter().any(|t| t.0 == v)
}

/// Remembers where `to` was opened from, so Back returns there.
fn note_from(trail: &mut Vec<(View, View)>, from: View, to: View) {
    if from == to {
        return;
    }
    // Between tabs the way back moves along.
    let from = if is_tab(from) && is_tab(to) {
        match trail.iter().find(|t| t.0 == from) {
            Some(t) => t.1,
            None => return,
        }
    } else {
        from
    };
    trail.retain(|t| t.0 != to);
    if from != View::Home {
        trail.push((to, from));
    }
}

/// A panel or popup's input: a click that drifts a little and lets go on its target is a click.
pub(super) fn click_input() -> Input {
    let mut input = Input::default();
    input.click_on_release();
    input
}

/// Moves with the glass slider, Windows' look and the appearance switches.
fn look_epoch() -> (u32, u64) {
    (glass_sys::tint::generation(), glass_ui::preferences_epoch())
}

/// The window a press outside closes: the open panel's, never in preview or a game.
fn wants_watch(panel: Option<isize>, preview: bool, game: impl FnOnce() -> bool) -> Option<isize> {
    panel.filter(|_| !preview && !game())
}

/// Whole percents for a volume slider's wheel; a touchpad's small steps add up in `rest`.
fn wheel_steps(rest: &mut i32, delta: i16) -> i32 {
    // 5 % a notch of 120.
    *rest += i32::from(delta);
    let steps = *rest / 24;
    *rest %= 24;
    steps
}

/// Takes a fresh audio read into the shown levels; true when something changed.
fn follow(sound: &mut Sound, volume: u8, muted: bool, apps: &[(u32, u8)]) -> bool {
    let mut changed = (sound.volume, sound.muted) != (volume, muted);
    (sound.volume, sound.muted) = (volume, muted);
    for app in &mut sound.apps {
        if let Some(&(_, level)) = apps.iter().find(|a| a.0 == app.0) {
            changed |= app.2 != level;
            app.2 = level;
        }
    }
    changed
}

/// A Bluetooth disconnect Windows refused: its hidden row is read back.
fn disconnect_failed(
    done: &[(
        glass_sys::controls::Command,
        std::result::Result<(), glass_sys::controls::Failure>,
    )],
) -> bool {
    done.iter()
        .any(|(c, r)| matches!(c, glass_sys::controls::Command::DisconnectDevice(_)) && r.is_err())
}

/// The Fans page on screen reads its speeds again.
fn fans_live(view: View, open: bool, screen_off: bool) -> bool {
    view == View::Fans && open && !screen_off
}

/// The page lists apps and needs readings: a live list always, the others when none is `known`.
fn wants_again(v: View, known: bool) -> bool {
    is_live(v) || v == View::Apps || (v.wants_apps() && !known)
}

/// nvidia-smi can wake the RTX: never asked in Eco, always in Ultimate (it drives the screen),
/// else only when Windows' memory counter says an app is on it.
// shortcut: an app holding memory is not proof the chip is awake, read its power state if this still wakes it.
fn wants_clocks(gpu: i32, on_chip: impl FnOnce() -> bool) -> bool {
    match gpu {
        core::ECO => false,
        core::ULTIMATE => true,
        _ => on_chip(),
    }
}

/// The tray icon is rewritten only when its tip changed or a new picture is due.
fn tray_stale(sent: Option<&str>, tip: &str) -> bool {
    sent != Some(tip)
}

/// The CPU-stepped plan art runs only while the screen is on.
fn art_moves(running: bool, screen_off: bool) -> bool {
    running && !screen_off
}

/// Settings and admin tabs keep their scroll: remembers `from`'s, returns `to`'s.
fn tab_scroll(kept: &mut Vec<(View, f32)>, from: View, at: f32, to: View) -> Option<f32> {
    if is_tab(from) {
        kept.retain(|k| k.0 != from);
        kept.push((from, at));
    }
    is_tab(to).then(|| kept.iter().find(|k| k.0 == to).map_or(0., |k| k.1))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    /// Live, a question card opened over Grab, on the part being picked there.
    #[test]
    fn a_card_waits_until_grab_has_closed() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = Ui::new_proof()?;
        let mut app = closing_home(&ui);
        app.panel = None;
        app.grab = || true;
        app.show_card(card::no_clips())?;
        app.show_card(card::screen_block())?;
        app.show_card(card::no_clips())?;
        app.show_held()?;
        assert!(app.popup.is_none(), "over Grab");
        assert_eq!(app.grabbed.len(), 2, "each once, none lost");
        app.grab = || false;
        // (A game on the real screen holds it still.)
        if !app.in_game() {
            app.show_held()?;
            assert!(app.popup.is_some() && app.grabbed.len() == 1);
        }
        Ok(())
    }

    #[test]
    fn a_scrolled_tab_is_timed_where_it_is_seen() {
        // A tab that comes back scrolled: its rows are timed where they are seen.
        assert_eq!(seen_at(500, 300, 280.), 220);
        assert_eq!(seen_at(200, 300, 280.), 200, "the header stays");
    }

    /// A page turn is remembered with the rows it left; a plain redraw is no turn.
    #[test]
    fn only_another_page_is_a_turn() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = Ui::new_proof()?;
        let mut app = closing_home(&ui);
        app.panel.as_mut().ok_or("panel")?.closing = None;
        let left = |app: &App| {
            let turned = app.panel.as_ref().and_then(|p| p.turned.as_ref());
            turned.map(|t| t.1.len())
        };
        app.redraw_panel()?;
        assert_eq!(left(&app), None);
        let home = app.panel.as_ref().map(|p| p.frame.marks.rows.len());
        let was = app.panel.as_ref().ok_or("panel")?.frame.card[1];
        app.show_view(View::Gpu)?;
        // (Rows that were waited for are gone, not left behind.)
        let waited = app.turning.is_some();
        let behind = if waited { Some(0) } else { home };
        old_rows_go(&mut app)?;
        assert_eq!(left(&app), behind);
        // Data that comes while it turns joins the same wave.
        let p = app.panel.as_ref().ok_or("panel")?;
        let top = p.turned.as_ref().map(|t| t.2);
        assert_eq!(top, Some(was.max(p.frame.card[1])));
        app.show_view(View::Gpu)?;
        app.redraw_panel()?;
        assert_eq!(left(&app), behind, "still the turn from Home");
        assert!(app.model.motion.page_out.is_none());
        Ok(())
    }
    /// Waits for the old rows of a turn to a lower page; the page that comes stands then.
    fn old_rows_go(app: &mut App) -> Result<()> {
        let end = Instant::now() + Duration::from_secs(3);
        while app.turning.is_some() && Instant::now() < end {
            Input::pump(&mut [])?;
            Input::wait(
                &app.panel.as_ref().ok_or("panel")?.host,
                Duration::from_millis(8),
            )?;
            app.land_turn()?;
        }
        assert!(app.turning.is_none(), "the page never came");
        Ok(())
    }

    /// A live page's list stands still while the pointer is on the panel, and only then.
    #[test]
    fn a_live_page_holds_its_apps_under_the_pointer()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = Ui::new_proof()?;
        let mut app = closing_home(&ui);
        app.model = crate::ui::tests::model(true);
        app.panel.as_mut().ok_or("panel")?.closing = None;
        let over = |app: &mut App, at| {
            if let Some(p) = app.panel.as_mut() {
                p.hover = at;
            }
            app.hold_apps();
            app.model.more.v2.held_live.len()
        };
        for v in [View::Cpu, View::Mem, View::Gpu] {
            app.model.view = v;
            assert!(over(&mut app, Some(1)) > 0, "{v:?}");
            assert!(app.model.more.v2.held.is_none());
            // (A hidden window has no pointer on it.)
            assert_eq!(over(&mut app, None), 0, "{v:?}");
        }
        // Another page, and a closed panel, start afresh.
        assert!(over(&mut app, Some(1)) > 0);
        app.show_view(View::Cpu)?;
        assert!(app.model.more.v2.held_live.is_empty());
        old_rows_go(&mut app)?;
        assert!(over(&mut app, Some(1)) > 0);
        app.close_panel();
        assert!(app.model.more.v2.held_live.is_empty());
        Ok(())
    }

    /// B142: only the rows of the first reading were held, so later ones went on swapping.
    #[test]
    fn rows_that_come_later_keep_their_place_too()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = Ui::new_proof()?;
        let mut app = closing_home(&ui);
        app.model = crate::ui::tests::model(true);
        app.model.status.reading.as_mut().ok_or("reading")?.gpu = core::ECO;
        app.model.more.v2.apps_more = true;
        let p = app.panel.as_mut().ok_or("panel")?;
        (p.closing, p.hover) = (None, Some(1));
        let kind = app.model.stats.apps.as_ref().ok_or("apps")?.value.cpu[0].clone();
        // A reading, busiest first: five that stay as they are, and `more`.
        let read = |app: &mut App, more: &[(&str, f64)]| {
            let old = [("a", 90.), ("b", 80.), ("c", 70.), ("d", 60.), ("e", 50.)];
            let hogs: Vec<_> = (old.iter().chain(more))
                .map(|&(name, cpu)| Hog {
                    name: name.into(),
                    label: name.into(),
                    cpu,
                    bytes: 1 << 20,
                    closable: true,
                    ..kind.clone()
                })
                .collect();
            if let Some(apps) = &mut app.model.stats.apps {
                apps.value = Arc::new(stats::Apps {
                    cpu: hogs.clone(),
                    memory: hogs.clone(),
                    gpu_busy: hogs,
                    ..Default::default()
                });
            }
        };
        for v in [View::Cpu, View::Mem, View::Gpu, View::Apps] {
            app.model.view = v;
            (app.model.more.v2.held, app.model.more.v2.held_live) = (None, Vec::new());
            read(&mut app, &[]);
            app.hold_apps();
            read(&mut app, &[("x", 3.), ("y", 2.), ("z", 1.)]);
            let shown = app.apps_shown();
            assert!(shown.len() >= 8, "{v:?}");
            app.hold_apps();
            read(&mut app, &[("z", 3.), ("y", 2.), ("x", 1.)]);
            assert_eq!(app.apps_shown(), shown, "{v:?}: they passed each other");
            app.hold_apps();
            read(&mut app, &[("z", 3.), ("x", 1.)]);
            assert_eq!(app.apps_shown(), shown, "{v:?}: one went");
            app.hold_apps();
            assert_eq!(app.apps_shown(), shown, "{v:?}: and is held on");
        }
        Ok(())
    }

    /// B142: after a minute a page left open stood still.
    #[test]
    fn a_live_list_is_measured_as_long_as_it_shows() {
        for v in [View::Cpu, View::Mem, View::Gpu, View::Apps] {
            assert!(wants_again(v, true), "{v:?}");
        }
        for v in [View::Tune, View::Plan, View::Home] {
            assert!(!wants_again(v, true), "{v:?}");
        }
        assert!(wants_again(View::Tune, false) && !wants_again(View::Home, false));
    }

    #[allow(clippy::unwrap_used)]
    /// An App on a hidden proof compositor, in preview (nothing written). Its panel and its
    /// parked window are hidden hosts, so `show_menu` refuses and nothing can reach the screen.
    pub(super) fn closing_home(ui: &Ui) -> App<'_> {
        let (tx, _) = mpsc::channel();
        let (_, replies) = mpsc::channel();
        let (back_tx, back) = mpsc::channel();
        let sampler =
            stats::Sampler::start(stats::Windows::default(), Duration::from_secs(2), None);
        let mut app = App {
            ui,
            hwnd: HWND::default(),
            wake: Wake(0),
            preview: true,
            v1: false,
            motion: Motion::resolve(Preset::Default, "menus", |_| None, true, false, false),
            tx,
            replies,
            back_tx,
            back,
            model: Model::new(Default::default(), sampler.snapshot(), hw::now_ms(), true),
            sampler,
            gemini: Arc::new(Mutex::new(Gemini::new(Live::default()))),
            panel: None,
            panel_closed: None,
            turning: None,
            going: None,
            card_due: false,
            popup: None,
            guard: TrayGuard::default(),
            started: Instant::now() - Duration::from_secs(60),
            gpu_target: None,
            icon: (HICON::default(), String::new()),
            stats_at: Instant::now(),
            settle: Vec::new(),
            glass: look_epoch(),
            tone: Tone::windows(),
            liquid: None,
            config_due: None,
            clear_switch: None,
            hold: Default::default(),
            run_reader: Default::default(),
            ac: None,
            pct: None,
            held: Vec::new(),
            grabbed: Vec::new(),
            grab: || false,
            quit: false,
            trimmed: None,
            parked: None,
            more: more::More::new(true, Wake(0)),
            lid: lid::State::default(),
            advice: advice::Advice::new(true),
        };
        let frame = app.page(None).unwrap();
        let mut host = ui.host(Kind::Popup, &frame.tree, 200, false).unwrap();
        frame.install(&host).unwrap();
        let motion = app.motion;
        let closing = host
            .batched(|h| h.transition(look::ROOT, PANEL_OUT, true, motion))
            .unwrap();
        app.parked = Some((ui.host(Kind::Popup, &frame.tree, 200, false).unwrap(), None));
        app.panel = Some(Surface {
            keys: frame.keys(),
            host,
            frame,
            input: Input::default(),
            hover: None,
            focus: None,
            closing: Some(closing),
            pressed: None,
            bound: None,
            scale: 2.,
            space: None,
            turned: None,
            wheeled: false,
        });
        app
    }

    /// A question card's buttons lay on the panel's title and header buttons.
    #[test]
    fn a_card_stands_beside_the_panel_never_on_its_header()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
        // The owner's screen, at 200 %: the panel's card starts 12 DIP from the edge.
        let wa = RECT {
            left: 0,
            top: 68,
            right: 2880,
            bottom: 1800,
        };
        let panel_left = 2880 - 2 * (12 + panel::W as i32);
        for w in [card::W, card::PLAN_W] {
            let right = |aside| {
                let [x, _] = card_origin(wa, w + 2 * OUTER, 2., aside);
                x + 2 * (OUTER + w) as i32
            };
            assert_eq!(right(false), 2880 - 32, "the corner");
            assert_eq!(right(true), panel_left - 32, "beside the panel");
        }

        let ui = Ui::new_proof()?;
        let mut app = closing_home(&ui);
        let by_panel = |app: &App| app.by_panel((397, 156), 2.);
        assert!(!by_panel(&app), "on its way out");
        let panel = app.panel.take();
        assert!(!by_panel(&app));
        // One in the corner, then the panel opens under it.
        let c = card::restart(None);
        let f = card::render(&ui, app.theme(), &c, &app.model, None, None, 1., 20)?;
        let mut host = ui.host(Kind::Bar, &f.tree, 200, false)?;
        let width = f.tree.size().0;
        host.place(card_origin(work_area(), width, 2., false), 0., 0)?;
        app.popup = Some(Popup {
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
                scale: 2.,
                space: None,
                turned: None,
                wheeled: false,
            },
            tone: Tone::Dark,
            card: c,
            shown: Instant::now(),
            paused: Duration::ZERO,
            hovered_at: None,
            close_at: None,
            switching: None,
            secs: 20,
            aside: false,
        });
        let left = |app: &App| {
            let mut r = RECT::default();
            let p = app.popup.as_ref().ok_or("the card is gone")?;
            // SAFETY: reads our own hidden window's rectangle.
            unsafe { GetWindowRect(p.s.host.hwnd(), &mut r)? };
            Ok::<_, Box<dyn std::error::Error>>(r.left)
        };
        let corner = left(&app)?;
        // The hidden host refuses focus: the error is the end of the path, not the subject.
        let _ = app.open_panel();
        // The panel comes first, the card's new window on the very next pass (`step`).
        assert!(std::mem::take(&mut app.card_due) && app.going.is_none());
        app.stats_at = Instant::now() + Duration::from_secs(60);
        app.panel = panel;
        app.panel.as_mut().ok_or("panel")?.closing = None;
        assert!(by_panel(&app));
        let land = |app: &mut App| {
            let end = Instant::now() + Duration::from_secs(3);
            while let Some((host, _)) = app.going.as_ref().filter(|_| Instant::now() < end) {
                let mut obs = glass_ui::diagnostics::Observer::proof(host)?;
                Input::pump(&mut [])?;
                Input::wait(host, Duration::from_millis(8))?;
                let _ = obs.time()?;
                drop(obs);
                app.timers()?;
            }
            assert!(app.going.is_none(), "the old window goes");
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let time = |app: &App| app.popup.as_ref().map(|p| (p.shown, p.paused));
        let before = time(&app);
        let start = Instant::now();
        app.step_card(true);
        println!("the card's new window: {:?}", start.elapsed());
        let aside = card_origin(work_area(), width, 2., true)[0];
        assert!(aside < corner);
        // The new one is there while the old one leaves: never a moment without a card.
        assert!(app.going.is_some());
        assert_eq!(left(&app)?, aside);
        land(&mut app)?;
        assert_eq!((left(&app)?, time(&app)), (aside, before));
        app.timers()?;
        assert!(app.going.is_none() && left(&app)? == aside, "it stays");
        // The panel closes: the card was left alone in the middle of the screen.
        app.close_panel();
        app.panel_closed = None; // (where the real pointer rests is not this test's business)
        app.timers()?;
        assert!(app.going.is_some());
        assert_eq!(left(&app)?, corner, "back in the corner at once");
        land(&mut app)?;
        assert_eq!((left(&app)?, time(&app)), (corner, before));
        Ok(())
    }

    type Seen = std::result::Result<Vec<u8>, Box<dyn std::error::Error>>;
    /// What a hidden window shows after `ms` (its last frame).
    fn seen(host: &Host, ms: u64) -> Seen {
        let mut obs = glass_ui::diagnostics::Observer::proof(host)?;
        let end = Instant::now() + Duration::from_millis(ms);
        let mut last = Vec::new();
        while Instant::now() < end {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(8))?;
            obs.inspect_fixture(None, |_, _, px| last = px.to_vec())?;
        }
        assert!(!last.is_empty(), "a frame");
        Ok(last)
    }
    /// The share (%) of `a`'s bright pixels (the words of the dark look) that `b` lacks.
    fn lost(a: &[u8], b: &[u8]) -> usize {
        let lit = |p: &[u8; 4]| p[..3].iter().all(|v| *v > 150);
        let both = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0);
        let words = both.filter(|p| lit(p.0));
        let (all, gone) = words.fold((0, 0), |n, p| (n.0 + 1, n.1 + usize::from(!lit(p.1))));
        assert!(all > 500, "words to look at: {all}");
        gone * 100 / all
    }
    /// An open dark Home that measures nothing.
    fn open_home(ui: &Ui) -> std::result::Result<App<'_>, Box<dyn std::error::Error>> {
        let mut app = closing_home(ui);
        app.stats_at = Instant::now() + Duration::from_secs(600);
        app.model = crate::ui::tests::model(true);
        app.model.max_h = 870;
        app.tone = Tone::Dark;
        let f = app.page(None)?;
        let host = ui.host(Kind::Popup, &f.tree, 200, false)?;
        f.install(&host)?;
        let p = app.panel.as_mut().ok_or("panel")?;
        (p.host, p.keys, p.frame, p.closing) = (host, f.keys(), f, None);
        p.bind_scroll()?;
        Ok(app)
    }

    /// The words of a closing panel go before its glass does: they are there again when it is
    /// opened halfway, and in the parked window of the next open.
    #[test]
    fn the_words_come_back_with_the_panel() -> std::result::Result<(), Box<dyn std::error::Error>> {
        // (Without glass there is nothing to see through, and it leaves in one piece.)
        look::plain_glass();
        let ui = Ui::new_proof()?;
        let mut app = open_home(&ui)?;
        let motion = app.motion;
        let whole = seen(&app.panel.as_ref().ok_or("panel")?.host, 300)?;
        assert!(app.theme().material.is_some());
        app.close_panel();
        let p = app.panel.as_mut().ok_or("panel")?;
        assert!(p.closing.take().is_some());
        let half = lost(&whole, &seen(&p.host, 130)?);
        assert!(half > 5, "the words are on their way out: {half} %");
        // (`open_panel` asks for the focus first, which a hidden window refuses.)
        p.host.transition(look::ROOT, PANEL_IN, false, motion)?;
        assert_eq!(lost(&whole, &seen(&p.host, 600)?), 0);
        app.close_panel();
        seen(&app.panel.as_ref().ok_or("panel")?.host, 400)?;
        app.parked = None;
        app.timers()?;
        let (host, _) = app.parked.as_ref().ok_or("parked")?;
        host.seed(look::ROOT, 1., 1.)?;
        host.transition(look::ROOT, PANEL_IN, false, motion)?;
        assert_eq!(lost(&whole, &seen(host, 600)?), 0, "parked");
        Ok(())
    }

    /// The card took a lower page's height at once and cut the old rows, still there, at its new
    /// top; with full motion too.
    #[test]
    fn a_lower_page_waits_until_the_old_rows_are_gone()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        for fade in [true, false] {
            lower_page_waits(fade)?;
        }
        Ok(())
    }
    fn lower_page_waits(fade: bool) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = Ui::new_proof()?;
        let mut app = open_home(&ui)?;
        app.motion.fade = fade;
        let host = |app: &App, ms| seen(&app.panel.as_ref().ok_or("panel")?.host, ms);
        let card = |app: &App| app.panel.as_ref().map_or(0, |p| p.frame.card[3]);
        let tall = card(&app);
        let whole = host(&app, 300)?;
        let low = View::Limit;
        // (A click presses its row, and that must not bring it back once it has gone.)
        let p = app.panel.as_mut().ok_or("panel")?;
        for h in &p.frame.hits {
            p.host.press(h.id, true, 0.96, app.motion)?;
            p.host.press(h.id, false, 1., app.motion)?;
        }
        app.show_view(low)?;
        assert!(app.turning.is_some() && card(&app) == tall);
        assert!(
            app.redraw_panel().is_ok() && card(&app) == tall,
            "new data waits"
        );
        // (What the frames showed is judged last: the steps count on a locked screen too.)
        let empty = host(&app, 300)?;
        let gone = lost(&whole, &empty);
        app.timers()?;
        assert!(app.turning.is_none() && card(&app) < tall);
        let new = app.panel.as_ref().ok_or("panel")?;
        // B143: a quick way back took them for rows still leaving, and showed them at once.
        assert!(
            new.turned.as_ref().is_some_and(|t| t.1.is_empty()),
            "nothing is still leaving"
        );
        let mut rows = new.frame.marks.rows.iter();
        assert!(
            !fade || rows.all(|r| new.host.held(r.0) == 0.),
            "nothing waits for rows already gone"
        );
        // While the card comes down, only its own words are there: none over it (the room the
        // old page had), and its first ones soon.
        let s = new.host.scale();
        let edge = (new.frame.card[1] as f32 * s) as usize;
        let width = (new.frame.tree.size().0 as f32 * s).round() as usize;
        let words = |px: &[u8]| {
            let lit = |p: &[u8; 4]| p[..3].iter().all(|v| *v > 150);
            let (over, on) = px.as_chunks::<4>().0.split_at(edge * width);
            [over, on].map(|px| px.iter().filter(|p| lit(p)).count())
        };
        let mut shows = Vec::new();
        {
            let mut obs = glass_ui::diagnostics::Observer::proof(&new.host)?;
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(400) {
                Input::pump(&mut [])?;
                Input::wait(&new.host, Duration::from_millis(4))?;
                let ms = start.elapsed().as_millis();
                obs.inspect_fixture(None, |_, _, px| shows.push((ms, words(px))))?;
            }
        }
        println!("reduce motion {fade}: ms, words over the card and on it: {shows:?}");
        let over = shows.iter().map(|s| s.1[0]).max();
        let first = shows.iter().find(|s| s.1[1] > 500).map(|s| s.0);
        // A higher page needs no wait.
        app.show_view(View::Home)?;
        assert!(app.turning.is_none() && card(&app) == tall);
        let higher = lost(&whole, &host(&app, 900)?);
        // Back before it has landed: every row stands again.
        app.show_view(low)?;
        host(&app, 60)?;
        app.show_view(View::Home)?;
        assert!(app.turning.is_some());
        host(&app, 300)?;
        app.timers()?;
        assert!(app.turning.is_none() && card(&app) == tall);
        let back = lost(&whole, &host(&app, 900)?);
        // Back in the moment it has landed: the same.
        app.show_view(low)?;
        old_rows_go(&mut app)?;
        app.show_view(View::Home)?;
        host(&app, 900)?;
        app.timers()?;
        let at_once = lost(&whole, &host(&app, 200)?);
        // Closed in the middle of it: the next open finds every row.
        app.show_view(low)?;
        app.close_panel();
        host(&app, 400)?;
        app.parked = None;
        app.timers()?;
        assert!(app.turning.is_none());
        let (parked, _) = app.parked.as_ref().ok_or("parked")?;
        parked.seed(look::ROOT, 1., 1.)?;
        parked.transition(look::ROOT, PANEL_IN, false, app.motion)?;
        let again = lost(&whole, &seen(parked, 600)?);
        assert!(gone > 95, "{gone} % went");
        assert_eq!(over, Some(0), "an old word came back over the lower card");
        assert!(first.is_some(), "the new words never came");
        assert_eq!(
            [higher, back, at_once, again],
            [0; 4],
            "every row stands again"
        );
        Ok(())
    }

    /// The tester's ways to a lower page. Tabs keep their own wave.
    #[test]
    fn every_way_to_a_lower_page_waits() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = Ui::new_proof()?;
        let mut app = open_home(&ui)?;
        app.model.more.lid.host = Some(crate::lid::Host {
            present: true,
            base: Some(crate::lid::Look::new(12)),
            ..Default::default()
        });
        let card = |app: &App| app.panel.as_ref().map_or(0, |p| p.frame.card[3]);
        let charging = Act::LidOpen(crate::lid::Moment::Charging as usize);
        for (from, act) in [
            (View::Home, Act::Open(View::History)),
            (View::Lid, charging),
        ] {
            app.show_view(from)?;
            old_rows_go(&mut app)?;
            let tall = card(&app);
            app.act(act)?;
            assert!(app.turning.is_some() && card(&app) == tall, "{from:?}");
            old_rows_go(&mut app)?;
            assert!(card(&app) < tall, "{from:?}");
        }
        let tabs = [
            View::Alerts,
            View::System,
            View::Animations,
            View::Hardware,
            View::Alerts,
        ];
        app.show_view(tabs[0])?;
        old_rows_go(&mut app)?;
        for v in tabs {
            app.show_view(v)?;
            assert!(app.turning.is_none(), "{v:?}: its pill goes at once");
        }
        Ok(())
    }

    /// Live, the line stood full while the number beside it counted down: its animation was
    /// refused for every card that stays longer than 10 s.
    #[test]
    fn the_countdown_line_shrinks_over_the_time_left()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        const LEN: u64 = 30_000;
        let ui = Ui::new_proof()?;
        let mut app = closing_home(&ui);
        app.panel = None;
        let mut c = card::restart(None);
        c.timeout_ms = LEN;
        let f = card::render(&ui, app.theme(), &c, &app.model, None, None, 1., 30)?;
        let line = f.tree.rect_of(card::LINE).ok_or("line")?;
        let host = ui.host(Kind::Bar, &f.tree, 200, false)?;
        app.popup = Some(Popup {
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
                scale: 2.,
                space: None,
                turned: None,
                wheeled: false,
            },
            tone: app.tone,
            card: c,
            // Half of its time has run.
            shown: Instant::now() - Duration::from_millis(LEN / 2),
            paused: Duration::ZERO,
            hovered_at: None,
            close_at: None,
            switching: None,
            secs: 15,
            aside: false,
        });
        // The line's length after `ms`, as a share of its track, and what is really left.
        let shown = |app: &App, ms: u64| {
            let p = app.popup.as_ref().ok_or("card")?;
            let mut obs = glass_ui::diagnostics::Observer::proof(&p.s.host)?;
            let end = Instant::now() + Duration::from_millis(ms);
            let mut got = (0., 0.);
            while Instant::now() < end {
                Input::pump(&mut [])?;
                Input::wait(&p.s.host, Duration::from_millis(8))?;
                let s = p.s.host.scale();
                let [x, y, w, _] = line.map(|v| (v as f32 * s) as usize);
                let left = p.left(Instant::now());
                obs.inspect_fixture(None, |width, _, px| {
                    let row = (y + 1) * width as usize;
                    let px = &px.as_chunks::<4>().0[row + x..row + x + w];
                    // The accent is far from the grey track.
                    let on = |p: &&[u8; 4]| {
                        let (lo, hi) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
                        hi - lo > 40
                    };
                    got = (px.iter().filter(on).count() as f32 / w as f32, left);
                })?;
            }
            Ok::<_, Box<dyn std::error::Error>>(got)
        };
        let live = app.motion;
        app.redraw_popup()?;
        let (a, left) = shown(&app, 500)?;
        assert!((a - left).abs() < 0.02, "{a} of {left}");
        let (b, left) = shown(&app, 1500)?;
        assert!(
            (b - left).abs() < 0.02 && b < a - 0.02,
            "{a}, {b} of {left}"
        );
        // Held under the pointer: it stands still.
        app.hover(Which::Popup, Some(1))?;
        let (held, _) = shown(&app, 400)?;
        let (still, left) = shown(&app, 900)?;
        assert!((held - still).abs() < 0.004 && (still - left).abs() < 0.02);
        app.hover(Which::Popup, None)?;
        // Reduce motion: right at every redraw, and nothing runs in between.
        app.motion.fade = true;
        app.redraw_popup()?;
        let (a, left) = shown(&app, 400)?;
        let (b, _) = shown(&app, 900)?;
        assert!((a - left).abs() < 0.03 && (a - b).abs() < 0.004, "{a}, {b}");
        // It stops with the card.
        app.motion = live;
        app.redraw_popup()?;
        app.dismiss();
        assert!(app.popup.as_ref().is_some_and(|p| p.s.closing.is_some()));
        Ok(())
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn a_tray_click_turns_a_settling_home_back_in_place() {
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        let moving = app
            .panel
            .as_mut()
            .unwrap()
            .host
            .batched(|_| Ok(()))
            .unwrap();
        app.settle.push(moving);
        // The hidden host refuses focus: the error is the end of the path, not the subject.
        let _ = app.on_msg(Msg::TrayLeft);
        assert!(app.parked.is_some(), "a closing Home was rebuilt");
        assert!(app.panel.as_ref().is_some_and(|p| p.closing.is_none()));
        assert_eq!(app.settle.len(), 1, "the trim is still waiting");

        // A closing sub-page is still rebuilt as Home (from the parked window).
        let mut app = closing_home(&ui);
        app.model.view = View::Alerts;
        let _ = app.on_msg(Msg::TrayLeft);
        assert!(app.parked.is_none() && app.panel.is_none(), "not rebuilt");
        assert!(app.model.view == View::Home);
    }

    /// Picking Eco closes the panel, so the change is never seen: the board comes in as it was
    /// last seen and the chips move once the page has landed.
    #[allow(clippy::unwrap_used)]
    #[test]
    fn the_chip_board_plays_the_change_on_the_next_visit() {
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        app.panel.as_mut().unwrap().closing = None;
        app.model = crate::ui::tests::model(true);
        app.show_view(View::Gpu).unwrap();
        old_rows_go(&mut app).unwrap();
        assert_eq!(app.model.more.board, None, "nothing remembered yet");
        app.settle.clear();
        app.redraw_panel().unwrap();
        assert_eq!(app.model.more.board, Some(core::STANDARD));
        app.show_view(View::Home).unwrap();
        app.model.status.reading.as_mut().unwrap().gpu = core::ECO;
        app.show_view(View::Gpu).unwrap();
        old_rows_go(&mut app).unwrap();
        assert!(!app.settle.is_empty(), "the page is on its way");
        app.redraw_panel().unwrap();
        assert_eq!(
            app.model.more.board,
            Some(core::STANDARD),
            "still the old one"
        );
        app.settle.clear();
        app.redraw_panel().unwrap();
        assert_eq!(app.model.more.board, Some(core::ECO), "and now it moves");
    }

    /// The pick itself closes the panel with the GPU page still the view: the new mode's status
    /// must not count as shown.
    #[test]
    fn a_status_with_no_panel_leaves_the_chip_board_as_last_seen()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = Ui::new_proof()?;
        let mut app = closing_home(&ui);
        app.panel.as_mut().ok_or("panel")?.closing = None;
        app.model = crate::ui::tests::model(true);
        app.show_view(View::Gpu)?;
        old_rows_go(&mut app)?;
        app.settle.clear();
        app.redraw_panel()?;
        assert_eq!(app.model.more.board, Some(core::STANDARD));
        app.panel = None;
        let mut eco = app.model.status.clone();
        eco.reading.as_mut().ok_or("reading")?.gpu = core::ECO;
        app.on_status(eco, true);
        assert_eq!(app.model.status.gpu(), core::ECO);
        assert_eq!(app.model.more.board, Some(core::STANDARD), "never seen");
        Ok(())
    }

    /// A page change moved the window one frame before its rows followed (the panel jumped by
    /// the pages' difference): the window keeps its place, the card changes height inside it.
    #[allow(clippy::unwrap_used)]
    #[test]
    fn a_page_change_never_moves_the_window() {
        use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        app.panel.as_mut().unwrap().closing = None;
        let place = |app: &App| {
            let p = app.panel.as_ref().unwrap();
            let mut r = RECT::default();
            // SAFETY: reads our own hidden window's rectangle.
            unsafe { GetWindowRect(p.host.hwnd(), &mut r).unwrap() };
            let bottom = p.frame.card[1] + p.frame.card[3];
            ([r.left, r.top, r.right, r.bottom], bottom)
        };
        let still = place(&app);
        let tall = app.panel.as_ref().unwrap().frame.card[3];
        for v in [View::Sound, View::Home, View::Cpu, View::Home] {
            app.show_view(v).unwrap();
            assert_eq!(place(&app), still, "{v:?} on its way");
            old_rows_go(&mut app).unwrap();
            assert_eq!(place(&app), still, "{v:?} arriving");
            app.settle.clear();
            app.trim_panel().unwrap();
            assert_eq!(place(&app), still, "{v:?} landed");
            let h = app.panel.as_ref().unwrap().frame.card[3];
            assert!((h == tall) == (v == View::Home), "{v:?} has its own height");
        }
    }

    /// Live, a row stayed lit after the wheel had carried it away from the pointer.
    #[test]
    fn the_wheel_asks_the_hover_again() -> Result<()> {
        use windows::Win32::Graphics::Gdi::ClientToScreen;
        let ui = Ui::new_proof()?;
        let mut app = closing_home(&ui);
        app.model.max_h = 460;
        app.model.view = View::Hardware;
        if let Some(p) = app.panel.as_mut() {
            p.closing = None;
        }
        app.redraw_panel()?;
        let p = app.panel.as_mut().ok_or("a panel")?;
        let (top, ..) = p.frame.scroll.ok_or("a page that scrolls")?;
        let s = p.host.scale();
        let first = p.frame.hits.iter().find(|h| h.r[1] >= top);
        let r = first.ok_or("a row")?.r;
        let mut at = POINT {
            x: ((r[0] + 9) as f32 * s) as i32,
            y: ((r[1] + 5) as f32 * s) as i32,
        };
        // SAFETY: our own hidden window's place.
        let _ = unsafe { ClientToScreen(p.host.hwnd(), &mut at) };
        // The next hover it says, asked the way the wheel's scroll asks.
        let over = |p: &mut Surface| -> Result<Option<usize>> {
            p.ask_hover(at);
            for _ in 0..20 {
                if let Some(Ui_::Hover(h)) = p.input.poll(&mut p.host, &p.keys)? {
                    return Ok(h);
                }
            }
            Err("no hover".into())
        };
        let was = over(p)?.ok_or("on a row")?;
        app.on_ui(Which::Panel, Ui_::Hover(Some(was)))?;
        app.on_ui(Which::Panel, Ui_::Wheel(was, -120))?;
        let p = app.panel.as_mut().ok_or("a panel")?;
        assert!(p.wheeled, "the wheel's scroll is followed");
        let until = Instant::now() + Duration::from_secs(1);
        let mut moved = false;
        while Instant::now() < until {
            let _ = Input::pump(&mut [])?;
            Input::wait(&p.host, Duration::from_millis(8))?;
            moved |= p.input.scroller().is_some_and(|s| s.changed());
        }
        assert!(moved, "the scroll says it moved");
        assert_eq!(p.hover, Some(was), "nobody told it yet");
        let now = over(p)?;
        assert_ne!(now, Some(was));
        app.on_ui(Which::Panel, Ui_::Hover(now))?;
        // The keyboard's own scroll leaves its row lit.
        app.on_ui(Which::Panel, Ui_::Focus(was))?;
        assert!(!app.panel.as_ref().ok_or("a panel")?.wheeled);
        let source = include_str!("app.rs");
        let step = source.split("fn step(").nth(1).ok_or("step")?;
        assert!(step[..600].contains("p.hover_again()"));
        Ok(())
    }

    /// Live, the choices that go with "No change" stood still under the tiles sliding down.
    #[test]
    fn rows_that_go_ride_with_the_ones_above_them() -> Result<()> {
        use crate::lid::Look;
        let ui = Ui::new_proof()?;
        let mut app = closing_home(&ui);
        app.model.view = View::LidPick;
        app.model.max_h = 870;
        app.lid_act(&Act::LidSet(0, Some(Look::new(5))))?;
        let full = app.page(None)?;
        app.lid_act(&Act::LidSet(0, None))?;
        let short = app.page(None)?;
        let down = short.card[1] as i32 - full.card[1] as i32;
        assert!(down > 100, "the card shrinks: {down}");
        let host = ui.host(Kind::Popup, &full.tree, 100, false)?;
        let wave = |since| Wave {
            since,
            going: &[],
            scrolled: 0.,
            lands: 0.,
            top: 0,
            bare: false,
        };
        let gone = |r: &&(usize, u32)| short.marks.rows.iter().all(|n| n.0 != r.0);
        let gone = full.marks.rows.iter().filter(gone).count();
        let rides = rows_out(&host, &full, &short, app.motion, &wave(9e9))?;
        assert!(
            gone > 10 && rides.len() == gone,
            "{} of {gone}",
            rides.len()
        );
        for (_, from, to) in rides {
            let by = to.origin[1] - from.origin[1];
            assert_eq!(by, down as f32 * host.scale());
        }
        // To "Off" the "Try it" row stays where it is: what rides down is cut at its top.
        app.lid_act(&Act::LidSet(0, Some(Look::Off)))?;
        let off = app.page(None)?;
        let host = ui.host(Kind::Popup, &full.tree, 100, false)?;
        let rides = rows_out(&host, &full, &off, app.motion, &wave(9e9))?;
        assert!(!rides.is_empty() && rides.iter().all(|r| look::is_cut(&r.0)));
        // A page that turns has its own wave.
        assert!(rows_out(&host, &full, &short, app.motion, &wave(0.))?.is_empty());
        Ok(())
    }

    #[allow(clippy::unwrap_used)]
    /// The batches landed while it closed, so nothing else would ever let them through.
    #[test]
    fn a_reversed_close_lets_clicks_above_the_card_through_again() {
        let ui = Ui::new_proof().unwrap();
        use windows::Win32::Graphics::Gdi::GetWindowRgnBox;
        let mut app = closing_home(&ui);
        let taken = |app: &App| {
            let mut r = RECT::default();
            // SAFETY: reads our own hidden window's region (0: it has none).
            let kind = unsafe { GetWindowRgnBox(app.panel.as_ref().unwrap().host.hwnd(), &mut r) };
            (kind.0 != 0).then_some([r.left, r.top, r.right, r.bottom])
        };
        assert_eq!(taken(&app), None, "a card on the move is never cut");
        let _ = app.open_panel();
        let [x, y, w, h] = app
            .panel
            .as_ref()
            .unwrap()
            .frame
            .area()
            .map(|v| 2 * v as i32);
        assert!(y > 0, "room above it");
        assert_eq!(taken(&app), Some([x, y, x + w, y + h]), "clicks above pass");
        // The next page change lifts it again until it has landed.
        app.show_view(View::Sound).unwrap();
        old_rows_go(&mut app).unwrap();
        assert_eq!(taken(&app), None);
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn a_moved_glass_slider_redraws_the_open_panel_once() {
        use glass_sys::tint;
        fn fills(n: &glass_ui::Node, out: &mut Vec<u32>) {
            if let glass_ui::Paint::Rect { argb, .. } = n.paint() {
                out.push(*argb);
            }
            n.children().iter().for_each(|c| fills(c, out));
        }
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        app.panel.as_mut().unwrap().closing = None;
        look::plain_glass();
        // The light card is the one the slider thins the most.
        app.tone = Tone::Light;
        let shows = |app: &App, g: u8| {
            let mut all = vec![];
            fills(&app.panel.as_ref().unwrap().frame.tree, &mut all);
            all.contains(&glass_ui::inner(Theme::new(true).card, g))
        };
        for g in [50, 0] {
            tint::force_liquid(Some(g));
            app.follow_glass().unwrap();
            assert!(!shows(&app, g), "nothing moved: no redraw");
            app.glass.0 = app.glass.0.wrapping_sub(1);
            app.follow_glass().unwrap();
            assert!(shows(&app, g), "{g}");
            assert!(app.glass == look_epoch() && app.tone == Tone::Light);
        }
        // Closed: nothing is drawn, the next open renders afresh.
        app.panel = None;
        app.glass.0 = app.glass.0.wrapping_sub(1);
        app.follow_glass().unwrap();
        assert!(app.panel.is_none() && app.popup.is_none());
        tint::force_liquid(None);
        let source = include_str!("app.rs");
        let step = &source[source.find("fn step(").unwrap()..source.find("fn trim_when").unwrap()];
        assert!(step.contains("self.follow_glass()"));
        assert!(source.contains(concat!("Changes::new(&d, ", "glass_sys::tint::load)")));
    }

    #[test]
    fn a_press_outside_is_watched_only_for_an_open_panel_out_of_a_game() {
        assert_eq!(wants_watch(Some(7), false, || false), Some(7));
        assert_eq!(
            wants_watch(Some(7), false, || true),
            None,
            "no hook in a game"
        );
        assert_eq!(wants_watch(Some(7), true, || false), None);
        assert_eq!(
            wants_watch(None, false, || panic!("closed: no game read")),
            None
        );
    }

    #[test]
    fn small_wheel_steps_add_up_on_a_volume_slider() {
        let mut rest = 0;
        assert_eq!(wheel_steps(&mut rest, 120), 5);
        assert_eq!(wheel_steps(&mut rest, -120), -5);
        let up: i32 = (0..12).map(|_| wheel_steps(&mut rest, 10)).sum();
        assert_eq!(up, 5, "12 small steps are one notch");
    }

    #[test]
    fn the_shown_volume_follows_the_keys() {
        let mut s = Sound {
            output: "Speakers".into(),
            volume: 40,
            muted: false,
            apps: vec![(3, "App".into(), 100)],
        };
        assert!(!follow(&mut s, 40, false, &[(3, 100), (9, 10)]));
        assert!(follow(&mut s, 42, true, &[(3, 80)]));
        assert_eq!((s.volume, s.muted, s.apps[0].2), (42, true, 80));
    }

    #[test]
    fn only_a_refused_disconnect_reads_the_devices_back() {
        use glass_sys::controls::{Command, Failure};
        let off = Command::DisconnectDevice("x".into());
        assert!(disconnect_failed(&[(off.clone(), Err(Failure::Failed))]));
        assert!(!disconnect_failed(&[(off, Ok(()))]));
        assert!(!disconnect_failed(&[(
            Command::Mute(true),
            Err(Failure::Failed)
        )]));
    }

    #[test]
    fn fan_speeds_are_read_again_only_while_the_page_shows() {
        assert!(fans_live(View::Fans, true, false));
        assert!(!fans_live(View::Fans, false, false));
        assert!(!fans_live(View::Fans, true, true));
        assert!(!fans_live(View::Home, true, false));
        let source = include_str!("app/more.rs");
        assert!(source.contains("wants_clocks(gpu, || !os::rtx_apps().is_empty())"));
    }

    #[test]
    fn a_sleeping_rtx_is_not_asked_for_its_clock() {
        for on_chip in [false, true] {
            assert!(!wants_clocks(core::ECO, || on_chip));
            assert!(wants_clocks(core::ULTIMATE, || on_chip));
            assert_eq!(wants_clocks(core::STANDARD, || on_chip), on_chip);
        }
    }

    #[test]
    fn an_unchanged_tray_tip_is_not_sent_again() {
        assert!(tray_stale(None, "Silent"));
        assert!(!tray_stale(Some("Silent"), "Silent"));
        assert!(tray_stale(Some("Silent"), "Turbo"));
    }

    #[test]
    fn plan_art_rests_with_the_screen_off() {
        assert!(art_moves(true, false));
        assert!(!art_moves(true, true));
        assert!(!art_moves(false, false));
    }

    #[test]
    fn a_settings_tab_comes_back_where_it_was_left() {
        let mut kept = Vec::new();
        assert_eq!(
            tab_scroll(&mut kept, View::Alerts, 90., View::System),
            Some(0.)
        );
        assert_eq!(
            tab_scroll(&mut kept, View::System, 30., View::Alerts),
            Some(90.)
        );
        assert_eq!(
            tab_scroll(&mut kept, View::Alerts, 0., View::System),
            Some(30.)
        );
        assert_eq!(
            tab_scroll(&mut kept, View::Home, 5., View::Alerts),
            Some(0.)
        );
        assert_eq!(tab_scroll(&mut kept, View::Alerts, 7., View::Home), None);
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn a_popup_button_opens_the_panel_on_its_page() {
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        // The hidden host refuses focus: the error is the end of the path, not the subject.
        let _ = app.act_from(Act::Open(View::Notes), Which::Popup);
        assert!(
            app.panel.as_ref().is_some_and(|p| p.closing.is_none()),
            "the panel stayed closed"
        );
    }

    /// B141: a closed panel drew Home first, then turned to the page that was asked for.
    #[allow(clippy::unwrap_used)]
    #[test]
    fn the_menus_settings_opens_on_alerts_and_never_draws_home() {
        let ui = Ui::new_proof().unwrap();
        // The hidden host refuses focus: that ends the path once the first page is laid.
        let mut app = closing_home(&ui);
        app.panel = None;
        let _ = app.menu_pick(Some(super::super::tray_menu::Pick::Settings));
        assert!(app.panel.is_none() && app.model.view == View::Alerts);
        assert!(app.model.more.count.is_none(), "Home's numbers counted up");

        let mut app = closing_home(&ui);
        app.panel = None;
        let _ = app.act_from(Act::Open(View::History), Which::Popup);
        assert!(app.panel.is_none() && app.model.view == View::History);
    }

    /// Where the space went: whatever ends the page ends the look at C:, and preview starts none.
    #[allow(clippy::unwrap_used)]
    #[test]
    fn the_look_at_the_disk_stops_with_its_page() {
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        app.panel.as_mut().unwrap().closing = None;
        app.act(Act::Open(View::Tools)).unwrap();
        app.act(Act::Open(View::Cleanup)).unwrap();
        app.act(Act::Open(View::Space)).unwrap();
        let map = |app: &App| app.model.more.v2.space.clone();
        assert!(app.panel.as_ref().unwrap().space.is_none(), "preview");
        assert!(map(&app).here().is_some() && map(&app).looking.is_none());
        app.act(Act::SpaceInto(0)).unwrap();
        assert!(map(&app).inside());
        app.act(Act::SpaceUp).unwrap();
        assert!(!map(&app).inside());
        // A real look, at a small folder of our own.
        let run = |app: &mut App| {
            let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui/panel");
            let scan = glass_sys::space::Scan::start(here, |_, _| ()).unwrap();
            app.model.more.v2.space.started(&scan);
            app.panel.as_mut().unwrap().space = Some(scan);
        };
        let over = |app: &App| {
            let gone = app.panel.as_ref().is_none_or(|p| p.space.is_none());
            gone && map(app).looking.is_none()
        };
        run(&mut app);
        assert!(!over(&app));
        app.act(Act::Open(View::Space)).unwrap();
        assert!(!over(&app), "its own tab again: it goes on");
        app.act(Act::Open(View::Cleanup)).unwrap();
        assert!(over(&app), "another page");
        app.act(Act::Back).unwrap();
        assert!(app.model.view == View::Tools, "the two tabs are one page");
        run(&mut app);
        let mut game = app.model.status.clone();
        game.game = true;
        app.on_status(game, false);
        assert!(over(&app), "a game");
        run(&mut app);
        app.close_panel();
        assert!(over(&app), "the panel closed");
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn back_returns_to_the_page_you_came_from() {
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        app.panel.as_mut().unwrap().closing = None;
        app.act(Act::Open(View::Tools)).unwrap();
        app.act(Act::Open(View::Session)).unwrap();
        app.act(Act::Back).unwrap();
        assert!(app.model.view == View::Tools);
        app.act(Act::Back).unwrap();
        assert!(app.model.view == View::Home);
        // Tabs are one page: Back leaves them all for where the first was opened from.
        app.act(Act::Open(View::Tools)).unwrap();
        app.act(Act::Open(View::Alerts)).unwrap();
        app.act(Act::Open(View::System)).unwrap();
        app.on_ui(Which::Panel, Ui_::Close).unwrap();
        assert!(app.model.view == View::Tools);
        // Home forgets the way; a page opened directly falls back to V1's table.
        app.show_view(View::Home).unwrap();
        app.show_view(View::Session).unwrap();
        app.act(Act::Back).unwrap();
        assert!(app.model.view == View::Home);
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn escape_clears_the_note_search_before_leaving() {
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        app.panel.as_mut().unwrap().closing = None;
        app.model.view = View::Notes;
        app.model.more.v2.note_query = "milk".into();
        app.on_ui(Which::Panel, Ui_::Close).unwrap();
        assert!(app.model.view == View::Notes && app.model.more.v2.note_query.is_empty());
        app.on_ui(Which::Panel, Ui_::Close).unwrap();
        assert!(app.model.view == View::Home);
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn escape_and_leaving_stop_a_hotkey_recording() {
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        app.panel.as_mut().unwrap().closing = None;
        app.model.view = View::Hotkeys;
        app.record_for_test();
        app.on_ui(Which::Panel, Ui_::Close).unwrap();
        assert!(app.model.view == View::Hotkeys && !app.v2_recording());
        app.record_for_test();
        app.act(Act::Back).unwrap();
        assert!(app.model.view != View::Hotkeys && !app.v2_recording());
        app.model.view = View::Hotkeys;
        app.record_for_test();
        app.close_panel();
        assert!(!app.v2_recording());
    }

    #[test]
    fn stay_awake_badge_wins_over_held() {
        assert_eq!(badge(true, true), Some(look::AMBER));
        assert_eq!(badge(true, false), Some(look::AMBER));
        assert_eq!(badge(false, true), Some(0xffff_ffff));
        assert_eq!(badge(false, false), None);
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn stay_awake_badge_is_a_moon() {
        let ui = Ui::new_proof().unwrap();
        let (colour, glyph) = mode_look("Turbo");
        // Around a badge's centre: (amber pixels, dark ring pixels) within `r` px.
        let centre = |dot: u32, c: i32, r: i32| {
            let node = icon_node(&ui, colour, glyph, Some(dot), 1.).unwrap();
            let px = ui.offscreen(&node, 100).unwrap();
            let (mut amber, mut dark) = (0, 0);
            for y in c - r..=c + r {
                for x in c - r..=c + r {
                    if (x - c).pow(2) + (y - c).pow(2) > r * r {
                        continue;
                    }
                    let p = &px[(y as usize * 32 + x as usize) * 4..][..4];
                    let (blue, green, red) = (p[0], p[1], p[2]);
                    if red > 180 && green > 110 && blue < 100 {
                        amber += 1;
                    }
                    if red < 60 && green < 60 && blue < 60 {
                        dark += 1;
                    }
                }
            }
            (amber, dark)
        };
        let (amber, dark) = centre(look::AMBER, 23, 4);
        assert!(amber > 4 && dark > 4, "not a crescent: {amber} {dark}");
        assert_eq!(centre(0xffff_ffff, 26, 2).1, 0, "the white dot stays solid");
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn a_footer_note_is_not_a_failed_plan() {
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        app.panel = None;
        app.footer_note("saved").unwrap();
        // done && !ok is what the hero calls "Not confirmed".
        assert!(app.model.switching.as_ref().is_some_and(|s| s.ok));
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn a_footer_note_gets_a_timer_when_the_panel_opens() {
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        app.panel = None;
        app.footer_note("saved").unwrap();
        assert!(app.clear_switch.is_none(), "may be written during a game");
        app.start_note_timer();
        assert!(app.clear_switch.is_some());
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn an_outside_mode_change_does_not_take_over_a_footer_note() {
        let ui = Ui::new_proof().unwrap();
        let mut app = closing_home(&ui);
        app.panel = None;
        app.footer_note("saved").unwrap();
        app.on_reply(Reply::Queued {
            id: 7,
            screen: false,
        })
        .unwrap();
        assert_eq!(app.model.switching.as_ref().unwrap().id, None);
        // A lost G-Helper still shows as a failure.
        app.on_reply(Reply::Unavailable).unwrap();
        assert!(app.model.switching.as_ref().is_some_and(|s| !s.ok));
    }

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
