//! The tray app's face: V1's panel, popups and Optimise pages (ModePicker.cs ControlPanel,
//! PickerForm, PlanHero, PlanTiles, TunePage) drawn with glass-ui. This file holds the parts tests
//! reach without a window: the worker that owns `core::Picker`, the 400 ms tray guard, the page
//! state and the words V1 shows. `look` draws, `panel` and `card` lay out, `app` runs Windows.

mod admin;
pub mod app;
mod art;
#[allow(clippy::too_many_arguments)] // drawing calls take a rect, text, font and colour
pub mod card;
mod fold;
#[allow(clippy::too_many_arguments)] // drawing calls take a rect, text, font and colour
pub mod look;
mod note;
pub mod pages2;
mod palette;
#[allow(clippy::too_many_arguments)] // drawing calls take a rect, text, font and colour
pub mod panel;
mod pictures;
#[cfg(test)]
mod tests;
mod tray_menu;

use crate::core::{
    self, Backend, Change, Done, Event, GpuStep, LimitError, Notice, Outcome, Picker, Plan,
    Reading, Reason, Request,
};
use crate::planner::{
    Machine,
    ai::Problem,
    check::{CheckResult, Snapshot},
    plan::{Action, Plan as Steps, Source, Suggestion},
};
use crate::stats::{BatteryRun, RunEnd, Stats};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};

pub const DOT: &str = " · ";
/// `Picker::tick` wants a call every 30 s.
pub const TICK_MS: u64 = 30_000;

// ---- The worker: the only owner of core::Picker (and so of every write) ----

/// What core says right now, copied for the UI thread after every change.
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub reading: Option<Reading>,
    pub ac: Option<bool>,
    pub history: Vec<Change>,
    pub game: bool,
    pub limit: i32,
    pub trip: bool,
    pub calib: i32,
    pub last_session: Option<String>,
    pub settings_problem: Option<&'static str>,
    /// The mode with an end.
    pub timed: Option<core::Timed>,
    /// Charging rests because the laptop is hot.
    pub heat_pause: bool,
}
impl Status {
    pub fn of<B: Backend>(p: &mut Picker<B>) -> Self {
        Self {
            reading: p.reading().cloned(),
            ac: p.ac(),
            history: p.history().iter().copied().collect(),
            game: p.backend.game_running(),
            limit: p.saved_limit(),
            trip: p.trip_active(),
            calib: p.calib_step(),
            last_session: p.state.get("last_session").map(str::to_owned),
            settings_problem: p.state.problem(),
            timed: p.timed(),
            heat_pause: p.heat_paused(),
        }
    }
    pub fn mode(&self) -> Option<i32> {
        self.reading.as_ref()?.mode
    }
    pub fn gpu(&self) -> i32 {
        self.reading.as_ref().map_or(core::UNKNOWN, |r| r.gpu)
    }
    pub fn held(&self) -> bool {
        self.trip || self.calib > 0
    }
    /// The limit the battery stops at now (100 while a trip or calibration holds it).
    pub fn stop_at(&self) -> i32 {
        if self.held() { 100 } else { self.limit }
    }
    /// "80%", or "—" while there is no reading (Status::default() has limit 0).
    pub fn pct(limit: i32) -> String {
        if limit > 0 {
            format!("{limit}%")
        } else {
            "—".into()
        }
    }
    pub fn name(&self, mode: i32) -> String {
        match &self.reading {
            Some(r) => r.name(mode).to_owned(),
            None => "Unknown".into(),
        }
    }
}

/// UI thread -> worker.
#[derive(Debug)]
pub enum Cmd {
    /// A plan, only for this power source (None = any).
    Plan(Plan, Option<bool>),
    /// The same until a time, then the mode from before.
    PlanFor(Plan, Option<bool>, core::Until),
    /// A mode slot with a GPU, or (None) the one that pairs with it (`--mode`, `--gpu`).
    Mode(i32, Option<i32>),
    Gpu(i32),
    /// After the user agreed to an Eco or restart step.
    GpuConfirm(i32),
    Limit(i32),
    Trip(bool),
    CalibStart(i32),
    CalibCancel,
    /// "Pause charging when very hot" starts or ends a pause.
    HeatPause(bool),
    /// The PC is going to sleep: a pause ends first, then the answer.
    Sleep(Sender<()>),
    Event(Event),
    /// One planner step through core's queue; the answer is whether it took.
    Act(Action, Sender<bool>),
    /// (a game is running, an app is on the RTX) for the planner.
    Busy(Sender<(bool, bool)>),
}

/// Worker -> UI thread.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// The request id to match a later `Done`; `screen` = Eco skipped, a screen hangs off the RTX.
    Queued {
        id: u64,
        screen: bool,
    },
    /// G-Helper is unreadable or lacks that custom mode.
    Unavailable,
    Done(Done),
    Gpu {
        target: i32,
        step: GpuStep,
        apps: Vec<String>,
    },
    Limit(Result<i32, LimitError>),
    Trip {
        on: bool,
        ok: bool,
    },
    Notice(Notice),
}

pub fn handle<B: Backend>(p: &mut Picker<B>, cmd: Cmd, now: u64) -> Vec<Reply> {
    match cmd {
        Cmd::Plan(plan, ac) => vec![match p.choose(plan, ac) {
            Some((id, screen)) => Reply::Queued { id, screen },
            None => Reply::Unavailable,
        }],
        Cmd::PlanFor(plan, ac, until) => vec![match p.choose_for(plan, ac, until, now) {
            Some((id, screen)) => Reply::Queued { id, screen },
            None => Reply::Unavailable,
        }],
        Cmd::Mode(m, gpu) => {
            let (id, screen) = p.switch(m, gpu);
            vec![Reply::Queued { id, screen }]
        }
        Cmd::Gpu(target) => {
            let step = p.set_gpu(target);
            let apps = if step == GpuStep::ConfirmEco {
                p.rtx_apps()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|a| a.0)
                    .collect()
            } else {
                Vec::new()
            };
            vec![Reply::Gpu { target, step, apps }]
        }
        Cmd::GpuConfirm(target) => {
            p.gpu_request(target);
            Vec::new()
        }
        Cmd::Limit(pct) => vec![Reply::Limit(p.set_limit(pct))],
        Cmd::Trip(on) => {
            let r = if on { p.start_trip(now) } else { p.end_trip() };
            vec![Reply::Trip { on, ok: r.is_ok() }]
        }
        Cmd::CalibStart(health) => p
            .calib_start(health, now)
            .map(Reply::Notice)
            .into_iter()
            .collect(),
        Cmd::CalibCancel => {
            p.calib_cancel();
            Vec::new()
        }
        Cmd::HeatPause(on) => {
            if on {
                p.heat_pause(now);
            } else {
                p.end_pause();
            }
            Vec::new()
        }
        Cmd::Sleep(done) => {
            p.end_pause();
            let _ = done.send(());
            Vec::new()
        }
        Cmd::Event(e) => p.on(e, now).into_iter().map(Reply::Notice).collect(),
        Cmd::Act(a, back) => {
            let _ = back.send(act(p, &a, now));
            Vec::new()
        }
        Cmd::Busy(back) => {
            let game = p.backend.game_running();
            // Unmeasurable counts as in use: Eco is only for a free RTX.
            let gpu = p.rtx_apps().is_none_or(|a| !a.is_empty());
            let _ = back.send((game, gpu));
            Vec::new()
        }
    }
}

/// A planner step through the same queue and checks as a click (so preview refuses it too).
fn act<B: Backend>(p: &mut Picker<B>, a: &Action, now: u64) -> bool {
    let id = match a {
        Action::Mode(m) => p.queue().push(Request::manual(Some(*m), None)),
        Action::Gpu { eco } => p.gpu_request(if *eco { core::ECO } else { core::STANDARD }),
        Action::Charge(pct) => return p.set_limit(*pct).is_ok(),
        // The screen's rate is the UI side's (Remote::apply), like closing apps.
        Action::Refresh { .. } => return false,
        // Closing apps is not core's: the UI side does it (app::close_apps).
        Action::Close(_) => return false,
    };
    while let Some(d) = p.work(Duration::from_secs(1), now) {
        if d.id == id {
            return matches!(d.outcome, Outcome::Confirmed | Outcome::Already);
        }
    }
    false
}

/// The worker loop: commands, queued requests, the 30 s tick. `out` gets every reply with a fresh
/// status (the app posts them to the UI thread). Ends on `Event::Exit` or when the UI is gone.
pub fn serve<B: Backend>(
    mut p: Picker<B>,
    rx: Receiver<Cmd>,
    mut out: impl FnMut(Vec<Reply>, Status),
    clock: impl Fn() -> u64,
) {
    let mut next = clock() + TICK_MS;
    out(Vec::new(), Status::of(&mut p));
    loop {
        // A job core scheduled sooner (the +6 s charge re-apply) wakes the loop on time.
        let due = p.next_job().map_or(next, |j| j.min(next));
        let mut cmds = match rx.recv_timeout(Duration::from_millis(due.saturating_sub(clock()))) {
            Ok(c) => vec![c],
            Err(RecvTimeoutError::Timeout) => Vec::new(),
            Err(RecvTimeoutError::Disconnected) => {
                let n = p.on(Event::Exit, clock());
                out(
                    n.into_iter().map(Reply::Notice).collect(),
                    Status::of(&mut p),
                );
                return;
            }
        };
        // Every pick already waiting is queued before the queue runs, so the newest wins.
        cmds.extend(rx.try_iter());
        // Exit comes after the picks before it have run; anything after it is dropped.
        let exit = cmds
            .iter()
            .position(|c| matches!(c, Cmd::Event(Event::Exit)))
            .and_then(|i| cmds.drain(i..).next());
        let mut cmds = cmds.into_iter();
        while let Some(c) = cmds.next() {
            let last_plan = cmds.len() == 0 && matches!(&c, Cmd::Plan(..) | Cmd::PlanFor(..));
            let mut replies = handle(&mut p, c, clock());
            // The click already rendered the requested plan. Dispatch before
            // Status::of walks processes, then deliver the ID and readback in
            // order in one wake. Never jump ahead of a newer waiting pick.
            if last_plan
                && matches!(replies.as_slice(), [Reply::Queued { .. }])
                && let Some(done) = p.work(Duration::ZERO, clock())
            {
                replies.push(Reply::Done(done));
            }
            out(replies, Status::of(&mut p));
        }
        while let Some(d) = p.work(Duration::ZERO, clock()) {
            out(vec![Reply::Done(d)], Status::of(&mut p));
        }
        if let Some(c) = exit {
            let replies = handle(&mut p, c, clock());
            out(replies, Status::of(&mut p));
            return;
        }
        if clock() >= due {
            next = clock() + TICK_MS;
            let n = p.tick(clock());
            out(
                n.into_iter().map(Reply::Notice).collect(),
                Status::of(&mut p),
            );
            // What a job queued runs now, not at the next wake.
            while let Some(d) = p.work(Duration::ZERO, clock()) {
                out(vec![Reply::Done(d)], Status::of(&mut p));
            }
        }
    }
}

/// What a click asks of the worker; None when the UI handles it itself.
pub fn command(act: &Act, m: &Model) -> Option<Cmd> {
    Some(match act {
        Act::Plan(p) => Cmd::Plan(*p, Some(m.ac())),
        Act::PlanFor(p, until) => Cmd::PlanFor(*p, Some(m.ac()), *until),
        Act::Gpu(g) => Cmd::Gpu(*g),
        Act::GpuConfirm(g) => Cmd::GpuConfirm(*g),
        Act::Limit(p) => Cmd::Limit(*p),
        Act::Trip(on) => Cmd::Trip(*on),
        Act::CalibStart => Cmd::CalibStart(m.stats.health_pct().map_or(-1, i32::from)),
        Act::CalibCancel => Cmd::CalibCancel,
        _ => return None,
    })
}

/// What a left click on the tray icon does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayClick {
    Open,
    Close,
    Ignore,
}
/// V1 Tray.LastClosed, narrowed: only true repeats are ignored. Pressing the icon takes focus
/// from the panel, which closes it, so that press's own click must not reopen it; and the
/// second half of a double-click must not undo the first. Every other click toggles.
#[derive(Default, Clone, Copy, Debug)]
pub struct TrayGuard {
    blurred_at: Option<u64>,
    clicked_at: Option<u64>,
}
impl TrayGuard {
    /// Press-to-release of a slow click, after focus already left the panel.
    pub const BLUR_MS: u64 = 600;
    /// A double-click's second click.
    pub const REPEAT_MS: u64 = 350;
    /// The panel closed because focus left it (a click outside it, or on the icon).
    pub fn blurred(&mut self, now_ms: u64) {
        self.blurred_at = Some(now_ms);
    }
    pub fn click(&mut self, now_ms: u64, open: bool) -> TrayClick {
        let within = |t: Option<u64>, ms: u64| t.is_some_and(|t| now_ms.saturating_sub(t) < ms);
        let blurred = within(self.blurred_at.take(), Self::BLUR_MS);
        if blurred && !open {
            return TrayClick::Ignore;
        }
        if within(self.clicked_at, Self::REPEAT_MS) {
            return TrayClick::Ignore;
        }
        self.clicked_at = Some(now_ms);
        if open {
            TrayClick::Close
        } else {
            TrayClick::Open
        }
    }
}

// ---- What the panel and popups show ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Home,
    Cpu,
    Mem,
    Gpu,
    Limit,
    Session,
    History,
    Tune,
    Perf,
    Batt,
    Plan,
    Review,
    Key,
    Check,
    Finding,
    Snap,
    /// Settings' tabs (V1 SettingsPage, plus Hardware).
    Alerts,
    System,
    Animations,
    Hardware,
    /// Volume for all sound and each app (V1 SoundPage).
    Sound,
    /// Fan speeds and curves, the RTX clock (from Hardware).
    Fans,
    /// Admin jobs and "Always run as admin" (from Hardware).
    Admin,
    // ---- Extras v2 (pages2.rs) ----
    /// Every tool as a tile (the header's grid button).
    Tools,
    Awake,
    Cleanup,
    /// Cleanup's second tab: what fills C:.
    Space,
    Notes,
    Snippets,
    AlertLog,
    Refresh,
    Bluetooth,
    Apps,
    Wifi,
    Hotkeys,
    Clips,
    Layouts,
    /// Sound outputs, EQ and the mic (from Sound).
    Outputs,
    // ---- AI (advisor::view) ----
    /// Suggestions waiting, auto changes to undo, the latest explanations.
    Advice,
    Ask,
    /// AI settings, its two feature pages and what's shared.
    Ai,
    AiFeatures,
    AiFeatures2,
    AiShared,
    Services,
    Devices,
    Dns,
    /// The lid light: a pattern for each moment, and one moment's choices (from Hardware).
    Lid,
    LidPick,
}
impl View {
    /// V1 ControlPanel.Back(): Tune's pages go back to it, the rest home.
    pub fn back(self) -> Self {
        match self {
            Self::Ask | Self::Ai => Self::Advice,
            Self::AiFeatures | Self::AiFeatures2 | Self::AiShared => Self::Ai,
            Self::Review => Self::Plan,
            Self::Perf | Self::Batt | Self::Plan | Self::Key | Self::Check => Self::Tune,
            Self::Finding | Self::Snap => Self::Check,
            Self::Fans | Self::Admin | Self::Lid => Self::Hardware,
            Self::LidPick => Self::Lid,
            Self::Devices | Self::Services | Self::Dns => Self::Admin,
            Self::Outputs => Self::Sound,
            _ => Self::Home,
        }
    }
    /// Pages that list apps: the sampler measures them while one is open.
    pub fn wants_apps(self) -> bool {
        matches!(
            self,
            Self::Cpu
                | Self::Mem
                | Self::Gpu
                | Self::Tune
                | Self::Perf
                | Self::Batt
                | Self::Plan
                | Self::Apps
                | Self::Refresh
        )
    }
}

/// Everything a click can mean, in the panel or a popup.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Close,
    Back,
    Open(View),
    GHelper,
    Plan(Plan),
    /// A plan until a time (the row a hold or right click on its icon opens).
    PlanFor(Plan, core::Until),
    /// Opens (or closes) that row.
    Timing(Option<Plan>),
    Gpu(i32),
    GpuConfirm(i32),
    Limit(i32),
    Trip(bool),
    CalibAsk,
    CalibStart,
    CalibCancel,
    /// Optimise: keep this app open (toggle), by exe name.
    Keep(String),
    /// Optimise: close the listed apps, then Turbo (true) or Silent.
    Tune(bool),
    /// The confirm popup's "Do it".
    TuneRun(bool),
    ToggleStep(usize),
    ApplyAsk,
    ApplyRun,
    RunCheck,
    Finding(usize),
    Source(String),
    FixAsk,
    FixRun,
    PasteKey,
    TestKey,
    RemoveKey,
    ShowSent,
    /// The battery log: draw this run (an index into `Stats::runs`).
    PickRun(usize),
    /// Popups: Got it / Not now / the X.
    Dismiss,
    /// Settings: the switch at this row of this tab (a speed row: the segment picked).
    Setting(View, usize, usize),
    Awake,
    AwakeStop,
    Hibernate,
    Optimize,
    Shaders,
    ShadersRun,
    Clips,
    Notes,
    Snippets,
    WifiFix,
    /// A volume slider: None = all sound, else the app's pid (the value comes from the pointer).
    Volume(Option<u32>),
    Mixer,
    /// An app row: ask, then ask it to close or end it (by exe name).
    EndAsk(String),
    EndClose(String),
    EndKill(String),
    /// The RTX watcher: Windows' power-saving GPU for this exe, or never ask about it again.
    UseIgpu(std::path::PathBuf),
    GpuIgnore(String),
    BreakStart,
    RestartNow,
    RestartLater,
    SleepReport,
    /// An ms-settings page (Source only opens web pages).
    Settings(&'static str),
    ForceKill(u32),
    /// Restarts Windows' sound (admin: the helper, else a UAC prompt).
    FixAudio,
    /// An admin job; the Ask form shows a confirm popup first.
    Admin(crate::helper::Action),
    AdminAsk(crate::helper::Action),
    /// Fans: full speed (asks first), or G-Helper's own curves again.
    FanMaxAsk,
    FanMax,
    FanRestore,
    /// Quiet wake: unmute, or never mute on this Wi-Fi.
    Unmute,
    QuietHome(String),
    /// Headphones pause: resume on the speakers.
    PlayPause,
    /// The AI features' pages and cards (ui::app::advice).
    Ai(crate::advisor::Tap),
    // ---- Extras v2 (ui::app::more2) ----
    /// A v2 page's own switch, stored under this key (the bool: its default).
    Flag(&'static str, bool),
    /// Stay awake for `AWAKE_FOR[i]`.
    AwakeFor(usize),
    CleanAsk(crate::extras::v2::Clean),
    CleanRun(crate::extras::v2::Clean),
    /// Where it went: into this folder, up, show it in Explorer. Numbers only, never a name.
    SpaceInto(usize),
    SpaceUp,
    SpaceOpen,
    /// A block that is no folder: pointing at it says its name, a tap does nothing.
    SpaceName,
    /// The battery log's graph: pointing along it reads the log there, a tap does nothing.
    GraphTouch,
    /// A note (its first line in the file): flip its pin (true) or its tick.
    NoteFlip(usize, bool),
    NoteClip,
    /// A note's delete button (its first line and stamp): asks first.
    NoteDeleteAsk(usize, String),
    NoteDelete(usize, String),
    NotesFile,
    /// Clears the notes search.
    NoteQuery,
    Palette,
    /// Snooze every alert for this many hours (0: wake them).
    Snooze(u64),
    /// Quiet hours: the next of `QUIET`.
    Quiet,
    /// Cycles an app's refresh rule (exe name).
    HzRule(String),
    BtDisconnect(String),
    AppsSort,
    /// Lists the quieter apps too, or hides them again.
    AppsMore,
    /// Pause (true) or resume an app by exe name.
    AppPause(String, bool),
    /// Calms (true) an app by exe name, or puts it back.
    AppCalm(String, bool),
    AppTreeAsk(String),
    AppTree(String),
    /// Frees memory now and reports what came back.
    AppTrim,
    WifiCheck,
    WifiStep(crate::extras::v2::Net),
    HotkeyRecord(crate::extras::Hotkey),
    HotkeysReset,
    Cheats,
    Layout(usize),
    /// A sound output (its id) becomes the default.
    Output(String),
    Eq(usize),
    MicMute,
    /// The lid light: a moment's choices, its look (None: no change), 3 s of it.
    LidOpen(usize),
    LidSet(usize, Option<crate::lid::Look>),
    LidTry(usize),
}

/// The planner's pages: what was asked, found and chosen (V1's statics around TunePage).
#[derive(Clone, Debug, Default)]
pub struct Tune {
    pub key_saved: bool,
    /// None: Gemini can be asked.
    pub ai_off: Option<Problem>,
    pub paused: bool,
    pub key_note: Option<String>,
    /// Exe names Optimise leaves open.
    pub kept: Vec<String>,
    pub asking: bool,
    /// The last answer: None = a game was running ("Not now").
    pub suggestion: Option<Option<Suggestion>>,
    /// The plan on the review page (selections toggled there).
    pub review: Option<Steps>,
    pub applying: bool,
    pub check: Check,
}
impl Tune {
    /// Consume the reviewed selection exactly once, even on a double tap.
    fn take_review(&mut self) -> Option<Steps> {
        if self.applying || self.review.as_ref()?.changes() == 0 {
            return None;
        }
        self.applying = true;
        self.review.take()
    }
}
#[derive(Clone, Debug, Default)]
pub struct Check {
    /// What it is doing now ("Reading this PC · about 20 seconds").
    pub stage: Option<String>,
    pub snap: Option<Snapshot>,
    pub result: Option<CheckResult>,
    pub note: Option<String>,
    pub pick: Option<usize>,
    pub fixing: bool,
}

/// A plan switch the panel or a popup is waiting on (V1 ModeChanges.Request).
#[derive(Clone, Debug, PartialEq)]
pub struct Switching {
    pub plan: Plan,
    pub id: Option<u64>,
    pub line: String,
    pub done: bool,
    pub ok: bool,
}

/// Everything the panel draws.
#[derive(Clone, Debug)]
pub struct Model {
    pub status: Status,
    /// extras.txt or ai.txt could not be read ([`core::State::problem`]).
    pub settings_problem: Option<&'static str>,
    pub stats: Stats,
    pub view: View,
    pub tune: Tune,
    pub switching: Option<Switching>,
    pub now_ms: u64,
    pub preview: bool,
    /// The work area's height in DIP: pages leave out rows that would not fit.
    pub max_h: u32,
    /// The battery log's graphed run; None = the newest.
    pub run_pick: Option<usize>,
    /// Where along the battery log's graph the pointer is, 0 to 1.
    pub touch_at: Option<f32>,
    /// What used the runs tapped on the open battery log (app names: never stored or logged).
    pub run_use: Vec<(i64, panel::RunUse)>,
    /// The plan whose end time is being picked, on its card.
    pub timing: Option<Plan>,
    pub more: Extras,
    /// The AI features (ui::app::advice keeps it current).
    pub advice: crate::advisor::Board,
    /// Motion for the next render (ui::app sets it): a page turning out, the toggle row held
    /// down (its knob stretches), the plan cell the blob's tail still covers (Liquid switch).
    pub motion: Moving,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Moving {
    /// The page about to be left (`look::Canvas::page_out`): its rows leave like a page
    /// (100 ms, 8 px left, from the top down).
    pub page_out: Option<i32>,
    pub pressed: Option<usize>,
    pub blob_tail: Option<usize>,
}

/// What V1's extras show (ui::app keeps it current).
#[derive(Clone, Debug, Default)]
pub struct Extras {
    pub settings: crate::extras::Settings,
    /// Stay awake: the download speed in MB/s; None = off.
    pub awake: Option<f64>,
    /// Shader caches and game clips in bytes; None while counting.
    pub shaders: Option<u64>,
    pub clips: Option<u64>,
    pub snippets: usize,
    pub pinned: usize,
    pub sound: Option<Sound>,
    /// The Sound page's app icons.
    pub sound_icons: Vec<AppIcon>,
    /// Bluetooth devices with a battery level.
    pub bt: Vec<(String, u8)>,
    /// Count-up numbers: progress 0-1 and the values it counts from.
    pub count: Option<(f32, [String; 4])>,
    /// The main screen's refresh rates (the planner's 60 Hz step).
    pub panel: Option<crate::planner::Panel>,
    pub fans: Option<Fans>,
    /// The graphics mode the chip board last showed: the next change moves on from it.
    pub board: Option<i32>,
    /// The admin helper answers; ModePicker is installed under Program Files.
    pub helper: (bool, bool),
    pub(super) admin_scan: u64,
    pub(super) admin_rows: Option<Vec<panel::Row>>,
    /// "Always run as admin".
    pub allowed: Vec<std::path::PathBuf>,
    /// Extras v2's pages (notes and snippets inside: never logged or sent to AI).
    pub v2: crate::extras::v2::Shown,
    pub lid: LidLight,
}
/// The lid light's pages.
#[derive(Clone, Debug, Default)]
pub struct LidLight {
    /// The strip and G-Helper's settings for it; None: not read yet.
    pub host: Option<crate::lid::Host>,
    /// The moment it shows now, and how full its bar is (of `lid::FULL`; None: no bar).
    pub now: Option<usize>,
    pub level: Option<u8>,
    /// The moment whose choices are open.
    pub pick: usize,
    pub failed: bool,
}
impl Extras {
    /// Why the lid light shows nothing of ours now.
    pub fn lid_note(&self, ac: bool) -> Option<&'static str> {
        let host = self.lid.host.as_ref()?;
        if !self.settings.feature("slash") {
            Some("Off: the light stays as G-Helper has it")
        } else if self.lid.failed {
            Some("The light did not answer")
        } else {
            host.blocked(ac)
        }
    }
}
/// What the Fans page shows (read on a thread).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fans {
    /// CPU, GPU rpm.
    pub rpm: [Option<u32>; 2],
    /// The firmware's curves for the current mode.
    pub curves: [Option<[u8; 16]>; 2],
    /// RTX clock now and its cap, MHz.
    pub clocks: Option<(u32, u32)>,
}
/// An app's icon: pid, BGRA width and height, pixels.
pub type AppIcon = (u32, u32, u32, std::sync::Arc<[u8]>);
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    pub output: String,
    pub volume: u8,
    pub muted: bool,
    /// (pid, name, volume)
    pub apps: Vec<(u32, String, u8)>,
}
impl Model {
    pub fn new(status: Status, stats: Stats, now_ms: u64, preview: bool) -> Self {
        Self {
            status,
            settings_problem: None,
            stats,
            view: View::Home,
            tune: Tune::default(),
            switching: None,
            now_ms,
            preview,
            max_h: 1000,
            run_pick: None,
            touch_at: None,
            run_use: Vec::new(),
            timing: None,
            more: Extras::default(),
            advice: crate::advisor::Board::default(),
            motion: Moving::default(),
        }
    }
    /// Keep seven completed runs visible, plus the current discharge if any.
    pub fn visible_runs(&self) -> std::ops::Range<usize> {
        let runs = &self.stats.runs;
        let active = usize::from(runs.last().is_some_and(|r| r.end.is_none()));
        runs.len().saturating_sub(7 + active)..runs.len()
    }
    /// The battery log's graphed run and its index.
    pub fn run(&self) -> Option<(usize, &BatteryRun)> {
        let runs = &self.stats.runs;
        let i = self
            .run_pick
            .filter(|i| self.visible_runs().contains(i))
            .or(runs.len().checked_sub(1))?;
        Some((i, &runs[i]))
    }
    /// The power source: the battery reading, else core's last event.
    pub fn ac(&self) -> bool {
        self.stats
            .battery
            .and_then(|b| b.value.ac)
            .or(self.status.ac)
            .unwrap_or(true)
    }
    pub fn percent(&self) -> Option<u8> {
        self.stats.battery?.value.percent
    }
    /// The plans the panel offers: V1 Modes() plus the USB-C chip on the charger.
    pub fn plans(&self) -> Vec<(Plan, i32)> {
        self.plans_on(self.ac())
    }
    fn plans_on(&self, ac: bool) -> Vec<(Plan, i32)> {
        let Some(r) = &self.status.reading else {
            return Vec::new();
        };
        let mut l = core::panel_plans(ac, r);
        if ac && let Some(m) = Plan::LowPowerCharging.mode(r) {
            l.push((Plan::LowPowerCharging, m));
        }
        l
    }
    /// The plan in force: the first offered plan on the active slot.
    pub fn current(&self, plans: &[(Plan, i32)]) -> Option<usize> {
        let m = self.status.mode()?;
        plans.iter().position(|p| p.1 == m)
    }
    /// The name of a mode slot as it was on that power source (past entries).
    pub fn title_on(&self, mode: i32, ac: bool) -> String {
        self.plans_on(ac).iter().find(|p| p.1 == mode).map_or_else(
            || mode_title(&self.status.name(mode)).into(),
            |p| plan_title(p.0).into(),
        )
    }
    /// The one name of a mode slot, on every surface.
    pub fn title_of(&self, mode: i32) -> String {
        self.title_on(mode, self.ac())
    }
    /// V1 FriendlyModeName.
    pub fn friendly(&self) -> String {
        match self.status.mode() {
            Some(m) => self.title_of(m),
            None => "G-Helper unavailable".into(),
        }
    }
    pub fn time_left(&self, mode: i32) -> Option<String> {
        let w = fallback_watts(mode, self.status.reading.as_ref());
        self.stats.time_left_minutes(mode, w).map(core::duration)
    }
    /// Battery time in a mode, plugged in or not (V1 PlanTiles: "if unplugged").
    pub fn estimate(&self, mode: i32) -> Option<String> {
        let mwh = f64::from(self.stats.battery?.value.remaining_mwh?);
        let w = self
            .stats
            .watts
            .get(&mode)
            .copied()
            .unwrap_or_else(|| fallback_watts(mode, self.status.reading.as_ref()));
        (mwh > 0. && w > 0.).then(|| core::duration(mwh / 1000. / w * 60.))
    }
}

pub fn plan_title(p: Plan) -> &'static str {
    match p {
        Plan::Work => "Work",
        Plan::Gaming => "Gaming",
        Plan::GamingOnBattery => "Gaming on battery",
        Plan::Silent => "Silent",
        Plan::MaxBattery => "Max Battery",
        Plan::Turbo => "Turbo",
        Plan::LowPowerCharging => "Low-power charging",
    }
}
pub fn plan_desc(p: Plan) -> &'static str {
    match p {
        Plan::Work => "Cool and quiet · apps, browsing and calls",
        Plan::Gaming => "Balanced at full power · RTX 4070 ready",
        Plan::GamingOnBattery => "Balanced + RTX 4070 on · drains fast",
        Plan::Turbo => "Full fan and power · loud · drains fast on battery",
        Plan::Silent => "Quiet fans · RTX off · browsing, video",
        Plan::MaxBattery => "Longest battery life · RTX off",
        Plan::LowPowerCharging => "On USB-C power? Silent · Eco GPU",
    }
}
pub fn plan_facts(p: Plan) -> [&'static str; 2] {
    match p {
        Plan::Work => ["Fans quiet", "RTX ready"],
        Plan::Gaming => ["Balanced", "RTX 4070 ready"],
        Plan::GamingOnBattery => ["RTX 4070 on", "Drains fast"],
        Plan::Turbo => ["Full fans", "Loud"],
        Plan::MaxBattery => ["Longest battery", "RTX off"],
        Plan::Silent => ["Fans quiet", "RTX off"],
        Plan::LowPowerCharging => ["Silent", "Eco GPU"],
    }
}
/// The G-Helper mode name a plan looks like (colour and glyph).
pub fn plan_look(p: Plan) -> (u32, char) {
    match p {
        Plan::Work => mode_look("Plugged In"),
        Plan::Gaming | Plan::GamingOnBattery => mode_look("Balanced"),
        Plan::Turbo => mode_look("Turbo"),
        Plan::Silent => mode_look("Silent"),
        Plan::MaxBattery => mode_look("Max Battery"),
        Plan::LowPowerCharging => (mode_look("Silent").0, '\u{e88e}'),
    }
}
/// V1 Ui.ModeColor and GHelper.ModeGlyph.
pub fn mode_look(name: &str) -> (u32, char) {
    match name {
        "Silent" => (0xff00c8ff, '\u{e708}'),
        "Balanced" | "Gaming" => (0xffff1e3a, '\u{e7fc}'),
        "Turbo" => (0xffff6a1a, '\u{e945}'),
        "Plugged In" | "Work" => (0xff8b5cf6, '\u{e821}'),
        "Max Battery" => (0xff22d47b, '\u{e7e8}'),
        _ => (0xffff1e3a, '\u{e713}'),
    }
}
pub fn mode_title(name: &str) -> &str {
    if name == "Plugged In" { "Work" } else { name }
}
/// One plain line when something known is slowing the laptop (the sampler judges, `Stats`). The
/// first cause wins; nothing in a game.
pub fn slow_line(m: &Model) -> Option<String> {
    if m.status.game {
        return None;
    }
    let s = &m.stats;
    // Trip charge and calibration drain on the charger on purpose.
    // (Paused for heat, the battery may help the charger.)
    if s.weak_charger && !m.status.held() && !m.status.heat_pause && s.battery.is_some() {
        return Some("Charger too weak: battery still draining".into());
    }
    if let Some(t) = s.cpu_temp_c.filter(|_| s.cpu_hot) {
        return Some(format!("CPU very hot: {} °C", t.value));
    }
    let ram = s.memory.filter(|_| s.memory_full)?;
    Some(format!("Memory almost full: {}%", ram.value.load_pct))
}

/// V1 FallbackWatts: drain guesses until this laptop has learned its own.
pub fn fallback_watts(mode: i32, r: Option<&Reading>) -> f64 {
    match mode {
        core::SILENT => 10.,
        core::BALANCED => 60.,
        core::TURBO => 78.,
        m if r.and_then(|r| r.find_mode("Max Battery")) == Some(m) => 7.5,
        _ => 15.,
    }
}

/// The words under the battery percent.
pub fn source_line(b: Option<crate::stats::Battery>) -> String {
    let Some(b) = b else {
        return "Unavailable".into();
    };
    live_watts(b).unwrap_or_else(|| source_word(b.ac).into())
}

fn source_word(ac: Option<bool>) -> &'static str {
    match ac {
        Some(true) => "Plugged in",
        Some(false) => "On battery",
        None => "Battery",
    }
}

/// The battery's own rate in mW, from 0.5 W up; None while it rests.
pub(crate) fn battery_flow(b: crate::stats::Battery) -> Option<i32> {
    b.rate_mw.filter(|r| r.unsigned_abs() >= 500)
}
/// Watts as measured. On the charger the battery's rate is what goes into it, not what comes
/// from the wall (a negative one there is a charger that cannot keep up); while it rests, the
/// processor's own meter is the only number there is.
fn live_watts(b: crate::stats::Battery) -> Option<String> {
    let (verb, mw) = match (b.ac, battery_flow(b)) {
        (Some(true), Some(r)) if r < 0 => ("Draining", r.unsigned_abs()),
        (_, Some(r)) if r < 0 => ("Using", r.unsigned_abs()),
        (Some(true), Some(r)) => ("Charging at", r.unsigned_abs()),
        (Some(true), None) => ("Processor using", b.chip_mw?),
        _ => return None,
    };
    Some(format!("{verb} {} W", (mw + 500) / 1000))
}

/// V1 PanelOverline: "Plugged in · 82% · Health 95%".
pub fn battery_line(m: &Model) -> String {
    let Some(b) = m.stats.battery.map(|b| b.value) else {
        return "Battery unavailable".into();
    };
    let mut source = source_word(b.ac).to_owned();
    if let Some(watts) = live_watts(b) {
        source = format!("{source}, {}", watts.to_lowercase().replace(" w", " W"));
    }
    let pct = b.percent.map_or("—".into(), |p| format!("{p}%"));
    let health = m
        .stats
        .health_pct()
        .map_or(String::new(), |h| format!("{DOT}Health {h}%"));
    format!("{source}{DOT}{pct}{health}")
}

/// V1 PanelStats: four (value, label) cells; "—" when a reading is missing or stale.
pub fn stat_cells(m: &Model) -> [(String, String); 4] {
    let s = &m.stats;
    let temp = s
        .cpu_temp_c
        .map_or("—".into(), |t| format!("{}°C", t.value));
    let ram = s
        .memory
        .map_or("—".into(), |r| format!("{}%", r.value.load_pct));
    let gpu = match m.status.gpu() {
        core::ECO => "Eco",
        core::STANDARD => "Standard",
        core::ULTIMATE => "Ultimate",
        _ => "—",
    };
    let b = s.battery.map(|b| b.value);
    let power = if b.and_then(|b| b.ac) == Some(false) {
        let left = m.status.mode().and_then(|mode| m.time_left(mode));
        (
            left.unwrap_or_else(|| "—".into()),
            "BATTERY LEFT".to_owned(),
        )
    } else {
        let limit = m.status.stop_at();
        let value = match b {
            None => "—",
            Some(b) if b.charging == Some(true) => "Charging",
            Some(b) if limit > 0 && b.percent.is_some_and(|p| i32::from(p) >= limit - 1) => {
                if limit >= 100 { "Full" } else { "At limit" }
            }
            Some(_) => "Plugged",
        };
        (value.to_owned(), format!("LIMIT {}", Status::pct(limit)))
    };
    [
        (temp, "CPU".into()),
        (ram, "MEMORY".into()),
        (gpu.into(), "GPU MODE".into()),
        power,
    ]
}

/// The page is one of the three live graphs.
pub fn is_live(v: View) -> bool {
    matches!(v, View::Cpu | View::Mem | View::Gpu)
}
/// The numbers that count up on the open page: the four on Home, or a live page's big one.
pub fn counted(m: &Model) -> [String; 4] {
    if is_live(m.view) {
        return [
            panel::live_graph::number(m),
            String::new(),
            String::new(),
            String::new(),
        ];
    }
    stat_cells(m).map(|c| c.0)
}

/// V1 StatusChips (the parts V2 has).
pub fn chips(s: &Status) -> Vec<String> {
    let mut c = Vec::new();
    if s.trip {
        c.push("Trip charge".into());
    }
    if s.calib > 0 {
        c.push(format!("Calibrating {}/3", s.calib));
    }
    c
}
/// V1 StatusChips: everything switched on, then Bluetooth batteries.
pub fn all_chips(m: &Model) -> Vec<String> {
    let x = &m.more;
    let mut c = Vec::new();
    if x.awake.is_some() || x.v2.awake.is_some() || x.v2.awake_auto.is_some() {
        c.push("Staying awake".into());
    }
    if x.v2.mic_muted == Some(true) {
        c.push("Mic muted".into());
    }
    if x.v2.snoozed_until.is_some_and(|u| u > m.now_ms) {
        c.push("Alerts snoozed".into());
    }
    c.extend(chips(&m.status));
    if x.pinned > 0 {
        c.push(format!("{} pinned", x.pinned));
    }
    c.extend(x.bt.iter().map(|(n, l)| format!("{n} {l}%")));
    c
}
/// "45 min", "2 h", "2 h 5 min" (V1 Dur).
pub fn dur(minutes: f64) -> String {
    let m = minutes.round().max(1.) as u64;
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

pub fn reason_text(r: Reason) -> &'static str {
    match r {
        Reason::Selected => "Selected in ModePicker",
        Reason::External => "External change",
        Reason::Power => "Your pick for this power source",
        Reason::Timed => "A timed mode ended",
    }
}
/// FILETIME: 100 ns since 1601.
fn file_time(at: SystemTime) -> i64 {
    let ms = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    ms * 10_000 + 11_644_473_600 * glass_sys::notifications::SECOND
}
/// "14:05", local time, as Windows writes it.
pub fn clock_time(at: SystemTime) -> String {
    glass_sys::widget_data::local_time(file_time(at))
}
/// "Today 14:05", "Yesterday 09:12", "Mon 14:05" within a week, else "12 days ago", local time.
pub fn day_time(at: SystemTime) -> String {
    use glass_sys::notifications::{SECOND, today, yesterday};
    let (ft, hm) = (file_time(at), clock_time(at));
    let today = today();
    if ft >= today {
        format!("Today {hm}")
    } else if ft >= yesterday() {
        format!("Yesterday {hm}")
    } else {
        let back = (today - ft) / (86_400 * SECOND) + 1;
        let wd = i64::from(glass_sys::preview::time().wDayOfWeek);
        match ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]
            .get((wd - back).rem_euclid(7) as usize)
        {
            Some(d) if back < 7 => format!("{d} {hm}"),
            _ => format!("{back} days ago"),
        }
    }
}

/// How a battery run ended, for the log.
pub fn run_end_text(e: Option<RunEnd>) -> &'static str {
    match e {
        None => "On battery now",
        Some(RunEnd::Plugged) => "Plugged in",
        Some(RunEnd::Died) => "Ran out",
        Some(RunEnd::Unknown) => "PC was off, end not seen",
    }
}

/// The graph spans elapsed time, including sleep. Estimates still use awake time.
pub fn run_time(r: &BatteryRun) -> String {
    let elapsed = r
        .points
        .first()
        .and_then(|p| r.seen.duration_since(p.when).ok())
        .unwrap_or_default();
    let min = elapsed.as_secs_f64() / 60.;
    if min >= 1. {
        core::duration(min)
    } else {
        "Under 1 min".into()
    }
}

/// "just now", "5 min ago", "2 h ago".
pub fn ago(now_ms: u64, at_ms: u64) -> String {
    let min = now_ms.saturating_sub(at_ms) / 60_000;
    match min {
        0 => "just now".into(),
        1..=59 => format!("{min} min ago"),
        _ => format!("{} h ago", min / 60),
    }
}

/// The plan pairs with the Eco GPU mode: the RTX goes off.
pub fn saves_gpu(p: Plan) -> bool {
    matches!(p, Plan::Silent | Plan::LowPowerCharging | Plan::MaxBattery)
}
/// V1 ModeChanges.Pending. `gpu`: the GPU mode now; Windows blanks the screen for a moment
/// while the RTX goes off.
pub fn pending_line(plan: Plan, last: Option<&str>, gpu: i32) -> String {
    let title = plan_title(plan);
    match last {
        _ if saves_gpu(plan) && !matches!(gpu, core::ECO | core::UNKNOWN) => {
            format!("Requesting {title}…{DOT}The screen may blink")
        }
        Some(l) => format!("Requesting {title}…{DOT}Last confirmed: {l}"),
        None => format!("Requesting {title}…"),
    }
}
/// V1 ModeChanges.Result, plus V2's preview refusal.
/// `actual` is the shown name of the mode last read back.
pub fn result_line(title: &str, d: &Done, actual: Option<String>) -> (String, bool) {
    match d.outcome {
        // The mode asked for: the slot's own name may be another plan's.
        Outcome::Confirmed | Outcome::Already => (format!("{title}{DOT}G-Helper confirmed"), true),
        Outcome::Failed(core::Fault::Preview) => (format!("Preview{DOT}nothing changed"), false),
        Outcome::Replaced => ("Replaced by a newer request".into(), false),
        Outcome::Skipped => (format!("The power source changed{DOT}nothing sent"), false),
        _ => (
            format!(
                "{}{DOT}Retry {title}",
                actual.map_or("No confirmation".into(), |n| format!("{n} last confirmed"))
            ),
            false,
        ),
    }
}

/// The planner's view of this laptop, from core and the stats (no OS reads here).
pub fn machine(m: &Model, active_app: &str) -> Machine {
    let s = &m.status;
    let slot = |name| {
        s.reading
            .as_ref()
            .and_then(|r| r.find_mode(name))
            .unwrap_or(-1)
    };
    let (work, max) = (slot("Plugged In"), slot("Max Battery"));
    let apps = m.stats.apps.as_ref().map(|a| a.value.clone());
    Machine {
        on_ac: m.ac(),
        percent: m.percent().map_or(-1, i32::from),
        cpu_total: apps.as_ref().map_or(0., |a| a.cpu_total),
        ram_load: m.stats.memory.map_or(-1, |r| i32::from(r.value.load_pct)),
        mode: s.mode().unwrap_or(core::UNKNOWN),
        gpu_mode: s.gpu(),
        charge_limit: s.limit,
        charge_held: s.held(),
        work_slot: work,
        work_key: work >= 0 && core::has_hotkey(work),
        max_battery_slot: max,
        max_battery_key: max >= 0 && core::has_hotkey(max),
        panel: m.more.panel.clone(),
        cpu: apps.as_ref().map_or_else(Vec::new, |a| a.cpu.clone()),
        mem: apps.as_ref().map_or_else(Vec::new, |a| a.memory.clone()),
        gpu_apps: apps
            .as_ref()
            .and_then(|a| a.gpu.clone())
            .unwrap_or_default(),
        active_app: active_app.into(),
        kept: m.tune.kept.clone(),
        game_running: s.game,
        cpu_temp: m.stats.cpu_temp_c.map_or(0, |t| i32::from(t.value)),
    }
}

/// "PLAN · PLUGGED IN · GEMINI" and friends.
pub fn source_text(s: &Source) -> String {
    match s {
        Source::Ai(by) => (*by).into(),
        Source::Rules(None) => "AI unavailable, using rules".into(),
        Source::Rules(Some(Problem::Preview)) => format!("Preview: Gemini off{DOT}using rules"),
        Source::Rules(Some(p)) => format!("AI unavailable ({p}), using rules"),
    }
}

/// Byte sizes the way V1 Sz wrote them.
pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.;
    if mb >= 1024. {
        format!("{:.1} GB", mb / 1024.)
    } else {
        format!("{} MB", mb.round())
    }
}

/// A warning held while a game ran, as it should show now: None when no longer true, the battery
/// ones at today's percent.
pub fn after_game(n: Notice, ac: bool, pct: Option<i32>) -> Option<Notice> {
    match (n, pct) {
        (Notice::BatteryLow(_) | Notice::BatteryCritical(_), _) if ac => None,
        (Notice::WeakCharger(_), _) if !ac => None,
        (Notice::BatteryLow(_), Some(p)) => Some(Notice::BatteryLow(p)),
        (Notice::BatteryCritical(_), Some(p)) => Some(Notice::BatteryCritical(p)),
        (n, _) => Some(n),
    }
}

/// A new popup in the same group replaces the old one (V1 PickerForm.Group).
pub fn notice_group(n: &Notice) -> &'static str {
    match n {
        Notice::Plugged { .. } | Notice::Unplugged => "source",
        Notice::BatteryLow(_) | Notice::BatteryCritical(_) | Notice::WeakCharger(_) => "battery",
        Notice::Calibration(_) | Notice::CalibrationDone { .. } => "calibration",
        Notice::TimedGaveUp => "timed",
    }
}
#[test]
fn a_confirmed_switch_is_named_as_it_was_asked() {
    let done = |outcome| Done {
        id: 1,
        request: crate::core::Request {
            mode: Some(0),
            gpu: None,
            origin: crate::core::Origin::Manual,
            ac: None,
        },
        outcome,
        actual: Some(0),
    };
    let actual = || Some("Balanced".to_owned());
    let (line, ok) = result_line("Gaming", &done(Outcome::Confirmed), actual());
    assert!(ok && line.starts_with("Gaming"), "{line}");
    let (line, ok) = result_line("Silent", &done(Outcome::Failed(core::Fault::Preview)), None);
    assert!(!ok && line.starts_with("Preview"), "{line}");
}
