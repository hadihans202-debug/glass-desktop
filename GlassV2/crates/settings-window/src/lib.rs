//! Glass V2 Settings window (Phase 7 part B). `GlassV2.exe --settings` opens it on the V2 profile;
//! `--fixture` uses a throwaway profile, `--pictures <dir>` renders hidden PNGs,
//! `--exercise` drives every control on a hidden window, `--keys` lists every key.
mod apply;
mod catalog;
mod extra;
mod facts;
mod plate;
mod preview;
mod store;
mod view;
use glass_sys::error_log::Call;
use glass_ui::TypeEnd;
use glass_ui::fade::Fade;
use glass_ui::{
    Appear, Curve, Event, Host, Input, Kind, Motion, Node, Paint, Preset, Scroll, Transform, Ui,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use store::Store;
use view::*;
/// This window's glass while its process starts (`plate`).
const WINDOW: plate::Plate = plate::Plate("Glass Settings");
/// The one glass slider's key (glass-sys tint.rs): 100 most liquid, 0 frosted.
const LIQUID: &str = "glass_liquid";
const V1: &str = r"C:\Program Files\G14 Tools\ModePicker\Glass\glass-settings.txt";
fn v1() -> Option<&'static Path> {
    Some(Path::new(V1)).filter(|p| p.is_file())
}
/// Native window chrome the foundation doesn't offer: a normal (not topmost, Alt-Tab) window,
/// its title, and moving it while the panel is dragged.
mod chrome {
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
            UI::{
                Input::KeyboardAndMouse::*,
                Shell::{DefSubclassProc, SetWindowSubclass},
                WindowsAndMessaging::*,
            },
        },
        core::w,
    };
    pub fn present(hwnd: HWND) {
        // SAFETY: only our own freshly created host window is restyled and shown.
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            SetWindowLongW(
                hwnd,
                GWL_EXSTYLE,
                ((ex & !WS_EX_TOOLWINDOW.0) | WS_EX_APPWINDOW.0) as i32,
            );
            let _ = SetWindowTextW(hwnd, w!("Glass Settings"));
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
            );
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
    }
    pub fn origin(hwnd: HWND) -> [i32; 2] {
        let mut r = RECT::default();
        // SAFETY: our own window and a stack rectangle.
        let _ = unsafe { GetWindowRect(hwnd, &mut r) };
        [r.left, r.top]
    }
    pub fn move_to(hwnd: HWND, [x, y]: [i32; 2]) {
        // SAFETY: move our own window without resizing or activating.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
    /// The pointer in physical screen pixels: window moves can't make it jitter.
    pub fn cursor() -> [i32; 2] {
        let mut p = windows::Win32::Foundation::POINT::default();
        // SAFETY: a stack POINT for the current cursor position.
        let _ = unsafe { GetCursorPos(&mut p) };
        [p.x, p.y]
    }
    /// The system's file or folder picker on its own STA thread; the window keeps running.
    pub fn pick(
        folder: bool,
        owner: HWND,
        wake: impl FnOnce() + Send + 'static,
    ) -> std::sync::mpsc::Receiver<Option<String>> {
        use windows::Win32::{System::Com::*, UI::Shell::*};
        let owner = owner.0 as isize;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // SAFETY: this thread owns the STA and the dialog; the path is copied before the
            // shell's memory is freed.
            let path = unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                    .is_ok()
                    .then(|| {
                        let picked = (|| {
                            let dialog: IFileOpenDialog =
                                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                                    .ok()?;
                            let kind = if folder {
                                FOS_PICKFOLDERS
                            } else {
                                FOS_FILEMUSTEXIST
                            };
                            let options = dialog.GetOptions().ok()?
                                | kind
                                | FOS_FORCEFILESYSTEM
                                | FOS_NOCHANGEDIR
                                | FOS_DONTADDTORECENT;
                            dialog.SetOptions(options).ok()?;
                            dialog.Show(Some(HWND(owner as *mut _))).ok()?;
                            let item = dialog.GetResult().ok()?;
                            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
                            let path = name.to_string().ok();
                            CoTaskMemFree(Some(name.0.cast()));
                            path
                        })();
                        CoUninitialize();
                        picked
                    })
                    .flatten()
            };
            if tx.send(path).is_ok() {
                wake()
            }
        });
        rx
    }
    pub fn hide(hwnd: HWND) {
        // SAFETY: hide our own window.
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
    /// One Settings window per profile: a second launch brings the first forward and exits.
    /// The mutex lives as long as the returned handle.
    pub fn single(name: windows::core::PCWSTR) -> Option<windows::Win32::Foundation::HANDLE> {
        use windows::Win32::{Foundation::*, System::Threading::CreateMutexW};
        // SAFETY: a named mutex owned by this process; the handle is closed at exit.
        unsafe {
            let handle = CreateMutexW(None, true, name).ok()?;
            if GetLastError() != ERROR_ALREADY_EXISTS {
                return Some(handle);
            }
            let _ = CloseHandle(handle);
            if let Ok(other) = FindWindowW(None, w!("Glass Settings")) {
                let _ = ShowWindow(other, SW_SHOW);
                let _ = SetForegroundWindow(other);
            }
            None
        }
    }
    /// WM_CLOSE (Alt+F4, the Dock's Quit and Close window) only asks to close, so the window
    /// leaves with its close motion. glass-ui's host hides on WM_CLOSE at once, with no motion.
    static CLOSE_ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    pub fn ask_on_close(hwnd: HWND) {
        // SAFETY: our own window on this thread; the subclass lives as long as the window.
        let _ = unsafe { SetWindowSubclass(hwnd, Some(on_close), 1, 0) };
    }
    unsafe extern "system" fn on_close(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if msg == WM_CLOSE {
            CLOSE_ASKED.store(true, std::sync::atomic::Ordering::Relaxed);
            // SAFETY: a no-op message to our own window wakes the pump's idle wait.
            let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };
            return LRESULT(0);
        }
        // SAFETY: every other message goes on to glass-ui's window procedure.
        unsafe { DefSubclassProc(hwnd, msg, w, l) }
    }
    /// True once after a WM_CLOSE.
    pub fn close_asked() -> bool {
        CLOSE_ASKED.swap(false, std::sync::atomic::Ordering::Relaxed)
    }
    /// A WM_CLOSE is waiting; the main loop still takes it.
    pub fn close_pending() -> bool {
        CLOSE_ASKED.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn in_front(hwnd: HWND) -> bool {
        // SAFETY: compares a borrowed handle with our own window's.
        unsafe { GetForegroundWindow() == hwnd }
    }
    /// Skip the page and drag regions in the Tab order by tabbing once more.
    pub fn tab(hwnd: HWND) {
        // SAFETY: a posted key message to our own window; Shift is read when it is handled.
        let _ =
            unsafe { PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(VK_TAB.0 as usize), LPARAM(0)) };
    }
}
/// Work area height in DIP at this display scale (0 = unknown, no limit).
// shortcut: the primary monitor's work area; read the window's own monitor if Settings opens elsewhere.
/// Window open (160 ms fade from 0.96) and close (150 ms leave to 0.96).
const OPEN: Appear = Appear {
    ms: 160.,
    scale: 0.96,
    ..Appear::ENTER
};
const CLOSE_FX: Appear = Appear {
    ms: 150.,
    scale: 0.96,
    ..Appear::EXIT
};
/// How long anything takes to leave or come with Reduce motion, in ms.
const FADE: f32 = 150.;
/// The longest a field's value may be typed or pasted.
const FIELD_LIMIT: usize = 4096;
const LOOKING: &str = "Looking up\u{2026}";
/// How long Spotlight's ask for one option counts, in ms: this window's start takes well under it.
const ASK_LIVES: i64 = 10_000;
/// The lit row's two beats, in ms: the page slides in first.
const BEATS: f32 = 1200.;
/// Light 150 ms Out, back 250 ms, light again 150 ms, away 400 ms: (part of `BEATS`, opacity).
fn beats() -> Vec<(f32, f32)> {
    let mut at = 250.;
    let mut keys = vec![(0., 0.), (at / BEATS, 0.)];
    for (ms, from, to, curve) in [
        (150., 0., 1., Curve::Out),
        (250., 1., 0.2, Curve::Standard),
        (150., 0.2, 1., Curve::Out),
        (400., 1., 0., Curve::Standard),
    ] {
        for step in 1..=8 {
            let t = step as f32 / 8.;
            let value = from + (to - from) * curve.at(t);
            keys.push((((at + ms * t) / BEATS).min(1.), value));
        }
        at += ms;
    }
    keys
}
/// One option of this window, for Spotlight.
pub struct Setting {
    pub key: &'static str,
    pub title: &'static str,
    /// Its page's name and tile glyph.
    pub page: &'static str,
    pub icon: char,
    pub caption: &'static str,
}
/// The options `query` finds, best first; none the window itself would hide on this PC, and no
/// whole pages. Opening one: `settings_page`, `settings_page_ask` (unix ms) and
/// `settings_row_ask` (its key) in one write, then the window.
pub fn find(query: &str, max: usize) -> Vec<Setting> {
    let mut store = Store::peek(&glass_sys::settings_text());
    if glass_sys::companion::installed().is_some() {
        store.show(store::GRAB, "1".into());
    }
    if let Some(level) = glass_sys::quick::keyboard_light(true) {
        store.show("keyboard_light", level.to_string());
    }
    find_in(query, max, &store)
}
fn find_in(query: &str, max: usize, store: &Store) -> Vec<Setting> {
    catalog::search(query)
        .into_iter()
        .filter(|f| f.section != catalog::PAGE)
        .map(|f| (&catalog::pages()[f.page], catalog::row(f)))
        .filter(|(_, r)| !r.key.is_empty() && !hidden(r, store))
        .take(max)
        .map(|(page, r)| Setting {
            key: r.key,
            title: r.title,
            page: page.name,
            icon: page.glyph,
            caption: r.caption,
        })
        .collect()
}
/// Why "Try it" would bring no snow and no rain (desktop-extras weather.rs `tick`).
fn stays_dry(on: bool, saver: bool) -> Option<&'static str> {
    match (on, saver) {
        (false, _) => Some("Turn on Rain and snow first"),
        (_, true) => Some("Not in Energy Saver"),
        _ => None,
    }
}
#[test]
fn try_it_says_why_nothing_falls() {
    assert!(stays_dry(false, false).is_some_and(|w| w.starts_with("Turn on")));
    assert!(stays_dry(false, true).is_some_and(|w| w.starts_with("Turn on")));
    assert!(stays_dry(true, true).is_some_and(|w| w.contains("Energy Saver")));
    assert_eq!(stays_dry(true, false), None);
}
/// The buttons that show something outside this window. False: Glass isn't running to do it.
fn open_elsewhere(key: &str, store: &Store) -> bool {
    let explorer = |what: &std::ffi::OsStr| {
        let _ = std::process::Command::new("explorer.exe").arg(what).spawn();
        true
    };
    match key {
        "open_focus" => glass_sys::preview::ask("focus-page").unwrap_or(false),
        "edit_widgets" => glass_sys::preview::ask("widgets").unwrap_or(false),
        "win_notifications" => explorer("ms-settings:notifications".as_ref()),
        // The Notification Center shows it on its normal banner path.
        "sample_banner" => glass_sys::preview::ask("sample-banner").unwrap_or(false),
        "show_whats_new" | "depth_subject" => std::env::current_exe()
            .and_then(|exe| {
                let what = if key == "depth_subject" {
                    "--wall-subject"
                } else {
                    "--whats-new"
                };
                std::process::Command::new(exe).arg(what).spawn()
            })
            .is_ok(),
        // The wallpaper part of the running shell lets it snow, then rain.
        "weather_try" => desktop_extras::try_weather().unwrap_or(false),
        "prompter_edit" => glass_sys::preview::launch_surface("prompter-edit").is_ok(),
        "open_modepicker" => std::env::current_exe()
            .map(|exe| exe.with_file_name("ModePickerV2.exe"))
            .and_then(|exe| std::process::Command::new(exe).spawn())
            .is_ok(),
        "lyrics_open" => {
            // The bar's own default folder (bar/src/lyrics.rs).
            let folder = store
                .get("lyrics_folder")
                .filter(|v| !v.trim().is_empty())
                .map(PathBuf::from)
                .or_else(|| {
                    let music = PathBuf::from(std::env::var_os("USERPROFILE")?).join("Music");
                    let default = music.join("Lyrics");
                    let _ = std::fs::create_dir_all(&default);
                    Some(default)
                });
            folder
                .filter(|f| f.is_dir())
                .is_none_or(|f| explorer(f.as_os_str()))
        }
        _ => true,
    }
}
/// The soft tick of a switch. "Glass sounds" itself is silent off; on, it is heard once it is
/// saved, for the sound asks the file.
fn toggle_sound(key: &str, on: bool) {
    use glass_sys::sounds::{Sound, play};
    match (key, on) {
        ("glass_sounds", false) => {}
        ("glass_sounds", true) => {
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                play(Sound::ToggleOn);
            });
        }
        (_, true) => play(Sound::ToggleOn),
        (_, false) => play(Sound::ToggleOff),
    }
}
/// A slider row's unit, for its live value label.
fn unit(key: &str) -> &'static str {
    catalog::pages()
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|s| s.rows)
        .find_map(|r| match r.ctl {
            catalog::Ctl::Slider { unit, .. } if r.key == key => Some(unit),
            _ => None,
        })
        .unwrap_or("")
}
/// The system picker only for the live window, in front, with no game on screen.
fn may_browse(live: bool, in_front: bool, game: bool) -> bool {
    live && in_front && !game
}
fn work_h(scale: f32) -> u32 {
    glass_sys::desktop::work_area().map_or(0, |r| ((r.bottom - r.top) as f32 / scale) as u32)
}
/// The layer a held control scales and how far: sidebar rows and fields 0.98, buttons and
/// segments 0.96, swatches and checkboxes 0.9; a switch's knob grows while held (it stretches
/// on release). 1 = no press.
fn press_target(h: Hit) -> (usize, f32) {
    match h.action {
        Action::Page(_) | Action::Edit(_) | Action::Open(_) => (h.id, 0.98),
        Action::Button(_) | Action::Close => (h.id, 0.96),
        Action::Set("glass_colour", _) => (h.id, 0.9),
        Action::Set(catalog::SCENE, _) => (h.id, 0.96),
        // A segment's hit is an empty leaf 12 ids after its label (view.rs Choice).
        Action::Set(..) => (h.id - 12, 0.96),
        Action::Toggle(_, _, true) => (h.id, 0.9),
        Action::Toggle(_, _, false) => (h.id + 1, 1.12),
        _ => (h.id, 1.),
    }
}
fn instant() -> Motion {
    Motion {
        preset: Preset::Snappy,
        fade: false,
        live: false,
        instant: true,
        speed: 1.,
    }
}
struct App<'a> {
    ui: &'a Ui,
    store: Store,
    view: View,
    theme: Theme,
    frame: Frame,
    host: Host<'a>,
    input: Input,
    scroll: Scroll,
    /// The page's rows melt at its top and bottom edge.
    fade: Option<Fade>,
    /// The viewport `scroll` moves (`View::list`).
    list: usize,
    targets: Vec<usize>,
    pressed: Option<Hit>,
    /// A control pressed with Enter/Space: held until the key is up.
    keyed: Option<Hit>,
    mouse: bool,
    /// Window origin and cursor (screen pixels) when the drag began.
    window_drag: Option<([i32; 2], [i32; 2])>,
    /// Display scale the frame was built for.
    scale: f32,
    /// The Menu Bar page has been built once while idle.
    warm: bool,
    knob: Option<Transform>,
    admin: Option<std::sync::mpsc::Receiver<String>>,
    /// The field being edited wants its native box.
    open_box: bool,
    /// Another app came forward mid-draft: only going back to the field saves it.
    left: bool,
    /// The city being looked up for General > Weather.
    weather: Option<std::sync::mpsc::Receiver<Option<glass_sys::widget_data::City>>>,
    /// Whether the last keyboard light change took.
    keyboard: Option<std::sync::mpsc::Receiver<bool>>,
    velvet: Option<(
        &'static str,
        std::sync::mpsc::Receiver<std::result::Result<&'static str, &'static str>>,
    )>,
    verification: Option<std::sync::mpsc::Receiver<bool>>,
    /// The sign-in task's real state, once a change or the opening read-back ends.
    autostart: Option<std::sync::mpsc::Receiver<bool>>,
    verified: bool,
    return_query: Option<String>,
    flash_until: Option<Instant>,
    /// The wallpaper tiles' pictures as they are made, one after another; asked for once.
    stills: Option<std::sync::mpsc::Receiver<(usize, Still)>>,
    stills_asked: bool,
    /// When the sidebar pill has reached the picked name (`View::riding`).
    ride: Option<Instant>,
    /// What is behind the window, as a colour (`Tone::ground`): it picks dark or light and
    /// stays while the window is open.
    tone: u32,
    /// The wallpaper's colour.
    wall: u32,
    battery: bool,
    windows: bool,
    live: bool,
    warned: bool,
    /// Page row under the pointer (its fill id).
    row: Option<usize>,
    /// The lit button or segment: its layer and resting fill.
    over: Option<(usize, u32)>,
    /// The open file picker and the Browse button that asked.
    picker: Option<(&'static str, std::sync::mpsc::Receiver<Option<String>>)>,
    /// The search shows the last words again: the next letter starts over.
    stale: bool,
    /// The glass generation this window was last drawn for.
    glass: u32,
    /// The pages' facts, read while the graphics device was made (`open`).
    early: Option<std::thread::JoinHandle<facts::Facts>>,
}
type Result<T> = view::Result<T>;
impl<'a> App<'a> {
    fn new(ui: &'a Ui, mut store: Store, tone: u32, live: bool, visible: bool) -> Result<Self> {
        if !visible {
            facts::fill(&mut store, live);
        }
        let page = store
            .get("settings_page")
            .and_then(|n| catalog::pages().iter().position(|p| p.name == n))
            .unwrap_or(0);
        let mut view = View {
            page,
            work_h: work_h(1.),
            bare: visible,
            plate: visible,
            ..Default::default()
        };
        let theme = Theme::new(&store, tone);
        let mut input = Input::default();
        // Space types into search; on a focused control it is handled in `typed`.
        input.separate_space();
        // Moves inside the page region drive the per-row hover.
        input.report_moves(true);
        let open = |view: &View| -> Result<_> {
            let frame = frame(ui, theme, &store, view, false)?;
            let percent = if visible { 0 } else { 100 };
            let host = ui.host(Kind::Popup, &frame.tree, percent, false)?;
            Ok((frame, host))
        };
        // A page that cannot be built never keeps the window from opening.
        let (mut frame, host) = match open(&view) {
            Ok(built) => built,
            Err(_) => {
                view.page = 0;
                open(&view).or_else(|_| {
                    view.broken = true;
                    open(&view)
                })?
            }
        };
        let [list, rows] = view.list();
        let scroll = Scroll::attach(&host, list, rows)?;
        let (regions, targets) = frame.regions();
        host.regions(&regions)?;
        // The host keeps the tree; holding a second copy only costs memory.
        frame.tree = Node::leaf(1, 1, Paint::Empty)?;
        if visible {
            // Window class: opens from 0.96 and clear (see `App::open`).
            host.seed(ROOT, 1., 0.)?;
        }
        let mut app = Self {
            ui,
            store,
            view,
            theme,
            frame,
            host,
            input,
            scroll,
            fade: None,
            list,
            targets,
            pressed: None,
            keyed: None,
            mouse: false,
            window_drag: None,
            scale: 1.,
            warm: false,
            knob: None,
            admin: None,
            open_box: false,
            left: false,
            weather: None,
            keyboard: None,
            velvet: None,
            verification: None,
            autostart: live.then(|| apply::autostart(None, None)),
            verified: false,
            return_query: None,
            flash_until: None,
            stills: None,
            stills_asked: false,
            ride: None,
            tone,
            wall: tone,
            battery: glass_sys::status::power().is_ok_and(|p| p.ac == Some(false)),
            windows: glass_ui::windows_motion().unwrap_or(true),
            live,
            warned: false,
            row: None,
            over: None,
            picker: None,
            stale: false,
            glass: glass_sys::tint::generation(),
            early: None,
        };
        if catalog::pages()[app.view.page].name == "About" {
            app.request_admin("admin_probe");
        }
        // The first frame was drawn at 100 %; redraw previews at the window's real density.
        if app.host.scale() != 1. {
            app.rebuild(None)?;
        }
        app.soft_edge();
        Ok(app)
    }
    /// One look at what is behind, before the first frame shows; the rim picture is cut from the
    /// same one.
    fn behind(&mut self) -> Result<()> {
        // A panel tinted with the wallpaper's colour is drawn with it from the first frame, or it
        // changes colour while opening. Any other colour does not wait for this.
        if self.store.get("glass_colour") == Some("wallpaper") {
            let read = glass_sys::preview::wallpaper_tone;
            self.wall = read().unwrap_or(self.wall);
        }
        let s = self.host.scale();
        let px = |v: u32| (v as f32 * s).round() as i32;
        let [x, y] = chrome::origin(self.host.hwnd());
        let at = [x + px(M), y + px(M), px(W), px(self.frame.panel_h)];
        self.tone = glass_ui::tone_at(at, s).ground();
        self.rebuild(None)?;
        self.host.prepare_lens();
        Ok(())
    }
    /// The window comes up: opening from 0.96, or, when the shell's plate has already opened
    /// there, as it stands right under it, and the plate goes.
    fn arrive(&mut self) -> Result<()> {
        if self.live {
            WINDOW.announce(self.host.hwnd());
        }
        let plate = self.live.then(|| WINDOW.take()).flatten();
        // The plate has the sidebar's words, so this frame has them too.
        self.view.plate = plate.is_none();
        // The plate drew its rows without the facts: a first frame with them would move them in
        // one step. They come on the next turn, with motion (`furnish`).
        if plate.is_none() {
            self.take_facts();
        }
        if self.live {
            self.behind()?;
        }
        if let Some(plate) = plate {
            // Only the look had to miss it: a recording or a shared screen shows it again.
            plate::ask_aside(plate, false);
            self.host.seed(ROOT, 1., 1.)?;
            chrome::present(self.host.hwnd());
            return Ok(plate::end(plate)?);
        }
        chrome::present(self.host.hwnd());
        let m = self.motion(Preset::Snappy, "settings_page");
        self.host.transition(ROOT, OPEN, false, m)?;
        Ok(())
    }
    /// The page's facts, once their thread has read them (true). Nothing waits for them: the
    /// rows stand without them.
    fn take_facts(&mut self) -> bool {
        let Some(read) = self.early.take_if(|t| t.is_finished()) else {
            return false;
        };
        match read.join() {
            Ok(read) => facts::put(&mut self.store, read),
            Err(_) => facts::fill(&mut self.store, self.live),
        }
        true
    }
    /// The preview of a window that opened without it, once its words are on screen: reading the
    /// wallpaper and drawing the picture took half a second.
    fn furnish(&mut self) -> Result<()> {
        let came = self.take_facts();
        if !came && self.early.is_none() {
            facts::fill(&mut self.store, self.live)
        }
        if self.live {
            self.wall = glass_sys::preview::wallpaper_tone().unwrap_or(self.tone);
        }
        self.view.bare = false;
        // A row that only the facts bring (the keyboard light) pushes the rest down, and the
        // picture's blank card fades out under it (an unanimated build would drop it at once).
        let rows = self.motion(Preset::Snappy, "switches");
        self.rebuild(Some(rows))?;
        if self.view.broken {
            self.view.page = 0;
            self.view.broken = false;
            self.rebuild(None)?;
        }
        let m = self.motion(Preset::Snappy, "settings_page");
        let come = Appear {
            ms: 220.,
            offset: [16., 0.],
            scale: 1.,
            ..Appear::ENTER
        };
        for id in [Some(PREVIEW), self.frame.link].into_iter().flatten() {
            if self.host.layer(id).is_ok() {
                // An animated rebuild has already begun the default entrance: carried on from
                // there, before it was ever drawn, the picture came at full strength.
                self.host.seed(id, 1., 0.)?;
                self.host.transition(id, come, false, m)?;
            }
        }
        self.show_asked()
    }
    /// Spotlight opened this window for one option: it is lit once the page stands. An ask from
    /// an earlier opening is only cleared.
    fn show_asked(&mut self) -> Result<()> {
        let fresh = self
            .store
            .get("settings_page_ask")
            .and_then(|at| at.parse().ok())
            .is_some_and(|at: i64| (0..ASK_LIVES).contains(&(glass_core::unix_ms() as i64 - at)));
        match self.take_row_ask() {
            Some(row) if fresh => self.show_row(row),
            _ => Ok(()),
        }
    }
    /// The option Spotlight asked for, once: a later opening must not light it again.
    fn take_row_ask(&mut self) -> Option<catalog::Found> {
        let key = self.store.get("settings_row_ask").unwrap_or_default();
        if key.is_empty() {
            return None;
        }
        let found = catalog::find_row(key).filter(|&f| !hidden(catalog::row(f), &self.store));
        self.store.set("settings_row_ask", "");
        found
    }
    /// Turns to a row's page, brings the row into view and lights it.
    fn show_row(&mut self, f: catalog::Found) -> Result<()> {
        self.view.field = false;
        self.view.setup = None;
        let id = view::row_id(f);
        self.view.flash = Some(id);
        self.flash_until = Some(Instant::now() + Duration::from_millis(1200));
        self.page(f.page, self.motion(Preset::Snappy, "settings_page"))?;
        if let Some(hit) = self
            .frame
            .hits
            .iter()
            .find(|h| h.scroll && (id..id + 40).contains(&h.id))
        {
            let (top, bottom) = (hit.r[1].saturating_sub(16), hit.r[1] + hit.r[3] + 16);
            // page() just began a list at its top.
            self.scroll_to(top, bottom, Some(0.))?;
        }
        self.pulse(id + 34)
    }
    /// Two soft beats of the lit row's own layer, once, on the compositor. Reduce motion: a
    /// steady light.
    fn pulse(&self, light: usize) -> Result<()> {
        use windows::core::h;
        let m = self.motion(Preset::Snappy, "settings_page");
        if m.instant || m.fade {
            return Ok(());
        }
        let Ok(layer) = self.host.layer(light) else {
            return Ok(());
        };
        self.host.seed(light, 1., 0.)?;
        let c = layer.Compositor()?;
        let line = c.CreateLinearEasingFunction()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        for (at, value) in beats() {
            a.InsertKeyFrameWithEasingFunction(at, value, &line)?;
        }
        a.SetDuration(windows::Foundation::TimeSpan {
            Duration: (BEATS * 10_000.) as i64,
        })?;
        Ok(layer.StartAnimation(h!("Opacity"), &a)?)
    }
    /// The first-run setup at `step`, on that step's page; past the last one, back on About.
    fn setup(&mut self, step: usize) -> Result<()> {
        let steps = &catalog::SETUP;
        self.view.setup = (step < steps.len()).then_some(step);
        let name = steps.get(step).map_or("About", |s| s.page);
        let page = catalog::pages().iter().position(|p| p.name == name);
        let m = self.motion(Preset::Snappy, "settings_page");
        self.page(page.unwrap_or(0), m)
    }
    /// The moving wallpaper's scenes as they look now, drawn one after another on a thread of
    /// their own; each fades into its tile (`tick`).
    fn ask_stills(&mut self) {
        if !self.live
            || self.stills_asked
            || self.view.bare
            || catalog::pages()[self.view.page].name != "Desktop and Widgets"
            || glass_sys::desktop::game_holds_screen()
        {
            return;
        }
        self.stills_asked = true;
        let Some(catalog::Ctl::Choice(scenes, _)) =
            catalog::find_row(catalog::SCENE).map(|f| &catalog::row(f).ctl)
        else {
            return;
        };
        let scale = self.host.scale();
        let size = TILE.map(|v| (v as f32 * scale).round() as u32);
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = glass_sys::preview::wake();
        self.stills = Some(rx);
        let _ = std::thread::Builder::new()
            .name("scene-stills".into())
            .spawn(move || {
                for (i, (_, scene)) in scenes.iter().enumerate() {
                    let bgra = desktop_extras::wall_still(scene, size);
                    if tx.send((i, preview::still(bgra, size, scale))).is_err() {
                        return;
                    }
                    wake();
                }
            });
    }
    /// Shows the white names only where the pill is, wherever its spring has it.
    fn ride_clip(&self) -> Result<()> {
        if self.host.layer(RIDE).is_err() {
            return Ok(());
        }
        self.host.seed(RIDE, 1., 1.)?;
        Ok(self.host.clip_to_layer(RIDE, SEL)?)
    }
    /// The Appearance preview's cards lift apart from one stack; nothing without them. Simple
    /// motion (battery) and Reduce motion only fade them in where they are.
    fn part_glass(&self) -> Result<()> {
        if self.host.layer(preview::LAYER).is_err() {
            return Ok(());
        }
        let m = self.motion(Preset::Default, "glass_layers");
        for i in 0..3 {
            self.host
                .transition(preview::LAYER + i, preview::lift(i, m), false, m)?;
        }
        Ok(())
    }
    /// Close: 150 ms leave to 0.96, the words before the glass, with the queue pumped until the compositor reports it done, then hide.
    fn close(&mut self) -> Result<()> {
        // Closed in the middle of a drag: the value every surface shows is the one kept.
        self.commit()?;
        if self.host.visible() {
            let m = self.motion(Preset::Snappy, "settings_page");
            let done = self.host.batched(|h| h.leave(ROOT, CLOSE_FX, m))?;
            while !done.finished() {
                while self.input.poll(&mut self.host, &[])?.is_some() {}
                Input::wait(&self.host, done.left())?;
            }
        }
        chrome::hide(self.host.hwnd());
        Ok(())
    }
    /// Hover: tint in 100 ms, out 200 ms (`Curve::Out`); no rebuild.
    fn hover(&mut self, next: Option<usize>) -> Result<()> {
        if next == self.view.hover {
            return Ok(());
        }
        let old = std::mem::replace(&mut self.view.hover, next);
        let m = self.motion(Preset::Snappy, "buttons");
        for (id, ms) in [(old, 200.), (next, 100.)] {
            if let Some(id) = id
                && let Some(fill) = hover_fill(&self.theme, &self.view, id)
            {
                // Background and glyph have their own layers. Leave the text,
                // keyboard focus ring and sidebar hit geometry stationary.
                if (side_id(0)..side_id(catalog::pages().len())).contains(&id) {
                    for layer in [id + 1, id + 2] {
                        self.host.icon_depth(layer, next == Some(id), m)?;
                    }
                }
                // The control may be gone since the last rebuild (Clear after a search).
                let _ = self.host.tint_to(id, fill, ms, Curve::Out, m);
            }
        }
        Ok(())
    }
    // The miniature Dock has independent composition layers. Pointer moves never
    // render the wallpaper again or edit any setting.
    fn preview_hover(&mut self) -> Result<()> {
        let [x, y] = self.input.position();
        let next = if self.view.hover.is_some()
            && self.view.hover == self.frame.link
            && self.store.on("magnify", true)
            && !self.store.on("reduce_motion", false)
        {
            let x = x - (M + CX) as f32;
            let y = y - (M + TOP) as f32;
            self.frame.tiles.iter().position(|&[l, t, w, h]| {
                x >= l as f32 && y >= t as f32 && x < (l + w) as f32 && y < (t + h) as f32
            })
        } else {
            None
        };
        if next != self.view.magnified {
            let m = self.motion(Preset::Snappy, "dock_magnify");
            for i in 0..self.frame.tiles.len() {
                let depth = |slot: Option<usize>| match slot.map(|j| j.abs_diff(i)) {
                    Some(0) => 1.23,
                    Some(1) => 1.07,
                    _ => 1.,
                };
                if depth(next) != depth(self.view.magnified) {
                    self.host
                        .press(preview::TILE + i, depth(next) > 1., depth(next), m)?;
                }
            }
            self.view.magnified = next;
        }
        Ok(())
    }
    /// The page row under the pointer (the page is one region): its fill tints in 100 ms, out 200 ms.
    fn row_hover(&mut self) -> Result<()> {
        self.preview_hover()?;
        let hit = self.pointer()?.1.map(|h| h.id);
        self.control_hover(hit)?;
        let at = page_point(
            self.input.position(),
            self.scroll.position()? / self.host.scale(),
            self.frame.view,
            self.frame.top,
        );
        let next = at.and_then(|p| row_at(&self.frame.rows, p[1]));
        if next == self.row {
            return Ok(());
        }
        let m = self.motion(Preset::Snappy, "buttons");
        for (id, fill, ms) in [(self.row, 0, 200.), (next, row_fill(&self.theme), 100.)] {
            if let Some(id) = id {
                let _ = self.host.tint_to(id, fill, ms, Curve::Out, m);
            }
        }
        self.row = next;
        Ok(())
    }
    /// The button or segment under the pointer lights the way a row does.
    fn control_hover(&mut self, hit: Option<usize>) -> Result<()> {
        let next = hit.and_then(|id| self.frame.tints.iter().find(|t| t.0 == id).copied());
        if next.map(|t| t.1) == self.over.map(|o| o.0) {
            return Ok(());
        }
        let m = self.motion(Preset::Snappy, "buttons");
        if let Some((layer, rest)) = self.over.take() {
            let _ = self.host.tint_to(layer, rest, 200., Curve::Out, m);
        }
        if let Some((_, layer, rest, hover)) = next {
            let _ = self.host.tint_to(layer, hover, 100., Curve::Out, m);
            self.over = Some((layer, rest));
        }
        Ok(())
    }
    /// Spring a keyboard press back once Enter and Space are up (or now, on `cancel`).
    fn key_up(&mut self, cancel: bool) -> Result<()> {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_RETURN, VK_SPACE};
        // SAFETY: reads this thread's key state only.
        let up = || unsafe {
            GetKeyState(VK_RETURN.0 as i32) >= 0 && GetKeyState(VK_SPACE.0 as i32) >= 0
        };
        if self.keyed.is_some() && (cancel || up()) {
            let h = self.keyed.take();
            self.press(h, false)?;
        }
        Ok(())
    }
    /// Every control presses on the press spring while held (owner: spring press).
    fn press(&mut self, h: Option<Hit>, down: bool) -> Result<()> {
        let Some(h) = h else {
            return Ok(());
        };
        let (id, depth) = press_target(h);
        if depth == 1. {
            return Ok(());
        }
        let m = self.motion(Preset::Press, "buttons");
        // A control rebuilt away while held (a search cleared, say) has nothing to spring back.
        let _ = self.host.press(id, down, depth, m);
        Ok(())
    }
    fn motion(&self, preset: Preset, id: &str) -> Motion {
        Motion::resolve(
            preset,
            id,
            |k| self.store.get(k),
            self.windows,
            self.battery,
            false,
        )
    }
    fn request_admin(&mut self, key: &str) {
        if self.live && self.admin.is_none() {
            self.store.show(
                "admin_status",
                if key == "admin_probe" {
                    "Checking…"
                } else {
                    "Waiting for confirmation…"
                }
                .into(),
            );
            self.admin = Some(facts::admin_task(key));
        }
    }
    /// Draws the window; a page that cannot be built becomes a message saying so.
    fn rebuild(&mut self, motion: Option<Motion>) -> Result<()> {
        match self.draw(motion) {
            Err(e) if !self.view.broken => {
                if self.live {
                    log_page_error(&*e);
                }
                self.view.broken = true;
                self.draw(motion)
            }
            drawn => drawn,
        }
    }
    fn draw(&mut self, motion: Option<Motion>) -> Result<()> {
        if self.live {
            sync_material(&self.store);
        }
        self.glass = glass_sys::tint::generation();
        let theme = self.look();
        let turned = std::mem::replace(&mut self.theme, theme).light != theme.light;
        self.view.percent = (self.host.scale() * 100.).round() as u32;
        self.view.work_h = work_h(self.host.scale());
        self.warned = self.store.failed.load(Ordering::Relaxed);
        // The new tree starts with clear row fills and resting buttons.
        self.row = None;
        self.over = None;
        let mut f = frame(self.ui, self.theme, &self.store, &self.view, self.warned)?;
        let tree = std::mem::replace(&mut f.tree, Node::leaf(1, 1, Paint::Empty)?);
        let parted = self.host.layer(preview::LAYER).is_ok();
        match motion {
            // Dark to light under open eyes: ink and glass crossfade.
            None if turned && self.host.visible() => {
                let m = self.motion(Preset::Snappy, "settings_page");
                self.host.retone(tree, m).call("settings.tone")?
            }
            Some(m) => self.host.animate_tree(tree, m).call("settings.animate")?,
            None => drop(self.host.set_tree(tree).call("settings.tree")?),
        }
        // Only when the cards are new: a changed setting never lifts them again.
        if !parted {
            self.part_glass()?;
        }
        let (regions, targets) = f.regions();
        self.host.regions(&regions).call("settings.regions")?;
        self.targets = targets;
        let rescaled = self.host.scale() != self.scale;
        self.scale = self.host.scale();
        let [list, rows] = self.view.list();
        let relisted = self.list != list;
        if relisted {
            // Another list: its own scroll, from its top. The old one keeps the old scroll.
            self.scroll = Scroll::attach(&self.host, list, rows)?;
            self.list = list;
            if let Some(m) = motion.filter(|m| !m.fade || m.instant) {
                self.enter_list(&f, m)?;
            }
        } else if rescaled || (f.height, f.view) != (self.frame.height, self.frame.view) {
            let at = self.scroll.position()?;
            self.scroll.resize(&self.host, list, rows)?;
            self.scroll.drag_to(at)?;
        }
        self.soft_edge();
        if let Some(m) = motion.filter(|m| m.fade && !m.instant) {
            self.enter_faded(&f, relisted, m)?;
        }
        self.frame = f;
        if self.view.riding.is_some() {
            self.ride_clip()?;
        }
        // A fill whose colour is the last build's is left alone there, but a drag may have
        // tinted it since.
        if motion.is_none() && !turned {
            self.tint_glass();
        }
        Ok(())
    }
    /// Keeps the soft edges on the list that shows, made again only when it changed. After the
    /// scroll: attaching that sets the list's plain clip.
    fn soft_edge(&mut self) {
        let [list, rows] = self.view.list();
        if !(self.fade.as_ref()).is_some_and(|f| f.fits(&self.host, list, rows)) {
            // The old one goes first: dropping it gives its list the clip back.
            self.fade = None;
            self.fade = Fade::attach(&self.host, list, rows, 16.).ok();
        }
    }
    /// The glass drop and the words under it, when `h` picks another segment than the one shown.
    fn drop_for(&self, h: Hit) -> Option<[usize; 2]> {
        let Action::Set(key, value) = h.action else {
            return None;
        };
        let speeds: &'static [_] = &catalog::SPEEDS;
        let (options, def) = catalog::pages()
            .iter()
            .flat_map(|p| p.sections)
            .flat_map(|s| s.rows)
            .find_map(|r| match r.ctl {
                // Those two are a list and picture tiles.
                _ if matches!(r.key, "keep_awake" | catalog::SCENE) => None,
                catalog::Ctl::Choice(options, def) if r.key == key => Some((options, def)),
                catalog::Ctl::Anim(speed) if speed == key => Some((speeds, "1")),
                _ => None,
            })?;
        let at = |value: &str| options.iter().position(|o| o.1 == value);
        let shown = (self.view.island_preview)
            .filter(|_| key == "bar_island_look")
            .or_else(|| self.store.get(key));
        let was = shown.and_then(at).or_else(|| at(def)).unwrap_or(0);
        let i = at(value)?;
        // view.rs: the drop comes first, then the words, 12 before their segments.
        (i != was).then(|| [h.id - 13 - i, h.id - 12])
    }
    /// The drop lifts while it glides to the new pick, and the words under it grow for a moment.
    fn hop(&self, drop: Option<[usize; 2]>) -> Result<()> {
        if let Some([pill, word]) = drop {
            let lift = self.motion(Preset::Snappy, "switches");
            self.host.swell(pill, [1.12, 1.18], lift)?;
            let grow = self.motion(Preset::Press, "switches");
            self.host.swell(word, [1.06, 1.06], grow)?;
        }
        Ok(())
    }
    /// A page's rows come in one after the other, once what stood in their place is gone.
    fn enter_list(&self, f: &Frame, m: Motion) -> Result<()> {
        // A smaller picture: the rows and the link stand where the old, larger one still fades.
        let gone = preview::GO.delay + preview::GO.ms * 0.75;
        let wait = if f.top < self.frame.top { gone } else { 0. };
        if let Some(link) = f.link.filter(|_| wait > 0.) {
            let held = self.host.held(link);
            let come = Appear {
                delay: (wait - held).max(0.),
                ..LINK_IN
            };
            // Its default entrance has begun: carried on from there it stood at full strength.
            self.host.seed(link, 1., 0.)?;
            self.host.transition(link, come, false, m)?;
        }
        if self.view.slide != 0. {
            let wait = wait.max(self.host.held(self.list));
            for &(id, y) in &f.list {
                let come = row_in(y, self.view.slide, wait);
                self.host.transition(id, come, false, m)?;
            }
        }
        Ok(())
    }
    /// Reduce motion: the page that comes, or the link's other words, fade in once the old ones
    /// have faded out. The engine drops every delay there, so both stood over each other.
    fn enter_faded(&self, f: &Frame, relisted: bool, m: Motion) -> Result<()> {
        let turned = relisted || f.parts[0] != self.frame.parts[0];
        let page = (f.parts.iter().copied())
            .filter(|id| !self.frame.parts.contains(id))
            .chain(relisted.then_some(self.list))
            .filter(|_| turned);
        // Words of a new link come with it.
        let hint = (f.hint).filter(|_| f.link == self.frame.link && f.hint != self.frame.hint);
        // A plain fade with nothing moving, but one that may wait.
        let m = Motion { fade: false, ..m };
        for id in page.chain(hint) {
            let come = Appear {
                ms: FADE,
                delay: (FADE - self.host.held(id)).max(0.),
                scale: 1.,
                ..Appear::ENTER
            };
            // Its default entrance has begun: carried on from there it stood at full strength.
            self.host.seed(id, 1., 0.)?;
            self.host.transition(id, come, false, m)?;
        }
        Ok(())
    }
    /// Another list in the page's place, from its top.
    fn relist(&mut self) -> Result<()> {
        if self.scroll.position()? > 0. {
            self.view.turn += 1;
        }
        self.rebuild(Some(self.motion(Preset::Snappy, "settings_page")))?;
        self.scroll.drag_to(0.).call("settings.scroll")?;
        Ok(())
    }
    /// The panel, its cards and the glass preview's plates at the value now, in place.
    fn tint_glass(&self) {
        let t = &self.theme;
        let plate = preview::plate_now(&view::scene(*t, &self.store, &self.view), &self.store);
        let cards = self.frame.cards.iter().map(|&id| (id, t.card));
        for (id, fill) in cards
            .chain([(SIDE, t.side), (PANEL, t.tint)])
            .chain(preview::PLATES.map(|id| (id, plate)))
        {
            let _ = self.host.tint_to(id, fill, 0., Curve::Out, instant());
        }
    }
    /// The theme now: a live window takes the process's glass value, which a drag here or in
    /// Control Center moves before the file does.
    fn look(&self) -> Theme {
        if self.live {
            let liquid = glass_sys::tint::liquid();
            Theme::at(&self.store, self.tone, self.wall, liquid)
        } else {
            let liquid = Theme::saved_liquid(&self.store);
            Theme::at(&self.store, self.tone, self.wall, liquid)
        }
    }
    /// The glass value moved, here or in another Glass process: the panel, its cards and the
    /// slider on the page follow in place, without a rebuild, and so does the preview.
    fn relight(&mut self) -> Result<()> {
        self.glass = glass_sys::tint::generation();
        self.theme = self.look();
        self.tint_glass();
        let level = preview::level_key(view::scene(self.theme, &self.store, &self.view).light);
        if self.host.layer(level).is_ok() {
            let scene = view::scene(self.theme, &self.store, &self.view);
            let line = preview::level(self.ui, &scene, &self.store)?;
            self.host.replace(level, line)?;
        }
        let slider = |h: &&Hit| matches!(h.action, Action::Slider(LIQUID, ..));
        if self.view.slider.is_none()
            && let Some(&h) = self.frame.hits.iter().find(slider)
        {
            self.track(h, self.theme.liquid.into(), true)?;
            self.knob = None;
        }
        Ok(())
    }
    /// Pointer in panel DIP; the page is resolved through the live scroll offset.
    fn pointer(&self) -> Result<([f32; 2], Option<Hit>)> {
        let [x, y] = self.input.position();
        let scroll = self.scroll.position()? / self.host.scale();
        Ok(
            match page_point([x, y], scroll, self.frame.view, self.frame.top) {
                Some(p) => (p, self.frame.at(p[0], p[1], true)),
                None => {
                    let p = [x - M as f32, y - M as f32];
                    (p, self.frame.at(p[0], p[1], false))
                }
            },
        )
    }
    /// Bring a page band into view; `from` overrides the current offset (DIP).
    fn scroll_to(&mut self, top: u32, bottom: u32, from: Option<f32>) -> Result<()> {
        let s = self.host.scale();
        let at = match from {
            Some(at) => at,
            None => self.scroll.position()? / s,
        };
        let view = self.frame.view as f32;
        let goal = if (top as f32) < at + 8. {
            top as f32 - 16.
        } else if bottom as f32 > at + view - 8. {
            bottom as f32 - view + 16.
        } else {
            return Ok(());
        };
        self.scroll
            .scroll_by((goal - at) * s, self.motion(Preset::Default, "scroll"))?;
        Ok(())
    }
    fn slide(&mut self, h: Hit, x: f32) -> Result<()> {
        let (Some(value), Action::Slider(key, ..)) = (h.level(x), h.action) else {
            return Ok(());
        };
        let before = self.view.slider.replace((h.id, value, key));
        if key == LIQUID {
            // Written when the drag ends (`commit`).
            if self.live {
                send(value as u8);
            }
        } else if self.store.get(key) != Some(value.to_string().as_str()) {
            self.store.set(key, &value.to_string());
        }
        self.track(h, value, before != Some((h.id, value, key)))
    }
    /// Puts a slider's fill, knob and (when `label`) number at `value`.
    fn track(&mut self, h: Hit, value: u32, label: bool) -> Result<()> {
        let Action::Slider(key, min, max) = h.action else {
            return Ok(());
        };
        let f = (value - min) as f32 / (max - min) as f32;
        // Follow the finger on the compositor: no relayout or text while dragging.
        self.host.fill_track(h.id + 2, (10. + f * 180.) / 200.)?;
        if self.knob.is_none() {
            self.knob = Some(self.host.anchored(h.id + 3, [0.5, 0.5])?);
        }
        let s = self.host.scale();
        if let Some(k) = &mut self.knob {
            k.target(
                [
                    (h.r[0] as f32 + (f * 180.).round()) * s,
                    (h.r[1] + 2) as f32 * s,
                ],
                [1., 1.],
                instant(),
            )?;
        }
        if label {
            let label = slider_value(self.ui, value, unit(key), self.theme.muted)?;
            if self.host.replace(h.id + 4, label).is_err() {
                // One more digit widens the label: relayout once, then follow again.
                self.rebuild(None)?;
                self.knob = None;
            }
        }
        Ok(())
    }
    /// Saves a value; the glass one reaches every open Glass surface first.
    fn keep(&mut self, key: &str, value: &str) {
        let glass = value.parse().ok().filter(|_| self.live && key == LIQUID);
        if let Some(g) = glass {
            send(g);
            glass_sys::tint::writing(g);
        }
        self.store.set(key, value);
    }
    fn commit(&mut self) -> Result<()> {
        if let Some((_, value, key)) = self.view.slider.take() {
            self.knob = None;
            if key == LIQUID {
                self.keep(LIQUID, &value.to_string());
            }
            self.view.awake_open = false;
            self.rebuild(None)?;
        }
        Ok(())
    }
    /// Another part wrote the settings. Spotlight asks for a page by writing its name, and a new
    /// `settings_page_ask` so that the page already stored can be asked for too.
    fn reread(&mut self) -> Result<()> {
        let ask =
            |s: &Store| ["settings_page", "settings_page_ask"].map(|k| s.get(k).map(str::to_owned));
        let shown = ask(&self.store);
        if !self.store.reload() {
            return Ok(());
        }
        let asked = self
            .store
            .get("settings_page")
            .filter(|_| ask(&self.store) != shown)
            .and_then(|n| catalog::pages().iter().position(|p| p.name == n));
        match asked {
            Some(page) => {
                self.finish(false)?;
                self.return_query = None;
                self.view.query.clear();
                self.view.field = false;
                self.view.setup = None;
                match self.take_row_ask() {
                    Some(row) => self.show_row(row),
                    None => self.page(page, self.motion(Preset::Snappy, "settings_page")),
                }
            }
            None => self.rebuild(None),
        }
    }
    fn page(&mut self, page: usize, motion: Motion) -> Result<()> {
        self.view.awake_open = false;
        self.view.release_result = None;
        self.view.note = None;
        self.view.armed = None;
        let old = self.view.page;
        self.view.page = page;
        self.view.compare = false;
        // A look picked but not applied must not look saved on the way back.
        self.view.island_preview = None;
        if catalog::pages()[page].name == "About" && self.store.get("admin_status").is_none() {
            self.request_admin("admin_probe");
        }
        self.view.focus = None;
        self.view.broken = false;
        // Old rows leave (100 ms, 8 px); new rows slide 16 px in with a 30 ms stagger.
        self.view.turn += 1;
        self.view.slide = if page >= old { 1. } else { -1. };
        // Clicked again on the way: the pill turns round from where it is.
        let (first, last) = self.view.riding.unwrap_or((old, old));
        self.view.riding = (page != old && !motion.instant && !motion.fade)
            .then(|| (first.min(old).min(page), last.max(old).max(page)));
        // One period of the critically damped spring: 1% of the way is left.
        let travel = Duration::from_secs_f32(motion.preset.params().0 / motion.speed);
        self.ride = self.view.riding.map(|_| Instant::now() + travel);
        let built = self.rebuild(Some(motion));
        self.view.slide = 0.;
        built?;
        // Remembered only once shown: the next opening starts here.
        if !self.view.broken {
            self.store.set("settings_page", catalog::pages()[page].name);
        }
        Ok(())
    }
    /// Ends a field edit: saved, or dropped (Esc). A secret's draft is wiped either way.
    fn finish(&mut self, save: bool) -> Result<()> {
        let implicit_empty = self.view.edit.as_ref().is_some_and(|(_, row, draft)| {
            matches!(row.ctl, catalog::Ctl::Secret) && draft.trim().is_empty()
                // The city goes to the weather service only on the owner's Enter.
                || row.key == "weather_search"
        });
        let left = std::mem::take(&mut self.left);
        self.submit(save && !implicit_empty && !left)
    }
    fn submit(&mut self, save: bool) -> Result<()> {
        let Some((id, row, draft)) = self.view.edit.take() else {
            return Ok(());
        };
        if row.key == "weather_search" {
            let city = draft.trim();
            if save && !city.is_empty() {
                self.view.note = Some((row.key, LOOKING));
                if self.live {
                    let city = Some(city.to_owned());
                    let wake = glass_sys::preview::wake();
                    self.weather = Some(glass_sys::widget_data::lookup_city(city, wake));
                }
            }
            return self.rebuild(Some(self.motion(Preset::Snappy, "buttons")));
        }
        // Only an explicit Enter may submit an empty secret (clear credential), and removing a
        // saved one takes a second. A blank calendar link changes nothing.
        let asked = self.view.armed == Some(row.key);
        self.disarm();
        if save
            && !asked
            && matches!(row.ctl, catalog::Ctl::Secret)
            && row.key != facts::CALENDAR
            && draft.trim().is_empty()
            && extra::secret_saved(row.key)
        {
            self.view.armed = Some(row.key);
            self.view.note = Some((row.key, "Press Enter again to remove the saved key"));
            self.view.edit = Some((id, row, draft));
            return self.rebuild(None);
        }
        let preview_key = !self.live && row.key == glass_sys::spotify::auth::CLIENT_TARGET;
        self.view.edit_failed =
            save && !preview_key && !extra::commit(&mut self.store, row, &draft);
        if self.view.edit_failed {
            self.view.focus = Some(id);
            self.view.edit = Some((id, row, draft));
            return self.rebuild(None);
        }
        facts::fill(&mut self.store, self.live);
        draft.into_bytes().fill(0);
        self.rebuild(Some(self.motion(Preset::Snappy, "buttons")))
    }
    /// Takes back an unanswered "sure?".
    fn disarm(&mut self) {
        if let Some(key) = self.view.armed.take()
            && self.view.note.is_some_and(|note| note.0 == key)
        {
            self.view.note = None;
        }
    }
    /// What a blank press or Esc takes back: the open Keep awake list, or an unanswered "sure?".
    fn dismiss(&mut self) -> Result<bool> {
        if !std::mem::take(&mut self.view.awake_open) {
            if self.view.armed.is_none() {
                return Ok(false);
            }
            self.disarm();
        }
        self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
        Ok(true)
    }
    /// Ends an edit because something else was picked. False: the value was refused, stay. A
    /// second refusal drops the draft, so one bad value can't swallow every click.
    fn leave(&mut self, save: bool) -> Result<bool> {
        let failed_before = self.view.edit_failed;
        self.finish(save)?;
        if self.view.edit_failed {
            if !failed_before {
                return Ok(false);
            }
            self.finish(false)?;
        }
        Ok(true)
    }
    /// What the native box held when typing ended.
    fn box_ended(&mut self, typed: String, end: TypeEnd) -> Result<()> {
        if end == TypeEnd::Escape {
            typed.into_bytes().fill(0);
            return self.finish(false);
        }
        let Some((_, row, draft)) = self.view.edit.as_mut() else {
            return Ok(());
        };
        let typed = if typed != *draft && typed.chars().count() > FIELD_LIMIT {
            typed.chars().take(FIELD_LIMIT).collect()
        } else {
            typed
        };
        let secret = matches!(row.ctl, catalog::Ctl::Secret);
        let old = std::mem::replace(draft, typed);
        if secret {
            old.into_bytes().fill(0);
        }
        // Left is also a scroll or a moved window, which keep the window in front.
        // shortcut: only seen while the box is open; after a scroll or a click on blank space
        // switching apps goes unnoticed, so watch window activation if that ever matters.
        self.left = end == TypeEnd::Left && !chrome::in_front(self.host.hwnd());
        match end {
            TypeEnd::Enter => self.submit(true)?,
            TypeEnd::Tab => self.finish(true)?,
            // Nothing is saved here. A click elsewhere reaches `act`, which commits as before.
            _ => return self.rebuild(None),
        }
        if self.view.edit_failed || self.view.armed.is_some() {
            self.open_box = true;
        } else if end == TypeEnd::Tab {
            // The key the box took, for the window: on to the next control, back with Shift.
            chrome::tab(self.host.hwnd());
        }
        Ok(())
    }
    /// Want the box over the field `id`, scrolled into view.
    fn ask_box(&mut self, id: usize) -> Result<()> {
        self.open_box = true;
        self.left = false;
        if let Some(h) = self.frame.find(id).filter(|h| h.scroll) {
            self.scroll_to(h.r[1], h.r[1] + h.r[3], None)?;
        }
        Ok(())
    }
    /// The native box over the edited field until typing ends. Only in the front window, so a
    /// failed save can't loop and nothing takes focus from a game.
    fn type_box(&mut self) -> Result<()> {
        self.open_box = false;
        // A key that opened the field let go while the box has the keyboard.
        self.key_up(true)?;
        let Some((id, row, draft)) = &self.view.edit else {
            return Ok(());
        };
        let (row, mut draft) = (*row, draft.clone());
        let Some(h) = self.frame.find(*id) else {
            return Ok(());
        };
        if !self.host.visible()
            || !chrome::in_front(self.host.hwnd())
            || glass_sys::desktop::game_holds_screen()
        {
            return Ok(());
        }
        let [mut x, mut y] = [h.r[0] as f32 + M as f32, h.r[1] as f32 + M as f32];
        if h.scroll {
            x += CX as f32;
            y += self.frame.top as f32 - self.scroll.position()? / self.host.scale();
        }
        // `type_in` insets its box 12 DIP; drawn text sits at 10. A list types on its first line.
        let rect = [x as i32 - 2, y.round() as i32, h.r[2] as i32 + 4, 28];
        self.view.typing = true;
        self.rebuild(None)?;
        let list = matches!(row.ctl, catalog::Ctl::List(_));
        let typed = glass_ui::type_in(
            &mut self.host,
            rect,
            row.title,
            &draft,
            matches!(row.ctl, catalog::Ctl::Secret),
            self.theme.box_fill(),
            self.theme.ink,
            &glass_ui::Typing {
                limit: FIELD_LIMIT as u32,
                paste_join: Some(if list { "; " } else { "" }),
                anchored: true,
                stop: Some(&chrome::close_pending),
            },
        );
        self.view.typing = false;
        if matches!(row.ctl, catalog::Ctl::Secret) {
            std::mem::take(&mut draft).into_bytes().fill(0);
        }
        let (typed, end) = typed?;
        self.box_ended(typed, end)
    }
    /// A path from the system picker, for the field its Browse button belongs to.
    fn picked(&mut self, button: &'static str, path: &str) -> Result<()> {
        let row = catalog::pages()
            .iter()
            .flat_map(|p| p.sections)
            .flat_map(|s| s.rows)
            .find(|r| button.strip_suffix("_browse") == Some(r.key))
            .ok_or("no field for this Browse button")?;
        // The typed field's own check: a script the bar can't run is refused.
        let ok = extra::commit(&mut self.store, row, path);
        if ok && row.key == "lyrics_script" {
            self.store.set("lyrics_off_script", "0");
        }
        self.view.note = (!ok).then_some((button, "That file can\u{2019}t be used"));
        self.rebuild(Some(self.motion(Preset::Snappy, "buttons")))
    }
    /// Returns false to close the window.
    fn act(&mut self, h: Hit) -> Result<bool> {
        // Anything else clicked ends the edit, keeping what was typed; Close drops it.
        if self.view.edit.as_ref().is_some_and(|e| e.0 != h.id)
            && !self.leave(h.action != Action::Close)?
        {
            return Ok(true);
        }
        // Any other control closes the Keep awake list; its own button and choices do that.
        if self.view.awake_open
            && !matches!(
                h.action,
                Action::Button("awake_menu") | Action::Set("keep_awake", _)
            )
        {
            self.view.awake_open = false;
            self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
        }
        if self
            .view
            .armed
            .is_some_and(|k| h.action != Action::Button(k))
        {
            self.disarm();
        }
        match h.action {
            // The same field again: its box reopens over the draft.
            Action::Edit(_) if self.view.edit.is_some() => self.ask_box(h.id)?,
            Action::Edit(row) => {
                self.view.edit = Some((h.id, row, extra::draft(&self.store, row)));
                self.view.focus = Some(h.id);
                self.rebuild(Some(self.motion(Preset::Snappy, "buttons")))?;
                self.ask_box(h.id)?;
            }
            Action::Close => return Ok(false),
            Action::Page(i) => {
                self.stale = false;
                self.return_query = None;
                let searching = !self.view.query.is_empty();
                self.view.query.clear();
                self.view.field = false;
                let setup = self.view.setup.take().is_some();
                // A click on a page that could not be shown tries it again.
                if i != self.view.page || searching || setup || self.view.broken {
                    self.page(i, self.motion(Preset::Snappy, "settings_page"))?;
                }
            }
            Action::Field => {
                if self.view.query.is_empty()
                    && let Some(q) = self.return_query.take()
                {
                    self.view.query = q;
                    self.stale = true;
                    self.view.field = true;
                    self.relist()?;
                    return Ok(true);
                }
                self.view.field = true;
                self.rebuild(Some(self.motion(Preset::Snappy, "settings_page")))?;
            }
            Action::Clear => {
                self.view.query.clear();
                self.relist()?;
            }
            Action::Set("bar_island_look", value) => {
                let drop = self.drop_for(h);
                let old = self.store.get("bar_island_look").unwrap_or("default");
                self.view.island_preview = (old != value).then_some(value);
                self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
                self.hop(drop)?;
            }
            Action::Button("island_apply") => {
                if let Some(next) = self.view.island_preview.take() {
                    self.view.island_undo = Some(
                        self.store
                            .get("bar_island_look")
                            .unwrap_or("default")
                            .to_owned(),
                    );
                    self.store.set("bar_island_look", next);
                    self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
                }
            }
            Action::Button("island_undo") => {
                if self.view.island_preview.take().is_none()
                    && let Some(old) = self.view.island_undo.take()
                {
                    self.store.set("bar_island_look", &old);
                }
                self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
            }
            // The keyboard's own level, never a saved setting.
            Action::Set("keyboard_light", value) => {
                self.store.show("keyboard_light", value.into());
                self.view.note = None;
                if self.live
                    && let Ok(level) = value.parse()
                {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.keyboard = Some(rx);
                    std::thread::spawn(move || {
                        let ac = glass_sys::status::power().is_ok_and(|p| p.ac == Some(true));
                        let _ = tx.send(glass_sys::quick::set_keyboard_light(level, ac));
                    });
                }
                self.rebuild(Some(self.motion(Preset::Default, "switches")))?;
            }
            // A tile is a wish to see it: the moving wallpaper goes on with it. The ring glides.
            Action::Set(catalog::SCENE, value) => {
                self.store.set(catalog::SCENE, value);
                if !self.store.on("velvet_wallpaper", false) {
                    self.store.set("velvet_wallpaper", "1");
                }
                self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
            }
            Action::Set(key, value) => {
                let drop = self.drop_for(h);
                self.view.awake_open = false;
                self.store.set(key, value);
                // Same-material fills crossfade inside animate_tree; the pill glides by FLIP.
                let id = if key == "glass_colour" {
                    "glass_colour"
                } else {
                    "switches"
                };
                self.rebuild(Some(self.motion(Preset::Default, id)))?;
                self.hop(drop)?;
            }
            Action::Toggle(key, def, check) => {
                let on = !self.store.on(key, def);
                self.store.set(key, if on { "1" } else { "0" });
                if self.live {
                    toggle_sound(key, on);
                }
                if self.live && key == "autostart" {
                    let before = self.autostart.take();
                    self.autostart = Some(apply::autostart(Some(on), before));
                }
                if check {
                    let m = self.motion(Preset::Bouncy, "checkbox");
                    self.rebuild(Some(m))?;
                    self.host.swell(h.id, [1.18, 1.18], m)?;
                    if on {
                        self.host.draw_mark(h.id + 1, m)?;
                    }
                } else {
                    // The knob glides (FLIP) and stretches; the track colour crossfades.
                    self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
                    self.host.swell(
                        h.id + 1,
                        [1.21, 0.94],
                        self.motion(Preset::Bouncy, "switches"),
                    )?;
                }
            }
            Action::Slider(..) => {}
            Action::Button(key) => {
                if self.live
                    && let Some(screen) = extra::companion_screen(key)
                {
                    if !glass_sys::desktop::game_holds_screen()
                        && let Some(exe) = glass_sys::friday_link::installed_companion()
                    {
                        let _ = std::process::Command::new(exe)
                            .args(["--manage", screen])
                            .spawn();
                    }
                    return Ok(true);
                }
                match key {
                    "reset_page" => {
                        if self.view.armed.take().is_some() {
                            self.view.island_preview = None;
                            for (key, value) in view::page_defaults(&self.store, self.view.page) {
                                self.keep(key, &value);
                            }
                        } else {
                            self.view.armed = Some("reset_page");
                        }
                        self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
                        return Ok(true);
                    }
                    // Deletes every link for good: the first click only asks.
                    "calendar_clear" if self.view.armed.take().is_none() => {
                        self.view.armed = Some(key);
                        self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
                        return Ok(true);
                    }
                    // The hook lines of "Ask on the island": the first click shows them, the
                    // second copies them. Glass never writes a helper's own settings.
                    "ai_ask_lines" => {
                        if self.view.armed.take().is_none() {
                            self.view.note = None;
                            self.view.armed = Some(key);
                        } else {
                            let copied = !self.live
                                || glass_sys::app_actions::copy_text(&extra::ask_lines());
                            self.view.note = Some((
                                key,
                                if copied {
                                    "Copied. Restart Claude Code after you add it"
                                } else {
                                    "Not copied. The clipboard is busy, try again"
                                },
                            ));
                        }
                        self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
                        return Ok(true);
                    }
                    // Windows of another part or of Windows itself: never over a game.
                    "open_focus" | "edit_widgets" | "win_notifications" | "lyrics_open"
                    | "show_whats_new" | "sample_banner" | "depth_subject" | "weather_try"
                    | "prompter_edit" | "open_modepicker"
                        if self.live && !glass_sys::desktop::game_holds_screen() =>
                    {
                        let dry = (key == "weather_try").then(|| {
                            let on = self.store.on("window_weather", true);
                            stays_dry(on, glass_sys::status::power().is_ok_and(|p| p.saver))
                        });
                        self.view.note = match dry.flatten() {
                            Some(why) => Some((key, why)),
                            None => (!open_elsewhere(key, &self.store))
                                .then_some((key, "Glass isn\u{2019}t running")),
                        };
                    }
                    "show_setup" => {
                        self.setup(0)?;
                        return Ok(true);
                    }
                    "setup_next" => {
                        self.setup(self.view.setup.map_or(0, |step| step + 1))?;
                        return Ok(true);
                    }
                    // Another process holds the copies: a new time tells it to forget them.
                    "spotlight_clips_clear" => {
                        self.store.set(key, &glass_core::unix_ms().to_string());
                        self.view.note = Some((key, "Cleared"));
                    }
                    "lyrics_folder_browse" | "lyrics_script_browse" => {
                        if self.picker.is_none()
                            && may_browse(
                                self.live,
                                chrome::in_front(self.host.hwnd()),
                                glass_sys::desktop::game_holds_screen(),
                            )
                        {
                            let folder = key == "lyrics_folder_browse";
                            let wake = glass_sys::preview::wake();
                            let rx = chrome::pick(folder, self.host.hwnd(), wake);
                            self.picker = Some((key, rx));
                        }
                        return Ok(true);
                    }
                    "awake_menu" => {
                        self.view.awake_open = !self.view.awake_open;
                        self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
                        return Ok(true);
                    }
                    "velvet_preview" | "velvet_apply" if self.live => {
                        if self.velvet.is_some() {
                            return Ok(true);
                        }
                        let opts = desktop_extras::engine::Options {
                            preview: key == "velvet_preview",
                            motion: if self.store.on("reduce_motion", false) {
                                0
                            } else {
                                self.store
                                    .get("velvet_motion")
                                    .and_then(|v| v.parse().ok())
                                    .unwrap_or(42)
                            },
                            oled: self.store.on("oled_protection", true),
                            policy: self
                                .store
                                .get("velvet_battery")
                                .unwrap_or("gentle")
                                .to_owned(),
                        };
                        let (tx, rx) = std::sync::mpsc::channel();
                        self.view.velvet_result = Some((key, "Opening Wallpaper Engine…"));
                        self.velvet = Some((key, rx));
                        let _ = std::thread::Builder::new()
                            .name("velvet-export".into())
                            .spawn(move || {
                                let _ =
                                    tx.send(desktop_extras::engine::launch(opts, extra::base64));
                            });
                        self.rebuild(None)?;
                        return Ok(true);
                    }
                    "release_panels" if self.live => {
                        let mut sent = false;
                        for id in 0..3 {
                            sent |= glass_sys::preview::ask(&format!("release-parked-{id}"))
                                .unwrap_or(false);
                        }
                        self.view.release_result = Some(if sent {
                            "Release requested for closed panels."
                        } else {
                            "No closed panels waiting."
                        });
                    }
                    "compare_preview" => {
                        self.view.compare = !self.view.compare;
                        self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
                        return Ok(true);
                    }
                    "toggle_preview" => {
                        self.view.collapsed = !self.view.collapsed;
                        self.rebuild(Some(self.motion(Preset::Snappy, "settings_page")))?;
                        return Ok(true);
                    }
                    "admin_audio" | "admin_temp" | "admin_dns" | "admin_probe" => {
                        self.request_admin(key);
                        self.rebuild(None)?;
                        return Ok(true);
                    }
                    "verify_pair" if self.live && self.verification.is_none() => {
                        self.verified = false;
                        self.store.show("about_check", "Checking…".into());
                        self.verification = Some(facts::verify());
                    }
                    "rollback_pair" if self.live && self.verification.is_none() => {
                        let result = if std::mem::take(&mut self.verified) {
                            facts::rollback()
                        } else {
                            "Verify both pairs first"
                        };
                        self.store.show("about_check", result.into());
                    }
                    "retry_write" => self.store.retry(),
                    "cc_layout" => {
                        self.store.set("cc_layout", "");
                        self.view.note = Some(("cc_layout", "Layout reset"));
                    }
                    "open_folder" if self.live => {
                        if let Some(dir) = profile() {
                            let _ = std::process::Command::new("explorer.exe")
                                .arg(Store::dir(&dir))
                                .spawn();
                        }
                    }
                    _ if key.starts_with("prio_") || key.starts_with("lyrics_src_") => {
                        let get = |k: &str| self.store.get(k).map(str::to_owned);
                        if let Some((list, order)) = catalog::moved_up(key, get) {
                            self.store.set(list, &order);
                        }
                        // The rows glide to their new places.
                        self.rebuild(Some(self.motion(Preset::Default, "switches")))?;
                        return Ok(true);
                    }
                    _ if self.live => facts::act(key),
                    _ => {}
                }
                facts::fill(&mut self.store, self.live);
                self.rebuild(None)?;
            }
            Action::Open(f) if f.section == catalog::PAGE => {
                self.return_query = Some(std::mem::take(&mut self.view.query));
                self.view.field = false;
                self.view.setup = None;
                self.page(f.page, self.motion(Preset::Snappy, "settings_page"))?;
            }
            Action::Open(f) => {
                self.return_query = Some(std::mem::take(&mut self.view.query));
                self.show_row(f)?;
            }
        }
        Ok(true)
    }
    /// Keys into a field with no box over it: Enter saves, Backspace, Ctrl+V pastes.
    fn edit_key(&mut self, c: u16) -> Result<bool> {
        let Some((_, row, draft)) = self.view.edit.as_mut() else {
            return Ok(false);
        };
        match (c, char::from_u32(c.into())) {
            (13, _) => return self.submit(true).map(|_| true),
            (8, _) => drop(draft.pop()),
            (22, _) => {
                if let Some(text) = glass_sys::lyrics_paste::read() {
                    let list = matches!(row.ctl, catalog::Ctl::List(_));
                    draft.push_str(&glass_ui::one_line(&text, if list { "; " } else { "" }));
                }
            }
            (_, Some(ch)) if !ch.is_control() => draft.push(ch),
            _ => return Ok(true),
        }
        if draft.chars().count() > FIELD_LIMIT {
            *draft = draft.chars().take(FIELD_LIMIT).collect();
        }
        self.rebuild(None)?;
        Ok(true)
    }
    fn typed(&mut self, c: u16) -> Result<bool> {
        if self.edit_key(c)? {
            return Ok(true);
        }
        if c == 11 || c == 6 {
            return self.act(self.frame.find(FIELD).ok_or("missing search field")?);
        }
        let slider = self
            .view
            .focus
            .and_then(|id| self.frame.find(id))
            .filter(|h| matches!(h.action, Action::Slider(..)));
        match (c, char::from_u32(c.into())) {
            // Space on a focused control (not search) activates it, like Enter.
            (32, _) if self.view.query.is_empty() && self.view.focus != Some(FIELD) => {
                if let Some(h) = self.view.focus.and_then(|id| self.frame.find(id)) {
                    return self.act(h);
                }
                return Ok(true);
            }
            // Backspace edits the old words; they are kept from here on.
            (8, _) => {
                self.stale = false;
                self.view.query.pop();
            }
            (13, _) => {
                if let Some(&f) = catalog::search(&self.view.query).first() {
                    return self.act(Hit {
                        id: 0,
                        r: [0; 4],
                        scroll: false,
                        action: Action::Open(f),
                    });
                }
                return Ok(true);
            }
            (_, Some(ch @ ('+' | '=' | '-'))) if let Some(h) = slider => {
                let Action::Slider(key, min, max) = h.action else {
                    return Ok(true);
                };
                let now: u32 = if key == LIQUID {
                    self.theme.liquid.into()
                } else {
                    self.store
                        .get(key)
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(min)
                };
                let next = if ch == '-' {
                    now.saturating_sub(1)
                } else {
                    now.saturating_add(1)
                }
                .clamp(min, max);
                self.keep(key, &next.to_string());
                self.rebuild(None)?;
                return Ok(true);
            }
            (_, Some(ch)) if !ch.is_control() && self.view.query.chars().count() < 40 => {
                if std::mem::take(&mut self.stale) {
                    self.view.query.clear();
                }
                self.view.query.push(ch)
            }
            _ => return Ok(true),
        }
        self.view.field = true;
        self.view.focus = None;
        self.relist()?;
        Ok(true)
    }
    /// Returns false to close the window.
    fn event(&mut self, e: Event) -> Result<bool> {
        match e {
            Event::Press(id) => {
                self.mouse = true;
                // Hits are the final layout, so a click during a page slide lands where it shows.
                let (_, hit) = self.pointer()?;
                self.pressed = hit;
                self.press(hit, true)?;
                match hit {
                    Some(h) if matches!(h.action, Action::Slider(..)) => {
                        let (p, _) = self.pointer()?;
                        self.slide(h, p[0])?;
                    }
                    None if id == DRAG => {
                        self.window_drag =
                            Some((chrome::origin(self.host.hwnd()), chrome::cursor()))
                    }
                    _ => {}
                }
            }
            Event::Drag(..) => {
                if let Some(h) = self
                    .pressed
                    .filter(|h| matches!(h.action, Action::Slider(..)))
                {
                    let (p, _) = self.pointer()?;
                    self.slide(h, p[0])?;
                } else if let Some(([x, y], [cx, cy])) = self.window_drag {
                    let [nx, ny] = chrome::cursor();
                    self.host.clear_lens();
                    chrome::move_to(self.host.hwnd(), [x + nx - cx, y + ny - cy]);
                }
            }
            Event::Activate(id) | Event::Release(id) => {
                let mouse = std::mem::take(&mut self.mouse);
                self.window_drag = None;
                if !mouse {
                    // Enter while editing saves the field, whatever has focus.
                    if self.view.edit.is_some() {
                        self.submit(true)?;
                        return Ok(true);
                    }
                    // Enter while searching opens the focused result, else the top one.
                    let on_result = self.view.focus == Some(id)
                        && self
                            .frame
                            .find(id)
                            .is_some_and(|h| matches!(h.action, Action::Open(_)));
                    if !self.view.query.trim().is_empty() && !on_result {
                        return self.typed(13);
                    }
                    // Keyboard: Enter on the focused control presses it like a click.
                    if let Some(h) = self.frame.find(id) {
                        self.press(Some(h), true)?;
                        self.keyed = Some(h);
                        return self.act(h);
                    }
                    return Ok(true);
                }
                let Some(p) = self.pressed.take() else {
                    self.dismiss()?;
                    return Ok(true);
                };
                self.press(Some(p), false)?;
                if matches!(p.action, Action::Slider(..)) {
                    return self.commit().map(|_| true);
                }
                if self.pointer()?.1.map(|h| h.id) == Some(p.id) {
                    return self.act(p);
                }
            }
            Event::Cancel => {
                self.mouse = false;
                self.window_drag = None;
                let held = self.pressed.take();
                self.press(held, false)?;
                self.key_up(true)?;
                self.commit()?;
            }
            Event::Wheel(_, d) => {
                let m = self.motion(Preset::Default, "scroll");
                self.scroll
                    .wheel(d as i32, d % 120 != 0, self.host.scale(), m)?;
                self.row_hover()?;
            }
            Event::Hover(h) => {
                self.hover(h)?;
                self.row_hover()?;
                // Off the panel: the last position would keep a button lit.
                if h.is_none() {
                    self.control_hover(None)?;
                }
            }
            Event::Move(_) => self.row_hover()?,
            Event::Character(c) => return self.typed(c),
            Event::Focus(id) if id == CONTENT || id == DRAG => chrome::tab(self.host.hwnd()),
            Event::Focus(id) => {
                if self.view.edit.as_ref().is_some_and(|e| e.0 != id) && !self.leave(true)? {
                    return Ok(true);
                }
                self.view.focus = Some(id);
                if let Some(h) = self.frame.find(id).filter(|h| h.scroll) {
                    self.scroll_to(h.r[1], h.r[1] + h.r[3], None)?;
                }
                self.rebuild(Some(self.motion(Preset::Snappy, "buttons")))?;
            }
            Event::Close => {
                // Esc while editing drops the draft and keeps the window.
                if self.host.visible() && self.view.edit.is_some() {
                    self.finish(false)?;
                    return Ok(true);
                }
                // Esc closes the list or the question first; X and WM_CLOSE still close.
                if self.host.visible() && self.dismiss()? {
                    return Ok(true);
                }
                if self.host.visible()
                    && self.view.query.is_empty()
                    && let Some(q) = self.return_query.take()
                {
                    self.view.query = q;
                    self.view.field = true;
                    self.view.flash = None;
                    self.flash_until = None;
                    self.relist()?;
                    return Ok(true);
                }
                if !self.host.visible() || self.view.query.is_empty() {
                    return Ok(false);
                }
                self.view.query.clear();
                self.rebuild(Some(self.motion(Preset::Snappy, "settings_page")))?;
            }
            _ => {}
        }
        Ok(true)
    }
    /// Timers: the search-jump highlight fades after a moment; save failures show.
    fn tick(&mut self) -> Result<Duration> {
        // The queue is empty, so the bare window has been handed to the compositor.
        if self.view.plate {
            self.view.plate = false;
            self.rebuild(Some(self.motion(Preset::Snappy, "settings_page")))?;
            return Ok(Duration::ZERO);
        }
        if self.view.bare {
            self.furnish()?;
            return Ok(Duration::ZERO);
        }
        if self.take_facts() {
            self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
        }
        // A Windows confirmation can remain open indefinitely. Poll both background
        // jobs without holding back save warnings or keyboard search feedback.
        let mut wait = match self.early {
            Some(_) => Duration::from_millis(30),
            None => Duration::from_secs(2),
        };
        // The shell marks a refused shortcut with a named event (glass keys.rs).
        if self.live && catalog::pages()[self.view.page].name == "Keyboard Shortcuts" {
            let taken = view::TOLD.map(|(_, name, _)| {
                glass_sys::preview::ask(&format!("key-taken-{name}")).unwrap_or(false)
            });
            if taken != self.view.keys_taken {
                self.view.keys_taken = taken;
                self.rebuild(None)?;
            }
        }
        if let Some(rx) = &self.admin {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => wait = Duration::from_millis(100),
                result => {
                    self.admin = None;
                    self.store.show(
                        "admin_status",
                        result.unwrap_or_else(|_| "No response from helper".into()),
                    );
                    self.rebuild(None)?;
                }
            }
        }
        if let Some((button, rx)) = &self.picker {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    wait = wait.min(Duration::from_millis(100))
                }
                result => {
                    let button = *button;
                    self.picker = None;
                    if let Ok(Some(path)) = result {
                        self.picked(button, &path)?;
                    }
                }
            }
        }
        if let Some(rx) = &self.weather {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    wait = wait.min(Duration::from_millis(100))
                }
                result => {
                    self.weather = None;
                    self.view.note = None;
                    match result.ok().flatten() {
                        Some(city) => {
                            self.store.set("weather_city", &city.name);
                            self.store.set("weather_lat", &city.lat);
                            self.store.set("weather_lon", &city.lon);
                        }
                        None => {
                            self.view.note = Some((
                                "weather_search",
                                "Not found. Check the name or your connection.",
                            ))
                        }
                    }
                    self.rebuild(None)?;
                }
            }
        }
        if let Some(rx) = &self.keyboard {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    wait = wait.min(Duration::from_millis(100))
                }
                result => {
                    self.keyboard = None;
                    if !result.unwrap_or(false) {
                        glass_sys::sounds::play(glass_sys::sounds::Sound::Error);
                        self.view.note = Some(("keyboard_light", "Not changed. Try again."));
                        facts::fill(&mut self.store, self.live);
                        self.rebuild(None)?;
                    }
                }
            }
        }
        if let Some((key, rx)) = &self.velvet {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    wait = wait.min(Duration::from_millis(100))
                }
                result => {
                    let result = result.unwrap_or(Err("Unable to open Velvet."));
                    if *key == "velvet_apply"
                        && result.is_ok()
                        && self.store.on("velvet_wallpaper", false)
                    {
                        self.store.set("velvet_wallpaper", "0");
                    }
                    self.view.velvet_result = Some((*key, result.unwrap_or_else(|e| e)));
                    self.velvet = None;
                    self.rebuild(None)?;
                }
            }
        }
        if let Some(rx) = &self.verification {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    wait = wait.min(Duration::from_millis(125))
                }
                result => {
                    self.verification = None;
                    self.verified = result.unwrap_or(false);
                    self.store.show(
                        "about_check",
                        if self.verified {
                            "Both pairs verified"
                        } else {
                            "Could not verify"
                        }
                        .into(),
                    );
                    self.rebuild(None)?;
                }
            }
        }
        if let Some(rx) = &self.autostart {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    wait = wait.min(Duration::from_millis(100))
                }
                // No answer (unreadable task): the switch stays as it is.
                result => {
                    self.autostart = None;
                    if let Ok(on) = result
                        && on != self.store.on("autostart", true)
                    {
                        self.store.set("autostart", if on { "1" } else { "0" });
                        self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
                    }
                }
            }
        }
        if let Some(t) = self.ride {
            match t.checked_duration_since(Instant::now()) {
                Some(left) => wait = wait.min(left),
                None => {
                    self.ride = None;
                    self.view.riding = None;
                    let id = side_id(self.view.page) + 3;
                    let name = catalog::pages()[self.view.page].name;
                    let label = self
                        .ui
                        .label(name, 13., 600, ROW_W - 48, false, 0xffffffff)?;
                    // A search typed meanwhile drew the row plain.
                    if self.view.query.trim().is_empty() {
                        self.host.replace(id, label)?;
                    }
                    // Its own name is white now; the next build takes the copies away.
                    if self.host.layer(RIDE).is_ok() {
                        self.host.seed(RIDE, 1., 0.)?;
                    }
                }
            }
        }
        if let Some(t) = self.flash_until {
            if Instant::now() >= t {
                self.flash_until = None;
                self.view.flash = None;
                self.rebuild(Some(self.motion(Preset::Gentle, "settings_page")))?;
            } else {
                wait = wait.min(t.saturating_duration_since(Instant::now()));
            }
        }
        if self.store.failed.load(Ordering::Relaxed) != self.warned {
            if self.live && !self.warned {
                glass_sys::sounds::play(glass_sys::sounds::Sound::Error);
            }
            self.rebuild(None)?;
        }
        // The thread wakes the window for each picture, so nothing waits here in between.
        self.ask_stills();
        if let Some(rx) = &self.stills {
            let made: Vec<_> = rx.try_iter().collect();
            if !made.is_empty() {
                for (i, still) in made {
                    self.view.stills[i] = Some(still);
                }
                self.rebuild(Some(self.motion(Preset::Snappy, "settings_page")))?;
            }
        }
        // Once, while idle: build the Menu Bar page so its first visit costs one frame of work.
        if !self.warm {
            self.warm = true;
            let page = catalog::pages()
                .iter()
                .position(|p| p.name == "Menu Bar")
                .unwrap_or(0);
            let v = View {
                page,
                percent: self.view.percent,
                work_h: self.view.work_h,
                ..Default::default()
            };
            // A warm-up only: a page that cannot build says so when it is opened.
            let _ = frame(self.ui, self.theme, &self.store, &v, false);
        }
        Ok(if self.warned {
            wait.min(Duration::from_millis(500))
        } else {
            wait
        })
    }
}
/// The first failure, before the retry hides it: a fixed label and the code, once a minute.
// shortcut: not capped here; glass/src/main.rs caps the file on its own next write.
fn log_page_error(e: &(dyn std::error::Error + 'static)) {
    use std::io::Write;
    if let Some(line) = glass_sys::error_log::line("--settings page", e, "could not be built")
        && let Some(path) = facts::error_log()
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}
/// The tone after Windows' look or the wallpaper changed: from the window's own rim picture,
/// from Windows on a solid plate, else as it was.
fn still_tone(seen: Option<glass_ui::Tone>, solid: bool, was: u32) -> u32 {
    let windows = solid.then(glass_ui::Tone::windows);
    seen.or(windows).map_or(was, glass_ui::Tone::ground)
}
fn profile() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("GlassV2"))
}
/// A dragged glass value, to every Glass process (tests: this one only).
fn send(g: u8) {
    if cfg!(test) {
        glass_sys::tint::set_liquid(g)
    } else {
        glass_sys::tint::live(g)
    }
}
/// The switches, the lens and the glass value as saved. An unchanged saved value never takes
/// back one a drag has set since.
fn sync_material(store: &Store) {
    let saved: String = store
        .values
        .iter()
        .map(|(k, v)| format!("{k}={v}\n"))
        .collect();
    glass_sys::tint::load_levels(&saved);
}
fn watch(
    root: &Path,
    refresh: impl Fn() + Send + Sync + 'static,
) -> Result<Vec<glass_sys::preview::Changes>> {
    let refresh = Arc::new(refresh);
    let one = |dir: PathBuf| {
        let refresh = refresh.clone();
        glass_sys::preview::Changes::new(&dir, move || refresh())
    };
    let mut all = vec![one(Store::dir(root))?];
    // The folders `Store::reload` also reads. shortcut: one made while the window is open is
    // watched from the next opening.
    for part in ["Pilot", "Notifications", "Games"] {
        let dir = root.join(part);
        if dir.is_dir() {
            all.push(one(dir)?);
        }
    }
    Ok(all)
}
fn open(root: &Path, v1: Option<&Path>, live: bool) -> Result<()> {
    if live {
        // Before the device is built: the lens' privacy check starts with it.
        glass_sys::tint::load();
    }
    // The page's facts and the wallpaper's colour (kept by glass-sys) do not wait for the device.
    let early = live.then(|| {
        std::thread::spawn(|| {
            let _com = glass_sys::status::Worker::new();
            glass_sys::preview::wallpaper_tone();
            facts::read()
        })
    });
    let ui = Ui::new()?;
    let store = Store::open(root, v1)?;
    let tone = if live {
        sync_material(&store);
        glass_ui::Tone::windows().ground()
    } else {
        0xc9d6e8
    };
    let changed = Arc::new(AtomicBool::new(false));
    let flag = changed.clone();
    let wake = glass_sys::preview::wake();
    let _watch = watch(root, move || {
        flag.store(true, Ordering::Relaxed);
        wake()
    })?;
    let mut app = App::new(&ui, store, tone, live, true)?;
    app.early = early;
    app.arrive()?;
    chrome::ask_on_close(app.host.hwnd());
    let mut epoch = glass_ui::preferences_epoch();
    // The page position when a box was wanted: it opens once the page rests.
    let mut resting: Option<(f32, Instant)> = None;
    loop {
        let event = Input::pump(&mut [(&mut app.input, &mut app.host, &app.targets)])?;
        app.key_up(false)?;
        if chrome::close_asked() {
            // Closing keeps the saved value: a draft is only saved by a deliberate end.
            app.finish(false)?;
            break;
        }
        // During a slider drag the flag waits, so the reload still happens afterwards.
        if app.view.slider.is_none() && changed.swap(false, Ordering::Relaxed) {
            app.reread()?;
        }
        if app.host.scale() != app.scale {
            app.rebuild(None)?;
        }
        if live && app.glass != glass_sys::tint::generation() {
            app.relight()?;
        }
        if glass_ui::preferences_epoch() != epoch {
            epoch = glass_ui::preferences_epoch();
            if live {
                app.wall = glass_sys::preview::wallpaper_tone().unwrap_or(app.wall);
                app.tone = still_tone(app.host.tone(), glass_sys::tint::solid(), app.tone);
            }
            app.battery = glass_sys::status::power().is_ok_and(|p| p.ac == Some(false));
            app.windows = glass_ui::windows_motion().unwrap_or(true);
            app.rebuild(None)?;
        }
        if let Some((_, e)) = event {
            if !app.event(e)? {
                break;
            }
            continue;
        }
        let mut wait = app.tick()?;
        if app.open_box {
            let at = app.scroll.position()?;
            let still = Duration::from_millis(40);
            match resting {
                Some((was, since)) if was == at && since.elapsed() >= still => {
                    resting = None;
                    app.type_box()?;
                    continue;
                }
                Some((was, _)) if was == at => {}
                _ => resting = Some((at, Instant::now())),
            }
            wait = wait.min(still);
        }
        Input::wait_events(Some(&app.host), &[], wait)?;
    }
    // Leaves on its exit, then hides; the last writes finish while the store drops.
    app.close()?;
    drop(app);
    Ok(())
}
/// The window's glass and sidebar, shown by the running shell while the window's own process starts and
/// builds its graphics device (a third of a second with nothing on screen): the same frame at the
/// same place, so the window takes over where it stands. `show` false only builds it, to have the
/// glass ready.
pub fn plate(ui: &Ui, show: bool, stopped: &dyn Fn() -> bool) -> Result<()> {
    if show && WINDOW.is_open() {
        return Ok(());
    }
    let previous = glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::PANEL));
    let result = plate_here(ui, show, stopped);
    glass_sys::tint::draw_as(previous);
    result
}
fn plate_here(ui: &Ui, show: bool, stopped: &dyn Fn() -> bool) -> Result<()> {
    // V1's file too, as in the window's own process: without it a value only V1 has showed as the
    // default here, then jumped.
    let store = Store::open(&profile().ok_or("no profile")?, v1())?;
    // Not `live` while it is built: that also asks Windows for what only the pages show.
    let mut app = App::new(ui, store, glass_ui::Tone::windows().ground(), false, true)?;
    // This process has its fonts and its device: the words come with the glass.
    app.view.plate = false;
    if !show {
        return app.rebuild(None);
    }
    app.live = true;
    // Until the menu that asked has gone, the glass would be a white plate with no picture.
    desktop_extras::front_settled()?;
    if WINDOW.arriving() {
        return Ok(());
    }
    app.behind()?;
    let m = app.motion(Preset::Snappy, "settings_page");
    let Some(opening) = WINDOW.open(&mut app.host, ROOT, OPEN, m)? else {
        return Ok(());
    };
    if plate::hold(&mut app.host, &mut app.input, opening, stopped)? {
        app.close()?;
    }
    Ok(())
}
/// A synthetic profile: nothing from this PC, nothing written outside the temp folder.
fn fixture_root(name: &str) -> Result<PathBuf> {
    let root = std::env::temp_dir().join(format!("p7-settings-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(Store::dir(&root))?;
    std::fs::write(
        Store::dir(&root).join(store::FILE),
        "weather_city=Sampletown\r\nbar_light=1\r\nbar_bubbles=1\r\ndock_size=56\r\nlive_glow=14\r\nbar_24h=1\r\n",
    )?;
    Ok(root)
}
fn keys() {
    println!("| Key | Page | V2 today |\n|---|---|---|");
    for p in catalog::pages() {
        for s in p.sections {
            for r in s.rows {
                if !matches!(r.ctl, catalog::Ctl::Info(_)) || r.key == "weather_city" {
                    println!("| `{}` | {} | {} |", r.key, p.name, store::status(r.key));
                }
            }
        }
    }
}
/// Hidden pictures over synthetic wallpapers: no window is shown.
fn pictures(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let ui = Ui::new_proof()?;
    let root = fixture_root("pictures")?;
    let mut s = Store::open(&root, None)?;
    facts::fill(&mut s, false);
    let shot = |name: &str, tree: &Node, percent: u32, wall: [u32; 3]| -> Result<()> {
        let (w, h) = tree.size();
        let mut bands = vec![];
        for (i, y) in (0..h).step_by(160).enumerate() {
            bands.push((
                0,
                y,
                Node::leaf(
                    w,
                    (h - y).min(160),
                    Paint::Rect {
                        argb: 0xff000000 | wall[i % 3],
                        radius: 0.,
                        border: None,
                    },
                )?,
            ));
        }
        let mut layers = vec![(0, 0, Node::leaf(w, h, Paint::Empty)?.with_children(bands)?)];
        layers.push((0, 0, tree.clone()));
        let picture = Node::leaf(w, h, Paint::Empty)?.with_children(layers)?;
        let px = |v: u32| (v * percent + 50) / 100;
        glass_ui::diagnostics::png(
            &dir.join(format!("{name}.png")),
            px(w),
            px(h),
            ui.offscreen(&picture, percent)?,
        )?;
        Ok(())
    };
    let walls = [
        ("bright", [0xf3e7cf, 0xe9d8b8, 0xf6eedd]),
        ("dark", [0x1b2436, 0x243049, 0x161d2b]),
    ];
    for (name, wall) in walls {
        let t = Theme::new(&s, wall[0]);
        for (i, p) in catalog::pages().iter().enumerate() {
            let v = View {
                page: i,
                tall: true,
                ..Default::default()
            };
            let slug = p.name.to_lowercase().replace(' ', "-");
            shot(
                &format!("{name}-{i:02}-{slug}"),
                &frame(&ui, t, &s, &v, false)?.tree,
                100,
                wall,
            )?;
            // Custom scales must draw previews too (the view would hide a failure, so ask directly).
            for percent in [115, 120, 125, 140, 145, 175] {
                preview::for_page(&ui, &t, &s, p.name, percent, None)?;
                drop(frame(
                    &ui,
                    t,
                    &s,
                    &View {
                        page: i,
                        percent,
                        ..Default::default()
                    },
                    false,
                )?);
            }
            // The window as the owner sees it at 150 % and 200 % (wrapping is checked by CUT).
            for percent in [150, 200] {
                let v = View {
                    page: i,
                    percent,
                    tall: name == "dark",
                    ..Default::default()
                };
                let tree = frame(&ui, t, &s, &v, false)?.tree;
                if name == "bright" {
                    shot(
                        &format!("{name}-{i:02}-{slug}-{percent}"),
                        &tree,
                        percent,
                        wall,
                    )?;
                }
            }
        }
        let v = View {
            query: "dock".into(),
            field: true,
            ..Default::default()
        };
        shot(
            &format!("{name}-search-dock"),
            &frame(&ui, t, &s, &v, false)?.tree,
            100,
            wall,
        )?;
        let v = View {
            query: "battery".into(),
            field: true,
            tall: true,
            ..Default::default()
        };
        shot(
            &format!("{name}-search-battery"),
            &frame(&ui, t, &s, &v, false)?.tree,
            100,
            wall,
        )?;
        let v = View {
            page: 3,
            percent: 200,
            ..Default::default()
        };
        shot(
            &format!("{name}-window-menu-bar-200"),
            &frame(&ui, t, &s, &v, false)?.tree,
            200,
            wall,
        )?;
        let v = View {
            page: 1,
            percent: 200,
            focus: Some(view::side_id(4)),
            ..Default::default()
        };
        shot(
            &format!("{name}-window-appearance-200"),
            &frame(&ui, t, &s, &v, false)?.tree,
            200,
            wall,
        )?;
    }
    let bright = walls[0].1;
    let t = Theme::new(&s, bright[0]);
    let v = View {
        query: "zz".into(),
        field: true,
        ..Default::default()
    };
    shot(
        "bright-search-no-results",
        &frame(&ui, t, &s, &v, false)?.tree,
        100,
        bright,
    )?;
    // Mid-drag: the slider follows the pointer between stored values.
    let dock = catalog::pages()
        .iter()
        .position(|p| p.name == "Dock")
        .ok_or("dock")?;
    let f = frame(
        &ui,
        t,
        &s,
        &View {
            page: dock,
            ..Default::default()
        },
        false,
    )?;
    let slider = f
        .hits
        .iter()
        .find(|h| matches!(h.action, Action::Slider(..)))
        .ok_or("slider")?
        .id;
    let v = View {
        page: dock,
        slider: Some((slider, 64, "")),
        focus: Some(slider),
        ..Default::default()
    };
    shot(
        "bright-slider-mid-drag",
        &frame(&ui, t, &s, &v, false)?.tree,
        100,
        bright,
    )?;
    shot(
        "bright-slider-mid-drag-200",
        &frame(&ui, t, &s, &View { percent: 200, ..v }, false)?.tree,
        200,
        bright,
    )?;
    // A switch mid-flight: the stretched knob halfway, as the compositor shows it at ~50%.
    let (key, id) = f
        .hits
        .iter()
        .find_map(|h| match h.action {
            Action::Toggle(k, _, false) => Some((k, h.id)),
            _ => None,
        })
        .ok_or("switch")?;
    let tree = frame(
        &ui,
        t,
        &s,
        &View {
            page: dock,
            ..Default::default()
        },
        false,
    )?
    .tree;
    let hit = f.find(id).ok_or("hit")?;
    let mid = Node::leaf(
        26,
        18,
        Paint::Rect {
            argb: 0xffffffff,
            radius: 9.,
            border: Some(0x1f000000),
        },
    )?;
    let blend = 0xff466f9f;
    let track = Node::leaf(
        40,
        24,
        Paint::Rect {
            argb: blend,
            radius: 12.,
            border: None,
        },
    )?;
    let scroll_y = M + f.top;
    let layer = Node::leaf(tree.size().0, tree.size().1, Paint::Empty)?.with_children(vec![
        (0, 0, tree),
        (M + CX + hit.r[0], scroll_y + hit.r[1], track),
        (M + CX + hit.r[0] + 7, scroll_y + hit.r[1] + 3, mid),
    ])?;
    shot("bright-switch-mid-flight", &layer, 100, bright)?;
    shot("bright-switch-mid-flight-200", &layer, 200, bright)?;
    let _ = key;
    // Live previews after mixing options, as the owner did in V1.
    for (k, v) in [
        ("bar_style", "full"),
        ("bar_island_look", "outlined"),
        ("bar_battery_style", "outline"),
        ("bar_charge_anim", "shimmer"),
        ("bar_24h", "0"),
        ("bar_ampm", "1"),
        ("bar_month", "long"),
        ("bar_icon_wifi", "bars"),
        ("dock_position", "left"),
        ("dock_size", "64"),
        ("magnify", "0"),
        ("dock_fixed_games", "0"),
        ("live_style", "tint"),
        ("live_tint", "45"),
    ] {
        s.set(k, v);
    }
    for (name, wall) in walls {
        let t = Theme::new(&s, wall[0]);
        for page in ["Menu Bar", "Dock", "Island and Live Activities"] {
            let i = catalog::pages()
                .iter()
                .position(|p| p.name == page)
                .ok_or("page")?;
            let slug = page.to_lowercase().replace(' ', "-");
            let v = View {
                page: i,
                ..Default::default()
            };
            shot(
                &format!("{name}-mixed-{slug}"),
                &frame(&ui, t, &s, &v, false)?.tree,
                100,
                wall,
            )?;
        }
    }
    // The shared tint table on both wallpapers.
    for (name, colour, g, wall) in [
        ("bright-ocean", "ocean", 100, walls[0].1),
        ("dark-ocean", "ocean", 100, walls[1].1),
        ("dark-rose-frosted", "rose", 0, walls[1].1),
        ("bright-mint-frosted", "mint", 0, walls[0].1),
    ] {
        s.set("glass_colour", colour);
        s.set(LIQUID, &g.to_string());
        glass_sys::tint::force_liquid(Some(g));
        let t = Theme::new(&s, wall[0]);
        let v = View {
            page: 1,
            ..Default::default()
        };
        shot(
            &format!("{name}-appearance"),
            &frame(&ui, t, &s, &v, false)?.tree,
            100,
            wall,
        )?;
    }
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    let cut = view::CUT.load(Ordering::Relaxed);
    if cut > 0 {
        return Err(format!("{cut} labels were cut short").into());
    }
    println!("pictures ok: no label cut short on any page at 100, 150 or 200 %");
    Ok(())
}
/// On screen, under 60 s, on a throwaway profile: page changes, a switch, a slider drag and
/// scrolling the Menu Bar page, counting the compositor's missed and dropped frames meanwhile.
fn check() -> Result<()> {
    let ui = Ui::new()?;
    let root = fixture_root("check")?;
    let tone = glass_sys::preview::wallpaper_tone().unwrap_or(0x182233);
    let mut app = App::new(&ui, Store::open(&root, None)?, tone, false, true)?;
    app.arrive()?;
    let settle = |app: &mut App, ms: u64| -> Result<()> {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            if let Some((_, e)) = Input::pump(&mut [(&mut app.input, &mut app.host, &app.targets)])?
            {
                app.event(e)?;
                continue;
            }
            Input::wait_events(
                Some(&app.host),
                &[],
                end.saturating_duration_since(Instant::now()),
            )?;
        }
        Ok(())
    };
    let page = |name: &str| {
        catalog::pages()
            .iter()
            .position(|p| p.name == name)
            .ok_or("page")
    };
    settle(&mut app, 1500)?;
    let (hz, ..) = glass_ui::diagnostics::timing()?;
    let (missed, dropped) = glass_sys::desktop::frame_counts()?;
    let start = Instant::now();
    for name in ["General", "Appearance", "Animations", "Menu Bar", "Dock"] {
        let h = app.frame.find(side_id(page(name)?)).ok_or("side")?;
        app.act(h)?;
        settle(&mut app, 700)?;
    }
    let switch = |app: &App| {
        app.frame
            .hits
            .iter()
            .copied()
            .find(|h| matches!(h.action, Action::Toggle(_, _, false)))
    };
    for _ in 0..2 {
        let h = switch(&app).ok_or("switch")?;
        app.act(h)?;
        settle(&mut app, 700)?;
    }
    let slider = app
        .frame
        .hits
        .iter()
        .copied()
        .find(|h| matches!(h.action, Action::Slider(..)))
        .ok_or("slider")?;
    app.pressed = Some(slider);
    for i in 0..=60 {
        let f = if i <= 30 {
            i as f32 / 30.
        } else {
            (60 - i) as f32 / 30.
        };
        app.slide(slider, slider.r[0] as f32 + f * slider.r[2] as f32)?;
        settle(&mut app, 16)?;
    }
    app.pressed = None;
    app.commit()?;
    settle(&mut app, 500)?;
    let h = app.frame.find(side_id(page("Menu Bar")?)).ok_or("side")?;
    app.act(h)?;
    settle(&mut app, 700)?;
    for delta in [
        -120, -120, -120, -120, -120, -120, 120, 120, 120, 120, 120, 120,
    ] {
        app.event(Event::Wheel(app.list, delta))?;
        settle(&mut app, 250)?;
    }
    settle(&mut app, 500)?;
    let seconds = start.elapsed().as_secs_f64();
    let (missed2, dropped2) = glass_sys::desktop::frame_counts()?;
    println!(
        "on-screen check: {seconds:.1} s at {hz:.0} Hz (about {:.0} frames); compositor missed {} and dropped {} frames (system-wide)",
        seconds * hz,
        missed2 - missed,
        dropped2 - dropped
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// Drive every control kind on a hidden window, with timing. No window is shown.
fn exercise() -> Result<()> {
    let ui = Ui::new()?;
    let root = fixture_root("exercise")?;
    let store = Store::open(&root, None)?;
    let mut app = App::new(&ui, store, 0x1b2436, false, false)?;
    let mut times = vec![];
    let mut time = |app: &mut App, f: &mut dyn FnMut(&mut App) -> Result<bool>| -> Result<()> {
        let t = Instant::now();
        match f(app) {
            Ok(true) => {}
            Ok(false) => return Err("closed".into()),
            Err(e) => return Err(format!("step {}: {e}", times.len()).into()),
        }
        times.push(t.elapsed().as_secs_f64() * 1000.);
        Ok(())
    };
    let first = |app: &App, pred: &dyn Fn(&Action) -> bool| {
        app.frame.hits.iter().copied().find(|h| pred(&h.action))
    };
    // The first idle tick prebuilds the Menu Bar page.
    app.tick()?;
    let mut menu_ms = 0.;
    for page in 0..catalog::pages().len() {
        let h = app.frame.find(side_id(page)).ok_or("side")?;
        let t = Instant::now();
        time(&mut app, &mut |a| a.act(h))?;
        if catalog::pages()[page].name == "Menu Bar" {
            menu_ms = t.elapsed().as_secs_f64() * 1000.;
        }
        assert_eq!(app.view.page, page);
        for pick in [
            &(|a: &Action| matches!(a, Action::Toggle(_, _, false))) as &dyn Fn(&Action) -> bool,
            &|a| matches!(a, Action::Toggle(_, _, true)),
            &|a| matches!(a, Action::Set(..)),
            &|a| matches!(a, Action::Button(_)),
        ] {
            if let Some(h) = first(&app, pick) {
                time(&mut app, &mut |a| a.act(h))?;
            }
        }
        if let Some(h) = first(&app, &|a| matches!(a, Action::Slider(..))) {
            for x in [h.r[0] as f32, h.r[0] as f32 + 90., h.r[0] as f32 + 230.] {
                app.pressed = Some(h);
                time(&mut app, &mut |a| a.slide(h, x).map(|_| true))?;
            }
            time(&mut app, &mut |a| a.commit().map(|_| true))?;
        }
    }
    // Through the event path Input produces: focus search, type, Space, Enter on the field.
    let key = |a: &mut App, e: Event| a.event(e);
    time(&mut app, &mut |a| key(a, Event::Focus(FIELD)))?;
    for c in "dock".encode_utf16() {
        time(&mut app, &mut |a| key(a, Event::Character(c)))?;
    }
    let results = app
        .frame
        .hits
        .iter()
        .filter(|h| matches!(h.action, Action::Open(_)))
        .count();
    // Enter opens the top result: the Dock page itself.
    time(&mut app, &mut |a| key(a, Event::Activate(FIELD)))?;
    assert!(app.view.query.is_empty() && catalog::pages()[app.view.page].name == "Dock");
    // Space types into the query; Enter then jumps to a row and flashes it.
    time(&mut app, &mut |a| key(a, Event::Focus(FIELD)))?;
    for c in "show am".encode_utf16() {
        time(&mut app, &mut |a| key(a, Event::Character(c)))?;
    }
    assert_eq!(app.view.query, "show am");
    time(&mut app, &mut |a| key(a, Event::Activate(FIELD)))?;
    assert!(app.view.query.is_empty() && app.view.flash.is_some());
    // Space on a focused switch toggles it.
    let switch = first(&app, &|a| matches!(a, Action::Toggle(_, _, false))).ok_or("switch")?;
    let Action::Toggle(name, def, _) = switch.action else {
        return Err("switch".into());
    };
    let was = app.store.on(name, def);
    time(&mut app, &mut |a| key(a, Event::Focus(switch.id)))?;
    time(&mut app, &mut |a| key(a, Event::Character(32)))?;
    assert_eq!(app.store.on(name, def), !was);
    let dock_size = app.store.get("dock_size").map(str::to_owned);
    for id in [FIELD, side_id(3), CLOSE] {
        time(&mut app, &mut |a| a.event(Event::Focus(id)))?;
    }
    app.flash_until = Some(Instant::now());
    app.tick()?;
    times.sort_by(f64::total_cmp);
    let pick = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
    let writes = app.store.writes.load(Ordering::Relaxed);
    // At rest: the same wait loop as the live window, for five seconds.
    let before = glass_sys::sample()?.cpu;
    let rest = Instant::now();
    while rest.elapsed() < Duration::from_secs(5) {
        Input::pump(&mut [])?;
        let wait = app
            .tick()?
            .min(Duration::from_secs(5).saturating_sub(rest.elapsed()));
        Input::wait_events(Some(&app.host), &[], wait)?;
    }
    let mem = glass_sys::sample()?;
    let idle = (mem.cpu - before).as_secs_f64() / 5. * 100.;
    println!(
        "exercise ok: {} updates, median {:.2} ms (first Menu Bar visit after warm-up {menu_ms:.1} ms), p95 {:.2} ms, max {:.2} ms; search \"dock\" {results} results; dock_size {:?}; {writes} file writes so far; private working set {:.1} MB; CPU at rest {idle:.2} %",
        times.len(),
        pick(0.5),
        pick(0.95),
        pick(1.),
        dock_size,
        mem.private_working_set as f64 / 1048576.
    );
    drop(app);
    let saved = store::parse(&std::fs::read_to_string(
        Store::dir(&root).join(store::FILE),
    )?);
    println!("saved keys after exercise: {}", saved.len());
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The names `settings_page` can hold (Spotlight opens a page by its name).
pub fn page_names() -> impl Iterator<Item = &'static str> {
    catalog::pages().iter().map(|p| p.name)
}
/// `GlassV2.exe --settings [args]`.
pub fn run(args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("--keys") => keys(),
        Some("--pictures") => pictures(Path::new(args.get(1).ok_or("--pictures <dir>")?))?,
        Some("--exercise") => exercise()?,
        Some("--check") => check()?,
        Some("--restart-shell") => facts::restart_shell()?,
        Some("--fixture") => {
            let Some(_one) = chrome::single(windows::core::w!("Local\\GlassV2SettingsFixture"))
            else {
                return Ok(());
            };
            open(&fixture_root("fixture")?, None, false)?
        }
        None => {
            let Some(_one) = chrome::single(windows::core::w!("Local\\GlassV2Settings")) else {
                return Ok(());
            };
            // Glass at once, from the running shell, until this process can draw its own.
            let _ = glass_sys::preview::ask("window-settings");
            let root = profile().ok_or("no profile")?;
            // The full one-time V1 import first: this window's own import keeps only its page
            // keys, which would leave out apps_*, reminders and others the shell reads.
            let _ = glass_core::shared();
            // A big panel: one still picture of what is behind it, taken as it opens.
            let previous = glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::PANEL));
            let result = open(&root, v1(), true);
            glass_sys::tint::draw_as(previous);
            result?
        }
        _ => {
            return Err(
                "usage: --settings [--fixture | --pictures <dir> | --exercise | --keys]".into(),
            );
        }
    }
    Ok(())
}
#[test]
fn hover_fills() -> Result<()> {
    let root = fixture_root("hover")?;
    let t = Theme::new(&Store::open(&root, None)?, 0x182233);
    let mut v = View {
        page: 1,
        hover: Some(side_id(2)),
        ..Default::default()
    };
    assert_ne!(hover_fill(&t, &v, side_id(2)), Some(0));
    assert_eq!(hover_fill(&t, &v, side_id(3)), Some(0));
    v.hover = Some(side_id(1));
    assert_eq!(
        hover_fill(&t, &v, side_id(1)),
        Some(0),
        "selected row never hovers"
    );
    assert_eq!(hover_fill(&t, &v, CONTENT), None);
    assert_ne!(hover_fill(&t, &v, CLOSE), {
        v.hover = Some(CLOSE);
        hover_fill(&t, &v, CLOSE)
    });
    assert_eq!(unit("no_such_key"), "");
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn page_row_hover_hit_test() -> Result<()> {
    let rows = [(40, 10, 50), (80, 60, 40)];
    assert_eq!(row_at(&rows, 9.9), None);
    assert_eq!(row_at(&rows, 10.), Some(40));
    assert_eq!(row_at(&rows, 59.9), Some(40));
    assert_eq!(row_at(&rows, 60.), Some(80));
    assert_eq!(row_at(&rows, 100.), None);
    // Pointer in window DIP: margin removed, page offset by the scroll.
    let at = [(M + CX + 20) as f32, (M + TOP + 5) as f32];
    assert_eq!(page_point(at, 0., 400, TOP), Some([20., 5.]));
    assert_eq!(page_point(at, 55., 400, TOP), Some([20., 60.]));
    assert_eq!(
        page_point(at, 55., 400, TOP).and_then(|p| row_at(&rows, p[1])),
        Some(80)
    );
    assert_eq!(page_point([1., 1.], 0., 400, TOP), None);
    assert_eq!(
        page_point([at[0], (M + TOP + 400) as f32], 0., 400, TOP),
        None
    );
    // A built page exposes one band per row, inside the page.
    let root = fixture_root("rows")?;
    let store = Store::open(&root, None)?;
    let v = View {
        page: 1,
        ..Default::default()
    };
    let f = frame(&Ui::new()?, Theme::new(&store, 0x182233), &store, &v, false)?;
    assert!(f.rows.len() > 2);
    assert!(f.top > TOP);
    assert_eq!(page_point(at, 0., f.view, f.top), None);
    let edge = [at[0], (M + f.top) as f32];
    assert_eq!(page_point(edge, 15., f.view, f.top), Some([20., 15.]));
    let closed = frame(
        &Ui::new()?,
        Theme::new(&store, 0x182233),
        &store,
        &View {
            collapsed: true,
            ..v
        },
        false,
    )?;
    assert_eq!(closed.top, TOP);
    assert_eq!(closed.view - f.view, f.top - TOP);
    assert_eq!(closed.rows, f.rows);
    assert!(f.rows.iter().all(|r| r.1 + r.2 <= f.height));
    Ok(())
}
/// Every Settings control presses: page controls and search rows on the window's own press
/// (`press_target`), the panel's own targets (search field, clear) on the engine default.
/// Only the scrolling page (CONTENT) and the drag strip are regions; sliders drag instead.
#[test]
fn every_button_presses() -> Result<()> {
    let root = fixture_root("presses")?;
    let store = Store::open(&root, None)?;
    let ui = Ui::new_proof()?;
    let t = Theme::new(&store, 0x182233);
    let search = View {
        query: "dock".into(),
        ..Default::default()
    };
    for v in [
        View::default(),
        View {
            page: 1,
            ..Default::default()
        },
        search,
    ] {
        let f = frame(&ui, t, &store, &v, false)?;
        // The engine sees the panel's regions; page controls are hits inside CONTENT.
        let (regions, _) = f.regions();
        let targets: Vec<usize> = regions.iter().map(|r| r.0).collect();
        let gaps = glass_ui::diagnostics::press_gaps(&ui, &f.tree, &targets, &[])?;
        let unpressed: Vec<_> = f
            .hits
            .iter()
            .filter(|h| press_target(**h).1 == 1. && !matches!(h.action, Action::Slider(..)))
            .filter(|h| h.scroll || gaps.contains(&h.id))
            .map(|h| h.action)
            .collect();
        assert!(unpressed.is_empty(), "no press: {unpressed:?}");
        assert!(gaps.iter().all(|g| [CONTENT, DRAG].contains(g)), "{gaps:?}");
    }
    assert!(
        frame(
            &ui,
            t,
            &store,
            &View {
                query: "dock".into(),
                ..Default::default()
            },
            false
        )?
        .hits
        .iter()
        .any(|h| matches!(h.action, Action::Open(_)) && press_target(*h).1 < 1.)
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

/// Opt-in owner check. Never export the text or pixels of pages containing profile fields.
#[test]
#[ignore = "Requires real Glass settings and Wallpaper Engine running, opens preview only"]
fn live_velvet_preview() -> Result<()> {
    let root = profile().ok_or("no profile")?;
    let ui = Ui::new_proof()?;
    let store = Store::read_only(&root);
    let tone = glass_sys::preview::wallpaper_tone().unwrap_or(0x182233);
    let page = catalog::pages()
        .iter()
        .position(|p| p.name == "Desktop and Widgets")
        .ok_or("missing page")?;
    let v = View {
        page,
        percent: 200,
        tall: true,
        ..Default::default()
    };
    let f = frame(&ui, Theme::new(&store, tone), &store, &v, false)?;
    let (w, h) = f.tree.size();
    let out = std::env::var_os("GLASS_VELVET_PROOF").ok_or("proof folder")?;
    glass_ui::diagnostics::png(
        &PathBuf::from(out).join("velvet-settings.png"),
        w * 2,
        h * 2,
        ui.offscreen(&f.tree, 200)?,
    )?;
    let mut app = App::new(&ui, store, tone, true, false)?;
    app.page(page, app.motion(Preset::Snappy, "settings_page"))?;
    let hit = *app
        .frame
        .hits
        .iter()
        .find(|h| matches!(h.action, Action::Button("velvet_preview")))
        .ok_or("preview missing")?;
    assert!(
        app.frame
            .hits
            .iter()
            .any(|h| matches!(h.action, Action::Button("velvet_apply")))
    );
    app.act(hit)?;
    let start = Instant::now();
    while app.velvet.is_some() && start.elapsed() < Duration::from_secs(9) {
        std::thread::sleep(Duration::from_millis(50));
        app.tick()?;
    }
    assert_eq!(
        app.view.velvet_result,
        Some(("velvet_preview", "Preview requested in a separate window."))
    );
    assert_eq!(app.store.writes.load(Ordering::Relaxed), 0);
    Ok(())
}
#[test]
#[ignore = "requires an existing Windows Glass profile"]
fn profile_layout_at_200_percent() -> Result<()> {
    let ui = Ui::new_proof()?;
    let root = profile().ok_or("no profile")?;
    assert!(
        std::env::var_os("GLASS_DOCK_PROOF_DIR").is_some(),
        "set GLASS_DOCK_PROOF_DIR and run this test alone"
    );
    assert_eq!(catalog::pages().len(), 18);
    assert!(Store::dir(&root).join(store::FILE).is_file());
    let mut store = Store::read_only(&root);
    facts::fill(&mut store, true);
    let tone = glass_sys::preview::wallpaper_tone().unwrap_or(0x182233);
    let t = Theme::new(&store, tone);
    let mut total = 0;
    for (page, p) in catalog::pages().iter().enumerate() {
        let v = View {
            page,
            percent: 200,
            work_h: 900,
            ..Default::default()
        };
        let f = frame(&ui, t, &store, &v, false)?;
        assert!(f.top > TOP && f.view >= 120);
        assert_eq!(f.view + f.top + 8, f.panel_h);
        assert!(f.rows.iter().all(|(_, y, h)| y + h <= f.height));
        assert_eq!(
            f.rows.len(),
            p.sections.iter().map(|g| g.rows.len()).sum::<usize>()
        );
        for h in &f.hits {
            let [x, y, w, d] = h.r;
            let (width, height) = if h.scroll {
                (CW, f.height)
            } else {
                (W, f.panel_h)
            };
            assert!(
                x + w <= width && y + d <= height,
                "page {page} hit {}",
                h.id
            );
        }
        let (w, h) = f.tree.size();
        let pixels = ui.offscreen(&f.tree, 200)?;
        assert_eq!(pixels.len(), (w * h * 16) as usize);
        if p.name == "Dock"
            && page == 4
            && catalog::pages().len() == 18
            && let Some(out) = std::env::var_os("GLASS_DOCK_PROOF_DIR")
        {
            glass_ui::diagnostics::png(
                &PathBuf::from(out).join("settings-dock.png"),
                w * 2,
                h * 2,
                pixels,
            )?;
        }
        total += f.rows.len();
    }
    assert_eq!(store.writes.load(Ordering::Relaxed), 0);
    println!(
        "200% profile render: {} pages, {total} settings rows, no writes",
        catalog::pages().len()
    );
    Ok(())
}

#[test]
fn opening_the_live_window_reads_the_sign_in_task() -> Result<()> {
    let root = fixture_root("autostart-open")?;
    let ui = Ui::new()?;
    // Hidden and never ticked: the only effect is a read-only task query.
    let app = App::new(&ui, Store::open(&root, None)?, 0x192033, true, false)?;
    assert!(app.autostart.is_some());
    Ok(())
}

#[test]
fn a_failed_sign_in_change_puts_the_switch_back() -> Result<()> {
    let root = fixture_root("autostart")?;
    let ui = Ui::new()?;
    let mut app = App::new(&ui, Store::open(&root, None)?, 0x192033, false, false)?;
    app.store.set("autostart", "0");
    let (task, rx) = std::sync::mpsc::channel();
    app.autostart = Some(rx);
    // The change was cancelled: the task is still on.
    task.send(true)?;
    app.tick()?;
    assert!(app.store.on("autostart", false));
    assert!(app.autostart.is_none());
    Ok(())
}

#[test]
fn pending_helper_keeps_feedback_and_verification_running() -> Result<()> {
    let root = fixture_root("helper-pending")?;
    let ui = Ui::new()?;
    let mut app = App::new(&ui, Store::open(&root, None)?, 0x192033, false, false)?;
    let (pending, rx) = std::sync::mpsc::channel();
    app.admin = Some(rx);
    let (verified, rx) = std::sync::mpsc::channel();
    verified.send(true)?;
    app.verification = Some(rx);
    app.flash_until = Some(Instant::now());
    app.store.failed.store(true, Ordering::Relaxed);
    assert!(app.tick()? <= Duration::from_millis(100));
    assert!(app.verified && app.warned && app.flash_until.is_none());
    pending.send("Cancelled".into())?;
    app.tick()?;
    assert_eq!(app.store.get("admin_status"), Some("Cancelled"));
    assert!(app.admin.is_none());
    Ok(())
}

#[cfg(test)]
fn row_app<'a>(ui: &'a Ui, root: &Path, page: &str) -> Result<App<'a>> {
    let mut app = App::new(ui, Store::open(root, None)?, 0x192033, false, false)?;
    let page = catalog::pages()
        .iter()
        .position(|p| p.name == page)
        .ok_or("page")?;
    app.page(page, instant())?;
    Ok(app)
}
#[cfg(test)]
fn click(app: &mut App, want: impl Fn(&Action) -> bool) -> Result<()> {
    let h = app
        .frame
        .hits
        .iter()
        .copied()
        .find(|h| want(&h.action))
        .ok_or("no such control")?;
    app.act(h)?;
    Ok(())
}
#[cfg(test)]
fn saved(root: &Path) -> Result<std::collections::BTreeMap<String, String>> {
    Ok(store::parse(&std::fs::read_to_string(
        Store::dir(root).join(store::FILE),
    )?))
}

#[test]
fn speed_and_order_rows_write_what_is_read() -> Result<()> {
    let root = fixture_root("rows-write")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Animations")?;
    click(&mut app, |a| *a == Action::Set("anim_menus_speed", "1.35"))?;
    let speed = Motion::resolve(
        Preset::Default,
        "menus",
        |k| app.store.get(k),
        true,
        false,
        false,
    )
    .speed;
    assert_eq!(speed, 1.35);
    let page = catalog::pages()
        .iter()
        .position(|p| p.name == "Island and Live Activities")
        .ok_or("page")?;
    app.page(page, instant())?;
    let tops = |app: &App, key: &str| {
        app.frame
            .hits
            .iter()
            .find(|h| h.action == Action::Button(key_of(key)))
            .map(|h| h.r[1])
    };
    // The first of a list has no arrow.
    assert!(tops(&app, "prio_call").is_none());
    click(&mut app, |a| *a == Action::Button("prio_timer_done"))?;
    assert!(
        app.store
            .get("live_order")
            .is_some_and(|o| o.starts_with("timer_done,call,recording,"))
    );
    // The row moved to the top, so it lost its arrow and the other gained one.
    assert!(tops(&app, "prio_timer_done").is_none());
    assert!(tops(&app, "prio_call").is_some());
    app.store.set("lyrics_network", "1");
    click(&mut app, |a| *a == Action::Button("lyrics_src_lrcmux"))?;
    let mut read = app.store.values.clone();
    read.insert("lyrics_network".into(), "1".into());
    assert_eq!(
        bar::lyrics::Options::from_values(&read).sources()[..2],
        ["lrcmux", "lrclib"]
    );
    click(&mut app, |a| {
        matches!(a, Action::Toggle("lyrics_src_genius", true, false))
    })?;
    drop(app);
    let file = saved(&root)?;
    assert_eq!(file["anim_menus_speed"], "1.35");
    assert_eq!(file["lyrics_src_genius"], "0");
    assert!(file["lyrics_order"].starts_with("lrcmux,lrclib,"));
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[cfg(test)]
fn key_of(key: &str) -> &'static str {
    catalog::pages()
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|s| s.rows)
        .find(|r| r.key == key)
        .map_or("", |r| r.key)
}

#[test]
fn reset_page_resets_only_that_page() -> Result<()> {
    let root = fixture_root("reset-page")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Menu Bar")?;
    let h24 = glass_sys::preview::clock_24h();
    app.store.set("bar_24h", if h24 { "0" } else { "1" });
    app.store.set("bar_style", "full");
    app.store.set("dock_size", "60");
    app.store.set("bar_weekday", "off");
    app.rebuild(None)?;
    let reset = |a: &Action| *a == Action::Button("reset_page");
    click(&mut app, reset)?;
    assert_eq!(app.store.get("bar_style"), Some("full"), "one click arms");
    click(&mut app, reset)?;
    assert_eq!(app.store.get("bar_style"), Some("islands"));
    assert_eq!(app.store.get("bar_weekday"), Some("short"));
    // The default an older profile would show, not the catalogue's.
    assert_eq!(app.store.get("bar_24h"), Some(if h24 { "1" } else { "0" }));
    assert_eq!(app.store.get("dock_size"), Some("60"), "another page");
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn reset_never_touches_focus_start_up_or_hardware() -> Result<()> {
    let root = fixture_root("reset-skip")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "General")?;
    app.store.set("autostart", "0");
    app.store.set("volume_click", "1");
    app.store.show("keyboard_light", "2".into());
    app.rebuild(None)?;
    for _ in 0..2 {
        click(&mut app, |a| *a == Action::Button("reset_page"))?;
    }
    assert_eq!(app.store.get("volume_click"), Some("0"));
    assert_eq!(app.store.get("autostart"), Some("0"));
    assert_eq!(app.store.get("keyboard_light"), Some("2"));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn only_a_deliberate_end_saves_a_typed_value() -> Result<()> {
    let root = fixture_root("typed-box")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Island and Live Activities")?;
    let key = "lyrics_folder";
    let text = |a: &Action| matches!(a, Action::Edit(r) if r.key == "lyrics_folder");
    let before = app.store.get(key).map(str::to_owned);
    let kept = |app: &App| app.store.get(key).map(str::to_owned) == before;
    let draft = |app: &App| app.view.edit.as_ref().map(|e| e.2.clone());
    // Another app came forward, or a click on blank space: the draft stays, unsaved.
    for end in [TypeEnd::Left, TypeEnd::Away] {
        click(&mut app, text)?;
        app.box_ended("half".into(), end)?;
        assert!(kept(&app), "{end:?} saved");
        assert_eq!(draft(&app).as_deref(), Some("half"));
        // Clicking the field again reopens the box over that draft.
        app.open_box = false;
        click(&mut app, text)?;
        assert!(app.open_box);
        // Closing the window drops it.
        assert!(!app.act(app.frame.find(CLOSE).ok_or("close")?)?);
        assert!(kept(&app) && app.view.edit.is_none(), "close saved");
    }
    click(&mut app, text)?;
    app.box_ended("dropped".into(), TypeEnd::Escape)?;
    assert!(kept(&app) && app.view.edit.is_none());
    click(&mut app, text)?;
    app.box_ended("entered".into(), TypeEnd::Enter)?;
    assert_eq!(app.store.get(key), Some("entered"));
    // Tab commits, as moving focus always has.
    click(&mut app, text)?;
    app.box_ended("tabbed".into(), TypeEnd::Tab)?;
    assert_eq!(app.store.get(key), Some("tabbed"));
    // So does a click on another control, which the box hands back to the window.
    click(&mut app, text)?;
    app.box_ended("clicked".into(), TypeEnd::Away)?;
    click(&mut app, |a| matches!(a, Action::Toggle(..)))?;
    assert_eq!(app.store.get(key), Some("clicked"));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn keyboard_light_is_never_a_saved_setting() -> Result<()> {
    let root = fixture_root("keyboard-light")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "General")?;
    // Unreadable: no row.
    assert!(click(&mut app, |a| matches!(a, Action::Set("keyboard_light", _))).is_err());
    app.store.show("keyboard_light", "1".into());
    app.rebuild(None)?;
    click(&mut app, |a| *a == Action::Set("keyboard_light", "3"))?;
    assert_eq!(app.store.get("keyboard_light"), Some("3"));
    app.store.set("volume_click", "1");
    drop(app);
    assert!(!saved(&root)?.contains_key("keyboard_light"));
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn weather_city_is_looked_up_only_on_enter() -> Result<()> {
    let root = fixture_root("weather-row")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "General")?;
    let field = |a: &Action| matches!(a, Action::Edit(r) if r.key == "weather_search");
    // Typed then clicked away: dropped, nothing sent.
    click(&mut app, field)?;
    for c in "Pa".encode_utf16() {
        app.typed(c)?;
    }
    app.finish(true)?;
    assert!(app.view.note.is_none());
    click(&mut app, field)?;
    for c in "Paris\r".encode_utf16() {
        app.typed(c)?;
    }
    assert_eq!(app.view.note, Some(("weather_search", LOOKING)));
    // The answer (fixtures never look up: the reply is injected).
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(Some(glass_sys::widget_data::City {
        name: "Testville".into(),
        lat: "1.5".into(),
        lon: "2.5".into(),
    }))?;
    app.weather = Some(rx);
    app.tick()?;
    assert!(app.view.note.is_none());
    drop(app);
    let file = saved(&root)?;
    assert_eq!(
        [
            &file["weather_city"],
            &file["weather_lat"],
            &file["weather_lon"]
        ],
        ["Testville", "1.5", "2.5"]
    );
    assert!(!file.contains_key("weather_search"));
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

/// Entering a page animates the new tree in: a key used twice (a caption past three lines) fails it.
#[test]
fn every_page_animates_in() -> Result<()> {
    let root = fixture_root("every-page")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "General")?;
    app.store.show("keyboard_light", "1".into());
    for n in 1..=8 {
        app.store
            .show(&format!("calendar_{n}"), "calendar.google.com".into());
    }
    for (i, p) in catalog::pages().iter().enumerate() {
        app.page(i, instant())
            .map_err(|e| format!("{}: {e}", p.name))?;
        assert!(!app.view.broken, "{}", p.name);
    }
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

/// Every page builds, whatever the rows file next to the program holds: none, empty, broken,
/// or text long enough to wrap far past what a built-in row ever does.
#[test]
fn every_extra_page_builds() -> Result<()> {
    let root = fixture_root("extra-pages")?;
    let long = "words that wrap ".repeat(30);
    let mut rows = format!(
        "page|Long\nsection|S\nswitch|a|{long}|{long}|1\ninfo|b|T|{long}\n\
         choice|c|{long}|{long}|x|First choice=x;Second choice=y;Third=z\n\
         number|d|N|{long}|5|0|9|a long unit\ntext|e|T|{long}|{long}\n\
         list|f|L|{long}|{long}\nsecret|glass-test-saved|S|{long}\n\
         switch|keep_awake|{long}|{long}|0\npage|Many\n"
    );
    for i in 0..100 {
        rows += &format!("switch|m{i}|Row {i}|Caption|0\n");
    }
    let file = root.join(extra::FILE);
    let ui = Ui::new()?;
    for (case, text) in [
        ("missing", None),
        ("empty", Some("")),
        (
            "malformed",
            Some("page\n|||\nswitch|x\npage|P|zz|zz\nchoice|k|T||a|a=1\n\0"),
        ),
        ("long", Some(rows.as_str())),
    ] {
        let _ = std::fs::remove_file(&file);
        if let Some(text) = text {
            std::fs::write(&file, text)?;
        }
        catalog::set_extra(extra::load_from(&file));
        let mut app = row_app(&ui, &root, "General")?;
        for (i, p) in catalog::pages().iter().enumerate() {
            app.page(i, instant())
                .map_err(|e| format!("{case}, {}: {e}", p.name))?;
            assert!(!app.view.broken, "{case}, {}", p.name);
        }
    }
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

/// A page that cannot be built never keeps Settings from opening, and is not remembered.
#[test]
fn a_page_that_cannot_build_never_blocks_settings() -> Result<()> {
    let root = fixture_root("broken-page")?;
    let mut extra = extra::parse("page|Broken\ninfo|a|T|text\n");
    extra[0].words = view::UNBUILDABLE;
    catalog::set_extra(extra);
    let broken = catalog::pages()
        .iter()
        .position(|p| p.name == "Broken")
        .ok_or("page")?;
    let ui = Ui::new()?;
    // Saved by an earlier build that crashed on it: open on the first page instead.
    let mut store = Store::open(&root, None)?;
    store.set("settings_page", "Broken");
    let mut app = App::new(&ui, store, 0x192033, false, false)?;
    assert_eq!((app.view.page, app.view.broken), (0, false));
    app.page(1, instant())?;
    // Clicked: a message stands in its place, and the last shown page stays saved.
    app.page(broken, instant())?;
    assert_eq!((app.view.page, app.view.broken), (broken, true));
    assert_eq!(
        app.store.get("settings_page"),
        Some(catalog::pages()[1].name)
    );
    app.page(2, instant())?;
    assert!(!app.view.broken);
    assert_eq!(
        app.store.get("settings_page"),
        Some(catalog::pages()[2].name)
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

/// The selection pill glides between sidebar rows: it must pass under their names, not over.
#[test]
fn the_sidebar_pill_stays_under_every_row() -> Result<()> {
    let root = fixture_root("sidebar-order")?;
    let ui = Ui::new()?;
    let app = row_app(&ui, &root, "Notifications")?;
    let t = Theme::new(&app.store, 0x192033);
    let tree = view::frame(&ui, t, &app.store, &app.view, false)?.tree;
    let parts = tree.children().last().ok_or("panel")?.children();
    let at = |key| parts.iter().position(|n| n.rect_of(key).is_some());
    let pill = at(view::SEL).ok_or("pill")?;
    for page in 0..catalog::pages().len() {
        assert!(Some(pill) < at(view::side_id(page)), "row {page}");
    }
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
#[ignore = "hidden renders: GLASS_LENS_PICTURES=<folder>"]
fn lens_pictures() -> Result<()> {
    use glass_sys::tint;
    let ui = Ui::new_proof()?;
    let root = fixture_root("lens")?;
    let mut s = Store::open(&root, None)?;
    facts::fill(&mut s, false);
    let saved = glass_ui::diagnostics::lens_pictures(&ui, "settings", |bright| {
        tint::draw_as(Some(tint::Surface::PANEL));
        let t = Theme::new(&s, if bright { 0xf3e7cf } else { 0x1b2436 });
        let v = View {
            page: 1,
            percent: 200,
            ..Default::default()
        };
        Ok::<_, Box<dyn std::error::Error>>(frame(&ui, t, &s, &v, false)?.tree)
    })?;
    tint::draw_as(None);
    saved.iter().for_each(|name| println!("{name}"));
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
#[test]
fn removing_all_calendars_needs_a_second_click() -> Result<()> {
    let root = fixture_root("calendar-clear")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Calendar")?;
    // "Remove all" only shows when there is a calendar.
    app.store.show("calendar_1", "calendar.google.com".into());
    app.rebuild(None)?;
    let clear = |a: &Action| *a == Action::Button("calendar_clear");
    click(&mut app, clear)?;
    assert_eq!(
        app.view.armed,
        Some("calendar_clear"),
        "one click only asks"
    );
    // Another control takes the question back.
    click(&mut app, |a| matches!(a, Action::Edit(_)))?;
    assert_eq!(app.view.armed, None);
    app.finish(false)?;
    click(&mut app, clear)?;
    click(&mut app, clear)?;
    assert_eq!(app.view.armed, None, "the second click removes");
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The first click shows the whole hook lines, the second copies them; nothing is saved.
#[test]
fn the_hook_lines_show_before_they_are_copied() -> Result<()> {
    let root = fixture_root("ask-lines")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Island and Live Activities")?;
    let lines = |a: &Action| *a == Action::Button("ai_ask_lines");
    let height = app.frame.height;
    click(&mut app, lines)?;
    assert_eq!(app.view.armed, Some("ai_ask_lines"));
    assert!(app.view.note.is_none() && app.frame.height > height);
    click(&mut app, lines)?;
    assert_eq!(app.view.armed, None);
    let note = app.view.note.ok_or("a note")?;
    assert!(note.0 == "ai_ask_lines" && note.1.starts_with("Copied"));
    // Shown again, then left: the question is taken back.
    click(&mut app, lines)?;
    assert!(app.view.armed.is_some() && app.view.note.is_none());
    blank_click(&mut app)?;
    assert_eq!(app.view.armed, None);
    assert_eq!(app.store.get("ai_ask_lines"), None);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// Only another pick lifts the drop: its layers are the ones on screen, for a choice, a speed
/// and the bar's look, and not for the Keep awake list or the wallpaper tiles.
#[test]
fn a_drop_hops_only_to_another_segment() -> Result<()> {
    let root = fixture_root("drop-hops")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Battery and Power")?;
    let hit = |app: &App, action: Action| -> Result<Hit> {
        let found = app.frame.hits.iter().copied().find(|h| h.action == action);
        Ok(found.ok_or("segment")?)
    };
    // The pill slides over the hover plate and under the words.
    fn siblings(n: &Node, id: usize) -> Option<&[Node]> {
        if n.children().iter().any(|c| c.key() == Some(id)) {
            return Some(n.children());
        }
        n.children().iter().find_map(|c| siblings(c, id))
    }
    let over_hover = |app: &App, action: Action| -> Result<()> {
        let h = hit(app, action)?;
        let [pill, word] = app.drop_for(h).ok_or("a hop")?;
        let tree = view::frame(app.ui, app.theme, &app.store, &app.view, false)?.tree;
        let row = siblings(&tree, pill).ok_or("row")?;
        let at = |id| row.iter().position(|n| n.key() == Some(id));
        let [plate, pill, word] = [h.id, pill, word].map(at);
        assert!(
            plate.is_some() && plate < pill && pill < word,
            "{action:?}: {plate:?} {pill:?} {word:?}"
        );
        Ok(())
    };
    let small = Action::Set("memory", "small");
    assert_eq!(
        app.drop_for(hit(&app, Action::Set("memory", "fast"))?),
        None
    );
    over_hover(&app, small)?;
    let h = hit(&app, small)?;
    let [pill, word] = app.drop_for(h).ok_or("a hop")?;
    assert_eq!((pill, word), (h.id - 15, h.id - 12));
    app.act(h)?;
    assert_eq!(app.store.get("memory"), Some("small"));
    assert_eq!(app.drop_for(hit(&app, small)?), None, "it stands there");
    click(&mut app, |a| *a == Action::Button("awake_menu"))?;
    let awake = hit(&app, Action::Set("keep_awake", "hour"))?;
    assert_eq!(app.drop_for(awake), None);
    let layers = |app: &App, page: &str, action: Action| -> Result<()> {
        let h = hit(app, action)?;
        for id in app.drop_for(h).ok_or_else(|| format!("{page}: a hop"))? {
            app.host.layer(id)?;
        }
        Ok(())
    };
    for (page, action) in [
        ("Animations", Action::Set("anim_menus_speed", "1.35")),
        ("Menu Bar", Action::Set("bar_island_look", "outlined")),
    ] {
        let at = catalog::pages().iter().position(|p| p.name == page);
        app.page(at.ok_or("page")?, instant())?;
        layers(&app, page, action)?;
        over_hover(&app, action)?;
        let h = hit(&app, action)?;
        app.act(h)?;
        assert_eq!(app.drop_for(hit(&app, action)?), None, "{page}");
    }
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// Rows melt at the edges of every long page, and a change on the page keeps the same edge.
#[test]
fn every_long_page_has_soft_edges() -> Result<()> {
    let root = fixture_root("soft-edges")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Island and Live Activities")?;
    let soft = |app: &App| app.fade.as_ref().map_or(0., Fade::inset);
    assert_eq!(soft(&app), 16. * app.host.scale());
    click(&mut app, |a| matches!(a, Action::Toggle("ai_ask", ..)))?;
    assert_eq!(app.store.get("ai_ask"), Some("1"));
    assert_eq!(soft(&app), 16. * app.host.scale());
    let [list, rows] = app.view.list();
    assert!(
        app.fade
            .as_ref()
            .is_some_and(|f| f.fits(&app.host, list, rows))
    );
    let at = catalog::pages().iter().position(|p| p.name == "Appearance");
    app.page(at.ok_or("page")?, instant())?;
    let [list, rows] = app.view.list();
    assert!(
        app.fade
            .as_ref()
            .is_some_and(|f| f.fits(&app.host, list, rows))
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn enter_on_a_saved_secrets_empty_box_asks_before_removing() -> Result<()> {
    // extra.rs `secret_saved` calls this made-up name saved; only the first Enter is pressed.
    static ROW: catalog::Row = catalog::Row {
        key: "glass-test-saved",
        title: "Test key",
        caption: "",
        ctl: catalog::Ctl::Secret,
    };
    let root = fixture_root("secret-clear")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "General")?;
    app.view.edit = Some((0, &ROW, String::new()));
    app.box_ended(String::new(), TypeEnd::Enter)?;
    assert_eq!(app.view.armed, Some(ROW.key), "the first Enter only asks");
    assert!(app.view.edit.is_some() && !app.view.edit_failed && app.open_box);
    assert!(app.view.note.is_some());
    app.box_ended(String::new(), TypeEnd::Escape)?;
    assert!(app.view.armed.is_none() && app.view.note.is_none());
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn a_draft_left_for_another_app_is_not_saved_by_a_click() -> Result<()> {
    let root = fixture_root("left-draft")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Island and Live Activities")?;
    let key = "lyrics_folder";
    let text = |a: &Action| matches!(a, Action::Edit(r) if r.key == "lyrics_folder");
    let toggle = |a: &Action| matches!(a, Action::Toggle(..));
    let before = app.store.get(key).map(str::to_owned);
    click(&mut app, text)?;
    app.box_ended("half".into(), TypeEnd::Left)?;
    click(&mut app, toggle)?;
    assert_eq!(app.store.get(key).map(str::to_owned), before);
    assert!(app.view.edit.is_none());
    // Back in the field, it is an ordinary edit again.
    click(&mut app, text)?;
    app.box_ended("half".into(), TypeEnd::Left)?;
    click(&mut app, text)?;
    app.box_ended("whole".into(), TypeEnd::Away)?;
    click(&mut app, toggle)?;
    assert_eq!(app.store.get(key), Some("whole"));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn a_change_the_bar_saves_wakes_the_window() -> Result<()> {
    let root = fixture_root("watch-parts")?;
    std::fs::create_dir_all(root.join("Pilot"))?;
    let (tx, rx) = std::sync::mpsc::channel();
    let watch = watch(&root, move || {
        let _ = tx.send(());
    })?;
    std::fs::write(root.join("Pilot").join(store::FILE), "cal_week=1\r\n")?;
    let woke = rx.recv_timeout(Duration::from_secs(5));
    drop(watch);
    let _ = std::fs::remove_dir_all(root);
    assert!(woke.is_ok(), "no wake for the Pilot file");
    Ok(())
}
#[cfg(test)]
fn blank_click(app: &mut App) -> Result<()> {
    app.mouse = true;
    app.pressed = None;
    app.event(Event::Release(DRAG))?;
    Ok(())
}
#[cfg(test)]
fn has(app: &App, key: &str) -> bool {
    app.frame
        .hits
        .iter()
        .any(|h| matches!(h.action, Action::Button(k) if k == key))
}
#[test]
fn a_pending_bar_look_does_not_survive_a_page_change() -> Result<()> {
    let root = fixture_root("look-pending")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Menu Bar")?;
    // Any look but the saved one.
    let old = app
        .store
        .get("bar_island_look")
        .unwrap_or("default")
        .to_owned();
    click(
        &mut app,
        |a| matches!(a, Action::Set("bar_island_look", v) if *v != old),
    )?;
    assert!(app.view.island_preview.is_some());
    let menu = app.view.page;
    app.page(0, instant())?;
    app.page(menu, instant())?;
    assert_eq!(app.view.island_preview, None);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn the_keep_awake_list_closes_on_another_control_or_blank_space() -> Result<()> {
    let root = fixture_root("awake-list")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Battery and Power")?;
    let menu = |a: &Action| *a == Action::Button("awake_menu");
    click(&mut app, menu)?;
    assert!(app.view.awake_open);
    click(&mut app, |a| {
        matches!(a, Action::Toggle(..) | Action::Set(..))
            && !matches!(a, Action::Set("keep_awake", _))
    })?;
    assert!(!app.view.awake_open, "another control");
    click(&mut app, menu)?;
    blank_click(&mut app)?;
    assert!(!app.view.awake_open, "blank space");
    click(&mut app, menu)?;
    click(&mut app, menu)?;
    assert!(!app.view.awake_open, "its own button still toggles");
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn blank_space_takes_back_reset_this_page() -> Result<()> {
    let root = fixture_root("reset-armed")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "General")?;
    click(&mut app, |a| *a == Action::Button("reset_page"))?;
    assert_eq!(app.view.armed, Some("reset_page"));
    blank_click(&mut app)?;
    assert_eq!(app.view.armed, None);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn a_twice_refused_value_is_dropped_and_the_click_goes_through() -> Result<()> {
    let root = fixture_root("refused")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Island and Live Activities")?;
    let script = |a: &Action| matches!(a, Action::Edit(r) if r.key == "lyrics_script");
    let toggle = |a: &Action| matches!(a, Action::Toggle(..));
    let before = app.store.get("lyrics_script").map(str::to_owned);
    click(&mut app, script)?;
    app.box_ended("nope".into(), TypeEnd::Enter)?;
    assert!(app.view.edit_failed);
    let Action::Toggle(key, def, _) = app
        .frame
        .hits
        .iter()
        .find(|h| toggle(&h.action))
        .ok_or("toggle")?
        .action
    else {
        return Err("toggle".into());
    };
    let was = app.store.on(key, def);
    click(&mut app, toggle)?;
    assert!(app.view.edit.is_none() && !app.view.edit_failed);
    assert_ne!(app.store.on(key, def), was, "the click happened");
    assert_eq!(app.store.get("lyrics_script").map(str::to_owned), before);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn a_typed_value_left_unsaved_says_so() -> Result<()> {
    let root = fixture_root("unsaved")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Island and Live Activities")?;
    let folder = |a: &Action| matches!(a, Action::Edit(r) if r.key == "lyrics_folder");
    click(&mut app, folder)?;
    let (id, row, _) = app
        .view
        .edit
        .as_ref()
        .map(|e| (e.0, e.1, ()))
        .ok_or("edit")?;
    assert!(!view::draft_unsaved(&app.store, &app.view, id, row));
    let height = app.frame.height;
    app.box_ended("half".into(), TypeEnd::Away)?;
    assert!(view::draft_unsaved(&app.store, &app.view, id, row));
    assert_eq!(app.frame.height, height, "a click must not land elsewhere");
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn buttons_and_segments_have_a_hover_fill() -> Result<()> {
    let root = fixture_root("control-hover")?;
    let ui = Ui::new()?;
    for page in ["Battery and Power", "Menu Bar", "Animations"] {
        let mut app = row_app(&ui, &root, page)?;
        if page == "Battery and Power" {
            click(&mut app, |a| *a == Action::Button("awake_menu"))?;
        }
        let m = instant();
        for h in app.frame.hits.clone() {
            let wants = match h.action {
                Action::Button("compare_preview") => false,
                Action::Set(key, _) => key != "glass_colour",
                Action::Button(_) => true,
                _ => false,
            };
            if !wants {
                continue;
            }
            let t = app.frame.tints.iter().find(|t| t.0 == h.id).copied();
            let (_, layer, rest, hover) = t.ok_or_else(|| format!("{page}: {:?}", h.action))?;
            assert_ne!(rest, hover, "{:?}", h.action);
            app.host.tint_to(layer, hover, 100., Curve::Out, m)?;
        }
    }
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn lyrics_paths_have_a_browse_button() -> Result<()> {
    let root = fixture_root("browse")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Island and Live Activities")?;
    assert!(has(&app, "lyrics_folder_browse") && has(&app, "lyrics_script_browse"));
    let script = root.join("lyrics.cmd");
    std::fs::write(&script, "")?;
    let script = script.to_string_lossy().into_owned();
    app.store.set("lyrics_off_script", "90000");
    app.picked("lyrics_script_browse", &script)?;
    assert_eq!(app.store.get("lyrics_script"), Some(script.as_str()));
    assert_eq!(app.store.get("lyrics_off_script"), Some("0"));
    app.picked("lyrics_script_browse", r"C:\no\such.cmd")?;
    assert_eq!(app.store.get("lyrics_script"), Some(script.as_str()));
    assert!(app.view.note.is_some_and(|n| n.0 == "lyrics_script_browse"));
    app.picked("lyrics_folder_browse", r"C:\Fixture\Lyrics")?;
    assert_eq!(app.store.get("lyrics_folder"), Some(r"C:\Fixture\Lyrics"));
    assert!(may_browse(true, true, false));
    assert!(!may_browse(false, true, false));
    assert!(!may_browse(true, false, false));
    assert!(!may_browse(true, true, true));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn silent_buttons_answer_or_hide() -> Result<()> {
    let root = fixture_root("silent-buttons")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Control Center")?;
    click(&mut app, |a| *a == Action::Button("cc_layout"))?;
    assert_eq!(app.view.note, Some(("cc_layout", "Layout reset")));
    let mut app = row_app(&ui, &root, "Calendar")?;
    assert!(!has(&app, "calendar_clear"), "nothing to remove");
    app.store.show("calendar_1", "calendar.google.com".into());
    app.rebuild(None)?;
    assert!(has(&app, "calendar_clear"));
    let mut app = row_app(&ui, &root, "About")?;
    assert!(!has(&app, "install_update"), "nothing to install");
    app.store.show("about_update", facts::WAITING.into());
    app.rebuild(None)?;
    assert!(has(&app, "install_update"));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn a_new_search_replaces_the_old_words_and_ctrl_f_opens_it() -> Result<()> {
    let root = fixture_root("old-words")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "General")?;
    app.typed(6)?;
    assert!(app.view.field, "Ctrl+F");
    for (first, want) in [('b', "b"), ('\u{8}', "doc")] {
        app.view.query.clear();
        app.return_query = Some("dock".into());
        app.typed(6)?;
        assert_eq!(app.view.query, "dock");
        app.typed(first as u16)?;
        assert_eq!(app.view.query, want);
    }
    app.typed('k' as u16)?;
    assert_eq!(app.view.query, "dock");
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn enter_opens_the_focused_search_result() -> Result<()> {
    let root = fixture_root("enter-result")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "General")?;
    for c in "show".chars() {
        app.typed(c as u16)?;
    }
    let results: Vec<(usize, usize)> = app
        .frame
        .hits
        .iter()
        .filter_map(|h| match h.action {
            Action::Open(f) => Some((h.id, f.page)),
            _ => None,
        })
        .collect();
    let first = results.first().ok_or("results")?.1;
    let &(id, page) = results.iter().find(|r| r.1 != first).ok_or("two pages")?;
    app.event(Event::Focus(id))?;
    app.event(Event::Activate(id))?;
    assert_eq!(app.view.page, page);
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn notifications_offer_a_sample_banner() -> Result<()> {
    let root = fixture_root("sample-banner")?;
    let ui = Ui::new()?;
    let app = row_app(&ui, &root, "Notifications")?;
    assert!(has(&app, "sample_banner"));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[cfg(test)]
fn glass_app<'a>(ui: &'a Ui, root: &Path) -> Result<App<'a>> {
    let mut app = row_app(ui, root, "Appearance")?;
    // Follows and moves the process's glass like the real window (hidden; tests never post to
    // the owner's running Glass, see `send`).
    app.live = true;
    app.rebuild(None)?;
    Ok(app)
}
#[cfg(test)]
fn glass_slider(app: &App) -> Result<Hit> {
    let slider = |h: &&Hit| matches!(h.action, Action::Slider("glass_liquid", 0, 100));
    Ok(*app.frame.hits.iter().find(slider).ok_or("glass slider")?)
}
/// Pointer x of a value on a slider.
#[cfg(test)]
fn at(h: Hit, value: u32) -> f32 {
    h.r[0] as f32 + 10. + value as f32 * 1.8
}
/// The glass value is one per process: the tests that move it take turns.
#[cfg(test)]
pub(crate) fn one_glass() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}
#[test]
fn a_glass_drag_outlives_the_page_it_began_on() -> Result<()> {
    let _turn = one_glass();
    let root = fixture_root("glass-search")?;
    let ui = Ui::new()?;
    let mut app = glass_app(&ui, &root)?;
    let h = glass_slider(&app)?;
    app.slide(h, at(h, 40))?;
    // A letter typed with the button still down turns the page into search results.
    app.view.query = "zz".into();
    app.rebuild(None)?;
    assert!(app.frame.find(h.id).is_none());
    app.commit()?;
    assert_eq!(app.store.get("glass_liquid"), Some("40"));
    drop(app);
    glass_sys::tint::load_levels("");
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn spotlight_turns_the_page_of_an_open_window() -> Result<()> {
    let root = fixture_root("asked-page")?;
    let file = Store::dir(&root).join(store::FILE);
    let ui = Ui::new()?;
    let mut app = App::new(&ui, Store::open(&root, None)?, 0x192033, false, false)?;
    let page = |name: &str| catalog::pages().iter().position(|p| p.name == name);
    std::fs::write(&file, "bar_light=1\r\nsettings_page=Dock\r\n")?;
    app.reread()?;
    assert_eq!(Some(app.view.page), page("Dock"));
    // Any other change keeps the page, and so does a name that is no page.
    app.page(0, instant())?;
    std::fs::write(&file, "bar_light=0\r\nsettings_page=Nowhere\r\n")?;
    app.reread()?;
    assert_eq!(app.view.page, 0);
    // The page under a search is asked for again: only the ask changes, and the search goes.
    let name = catalog::pages()[0].name;
    app.view.query = "wifi".into();
    std::fs::write(&file, format!("bar_light=1\r\nsettings_page={name}\r\n"))?;
    app.reread()?;
    assert_eq!(app.view.query, "wifi", "no ask, no turn");
    std::fs::write(
        &file,
        format!("bar_light=1\r\nsettings_page={name}\r\nsettings_page_ask=2\r\n"),
    )?;
    app.reread()?;
    assert_eq!((app.view.page, app.view.query.as_str()), (0, ""));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn spotlight_lights_one_row_once() -> Result<()> {
    let root = fixture_root("asked-row")?;
    let file = Store::dir(&root).join(store::FILE);
    let ui = Ui::new()?;
    let mut app = App::new(&ui, Store::open(&root, None)?, 0x192033, false, false)?;
    let page = |name: &str| catalog::pages().iter().position(|p| p.name == name);
    let id = |key: &str| catalog::find_row(key).map(view::row_id);
    let ask = |page: &str, at: u64, row: &str| {
        let text =
            format!("settings_page={page}\r\nsettings_page_ask={at}\r\nsettings_row_ask={row}\r\n");
        std::fs::write(&file, text)
    };
    ask("Appearance", 1, "glass_liquid")?;
    app.reread()?;
    assert_eq!(Some(app.view.page), page("Appearance"));
    assert_eq!(app.view.flash, id("glass_liquid"));
    assert_eq!(app.store.get("settings_row_ask"), Some(""), "taken once");
    let light = id("glass_liquid").ok_or("row")? + 34;
    assert!(app.host.layer(light).is_ok());
    // Its end: the light is taken away, whatever the beats did.
    app.flash_until = Some(Instant::now());
    app.tick()?;
    assert_eq!(app.view.flash, None);
    // A plain page after it, a key no row has, and a row hidden here: the page only.
    for (at, row) in [(2, ""), (3, "no_such_row"), (4, "depth_clock")] {
        // The window's own page is written first, as it is by the time he asks again.
        std::thread::sleep(Duration::from_millis(300));
        ask("Dock", at, row)?;
        app.reread()?;
        assert_eq!((Some(app.view.page), app.view.flash), (page("Dock"), None));
        app.page(0, instant())?;
    }
    drop(app);
    // A fresh window: only an ask of the last seconds counts, and an old one is forgotten.
    for (age, lit) in [(500, true), (60_000, false)] {
        ask("Dock", glass_core::unix_ms() - age, "dock_size")?;
        let mut app = App::new(&ui, Store::open(&root, None)?, 0x192033, false, false)?;
        app.show_asked()?;
        assert_eq!(app.view.flash.is_some(), lit, "{age}");
        assert_eq!(app.store.get("settings_row_ask"), Some(""));
        app.view.flash = None;
        app.show_asked()?;
        assert_eq!(app.view.flash, None, "opened again: nothing lights");
    }
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn the_lit_row_beats_twice_and_ends_dark() {
    let keys = beats();
    assert_eq!((keys[0], keys[keys.len() - 1]), ((0., 0.), (1., 0.)));
    assert!(keys.windows(2).all(|k| k[0].0 < k[1].0), "in order");
    let tops = keys
        .windows(3)
        .filter(|k| k[1].1 > k[0].1 && k[1].1 > k[2].1);
    assert_eq!(tops.count(), 2);
}
#[test]
fn find_gives_spotlight_real_shown_rows() {
    let mut store = Store::peek("");
    let first = |q: &str, s: &Store| find_in(q, 14, s).first().map(|f| (f.key, f.page));
    assert_eq!(first("blur", &store), Some(("glass_liquid", "Appearance")));
    assert_eq!(
        first("lyrics", &store),
        Some(("lyrics", "Island and Live Activities"))
    );
    assert_eq!(first("ruby", &store), Some(("glass_colour", "Appearance")));
    assert_eq!(first("24-hour", &store), Some(("bar_24h", "Menu Bar")));
    assert!(find_in("zzz", 14, &store).is_empty());
    assert_eq!(find_in("dock", 3, &store).len(), 3);
    // Hidden here, shown with its scene.
    let clock = |s: &Store| find_in("clock in the picture", 14, s).len();
    assert_eq!(clock(&store), 0);
    store.show(catalog::SCENE, "depth".into());
    assert_eq!(clock(&store), 1);
    for r in catalog::pages()
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|s| s.rows)
        .filter(|r| !hidden(r, &store))
    {
        for f in find_in(r.title, 40, &store) {
            let at = catalog::find_row(f.key).expect("a real row");
            assert!(!f.title.is_empty());
            assert!(page_names().any(|p| p == f.page), "{}", f.key);
            assert!(view::row_id(at) >= 10_000);
        }
    }
}
#[test]
fn a_wallpaper_tile_turns_it_on_and_changes_the_rows() -> Result<()> {
    let root = fixture_root("tiles")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Desktop and Widgets")?;
    assert!(has(&app, "velvet_apply") && !has(&app, "depth_subject"));
    let id = |i: usize| catalog::find_row(catalog::SCENE).map(|f| view::row_id(f) + i);
    let picture = id(9 + 1).ok_or("tile")?;
    assert!(app.host.layer(picture).is_err(), "a plain tile until then");
    let size = [TILE[0], TILE[1]];
    let bgra = vec![255; (size[0] * size[1] * 4) as usize];
    let made = preview::still(Some(bgra), size, 1.);
    assert_eq!((made.bgra[3], made.size), (0, size), "round corners");
    app.view.stills[1] = Some(made);
    assert_eq!(view::no_picture(&app.view, "depth"), None);
    app.rebuild(Some(app.motion(Preset::Snappy, "settings_page")))?;
    assert!(app.host.layer(picture).is_ok());
    click(&mut app, |a| *a == Action::Set(catalog::SCENE, "depth"))?;
    assert_eq!(app.store.get(catalog::SCENE), Some("depth"));
    assert_eq!(app.store.get("velvet_wallpaper"), Some("1"));
    assert!(!has(&app, "velvet_apply") && has(&app, "depth_subject"));
    // "Reset this page" leaves the desktop's picture alone.
    let reset = view::page_defaults(&app.store, app.view.page);
    assert!(
        reset
            .iter()
            .all(|r| ![catalog::SCENE, "velvet_wallpaper"].contains(&r.0))
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// A scene that cannot be drawn shows a sign on its tile, and picked it says why.
#[test]
fn a_tile_without_a_picture_says_so() -> Result<()> {
    let root = fixture_root("no-picture")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Desktop and Widgets")?;
    let row = catalog::find_row(catalog::SCENE).ok_or("scenes")?;
    let look = |app: &App| -> Result<Vec<u8>> {
        let f = view::frame(app.ui, app.theme, &app.store, &app.view, false)?;
        Ok(app.ui.offscreen(&f.tree, 100)?)
    };
    for (i, scene) in ["velvet", "depth"].into_iter().enumerate() {
        app.store.show(catalog::SCENE, scene.into());
        app.view.stills = Default::default();
        app.rebuild(None)?;
        let tile = view::row_id(row) + 9 + i;
        assert!(app.host.layer(tile).is_err(), "{scene}: still being drawn");
        assert_eq!(view::no_picture(&app.view, scene), None);
        app.view.stills[i] = Some(preview::still(None, TILE, 2.));
        app.rebuild(Some(app.motion(Preset::Snappy, "settings_page")))?;
        assert!(app.host.layer(tile).is_ok(), "{scene}: a sign");
        assert!(view::no_picture(&app.view, scene).is_some());
        assert_eq!(view::no_picture(&app.view, "aurora"), None);
        // The words are on the page for the picked scene only (the whole page, not its top).
        app.view.tall = true;
        let cut = view::CUT.load(Ordering::Relaxed);
        let picked = look(&app)?;
        assert_eq!(view::CUT.load(Ordering::Relaxed), cut, "{scene}: whole");
        app.store.show(catalog::SCENE, "aurora".into());
        let other = look(&app)?;
        app.view.stills[i] = None;
        assert!(other != look(&app)?, "{scene}: the sign");
        app.store.show(catalog::SCENE, scene.into());
        assert!(picked != look(&app)?);
        app.view.tall = false;
    }
    // The thread that draws them tells of those it could not draw.
    let source = include_str!("lib.rs");
    let ask = source.split("fn ask_stills(&mut self)").nth(1);
    let ask = ask.and_then(|s| s.split("fn ride_clip").next());
    assert!(ask.is_some_and(|s| !s.contains("continue;")));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// Closing takes the words out before the glass (`Host::leave`), which needs a layer for each.
#[test]
fn closing_takes_the_words_first() -> Result<()> {
    let root = fixture_root("close")?;
    let ui = Ui::new_proof()?;
    let app = App::new(&ui, Store::open(&root, None)?, 0x192033, false, false)?;
    for page in 0..catalog::pages().len() {
        let v = View {
            page,
            ..Default::default()
        };
        let tree = view::frame(app.ui, app.theme, &app.store, &v, false)?.tree;
        let mut plates = tree.children().iter();
        let plate = plates.find(|n| n.key() == Some(PANEL)).ok_or("plate")?;
        assert!(!plate.children().is_empty());
        assert!(plate.children().iter().all(|n| n.key().is_some()));
    }
    let source = include_str!("lib.rs");
    let close = source.split("fn close(&mut self)").nth(1);
    let close = close.and_then(|s| s.split("fn hover").next());
    assert!(close.is_some_and(|s| s.contains("h.leave(ROOT, CLOSE_FX")));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn first_run_setup_walks_its_pages_and_comes_back() -> Result<()> {
    let root = fixture_root("setup")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "About")?;
    let next = |a: &Action| *a == Action::Button("setup_next");
    let name = |app: &App| catalog::pages()[app.view.page].name;
    click(&mut app, |a| *a == Action::Button("show_setup"))?;
    for step in &catalog::SETUP {
        assert_eq!(name(&app), step.page);
        assert!(!app.view.broken, "{}", step.page);
        let page = app.frame.hits.iter().filter(|h| h.scroll);
        let other = page.filter(|h| {
            !next(&h.action)
                && h.action != Action::Button("open_modepicker")
                && !matches!(h.action, Action::Set(key, _) if key == step.key)
        });
        assert_eq!(other.count(), 0, "{}: only its question", step.page);
        if step.key == "dock_position" {
            click(&mut app, |a| *a == Action::Set("dock_position", "left"))?;
            assert_eq!(app.store.get("dock_position"), Some("left"));
            assert!(app.view.setup.is_some(), "a choice stays on the step");
        }
        click(&mut app, next)?;
    }
    assert_eq!((name(&app), app.view.setup), ("About", None));
    // Another page, or the step's own, on the left leaves it.
    click(&mut app, |a| *a == Action::Button("show_setup"))?;
    let here = app.view.page;
    click(&mut app, |a| *a == Action::Page(here))?;
    assert_eq!((app.view.page, app.view.setup), (here, None));
    assert!(app.frame.hits.iter().all(|h| !next(&h.action)));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The wallpaper tiles with the real scenes, and the setup's steps, over a bright and a dark
/// wallpaper: `GLASS_R5_PICTURES=<dir>`. Hidden; nothing from this PC but the scenes' own art.
#[test]
fn round_five_pictures() -> Result<()> {
    let Some(dir) = std::env::var_os("GLASS_R5_PICTURES").map(PathBuf::from) else {
        return Ok(());
    };
    std::fs::create_dir_all(&dir)?;
    let ui = Ui::new_proof()?;
    let root = fixture_root("r5-pictures")?;
    let mut s = Store::open(&root, None)?;
    facts::fill(&mut s, false);
    let page = |name: &str| catalog::pages().iter().position(|p| p.name == name);
    let size = TILE.map(|v| v * 2);
    let mut made: Vec<Option<Still>> = vec![];
    for scene in [
        "velvet",
        "depth",
        "sky",
        "aurora",
        "drift",
        "ocean",
        "fireflies",
    ] {
        // The photo scene would show this PC's own wallpaper.
        let art = (scene != "depth").then(|| desktop_extras::wall_still(scene, size));
        made.push(art.map(|b| preview::still(b, size, 2.)));
    }
    let drawn = made.iter().flatten().filter(|s| s.size[0] > 0).count();
    println!("scenes drawn: {drawn}");
    let shot = |s: &Store, name: &str, v: View, tone: u32| -> Result<()> {
        let tree = frame(&ui, Theme::new(s, tone), s, &v, false)?.tree;
        let (w, h) = tree.size();
        let ground = Paint::Rect {
            argb: 0xff00_0000 | tone,
            radius: 0.,
            border: None,
        };
        let tree = Node::leaf(w, h, ground)?.with_children(vec![(0, 0, tree)])?;
        // A picture holds 8192 pixels at most.
        let k = if h > 4096 { 1 } else { 2 };
        let px = ui.offscreen(&tree, 100 * k)?;
        glass_ui::diagnostics::png(&dir.join(name), w * k, h * k, px)?;
        Ok(())
    };
    let stills: [Option<Still>; SCENES] = made.try_into().unwrap_or_default();
    for (tone, wall) in [(0xe9d8b8, "bright"), (0x1b2436, "dark")] {
        for (scene, name) in [("aurora", "tiles"), ("depth", "tiles-depth")] {
            s.set(catalog::SCENE, scene);
            let v = View {
                page: page("Desktop and Widgets").ok_or("page")?,
                percent: 200,
                tall: true,
                stills: stills.clone(),
                ..Default::default()
            };
            shot(&s, &format!("{wall}-{name}.png"), v, tone)?;
        }
        for (i, step) in catalog::SETUP.iter().enumerate() {
            let v = View {
                page: page(step.page).ok_or("page")?,
                percent: 200,
                setup: Some(i),
                ..Default::default()
            };
            shot(&s, &format!("{wall}-setup-{}.png", i + 1), v, tone)?;
        }
        for name in [
            "Appearance",
            "Keyboard Shortcuts",
            "Spotlight",
            "General",
            "Island and Live Activities",
        ] {
            let v = View {
                page: page(name).ok_or("page")?,
                percent: 200,
                tall: true,
                ..Default::default()
            };
            let slug = name.to_lowercase().replace(' ', "-");
            shot(&s, &format!("{wall}-page-{slug}.png"), v, tone)?;
        }
    }
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn a_glass_drag_is_live_and_written_only_when_it_ends() -> Result<()> {
    use glass_sys::tint;
    let _turn = one_glass();
    let root = fixture_root("glass-drag")?;
    let file = Store::dir(&root).join(store::FILE);
    std::fs::write(&file, "glass_level=35\r\nglass_tint=0.15\r\n")?;
    let ui = Ui::new()?;
    let mut app = glass_app(&ui, &root)?;
    assert_eq!((app.theme.liquid, tint::liquid()), (65, 65));
    let h = glass_slider(&app)?;
    app.slide(h, at(h, 40))?;
    assert_eq!(tint::liquid(), 40, "every surface follows the finger");
    app.relight()?;
    assert_eq!(app.theme.liquid, 40, "this window's cards too");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!saved(&root)?.contains_key("glass_liquid"), "not mid-drag");
    // Another part wrote the file: the redraw takes nothing back.
    std::fs::write(&file, "glass_level=35\r\nglass_tint=0.15\r\nx=1\r\n")?;
    app.store.reload();
    app.rebuild(None)?;
    assert_eq!(tint::liquid(), 40);
    app.commit()?;
    assert_eq!((app.theme.liquid, tint::liquid()), (40, 40));
    // Closing in the middle of the next drag keeps its value.
    let h = glass_slider(&app)?;
    app.slide(h, at(h, 20))?;
    app.close()?;
    drop(app);
    tint::load_levels("");
    let file = saved(&root)?;
    assert_eq!(file["glass_liquid"], "20");
    // An older build still finds its own keys.
    assert_eq!(
        (&*file["glass_level"], &*file["glass_tint"]),
        ("35", "0.15")
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn a_drag_in_control_center_moves_this_window_and_is_not_undone() -> Result<()> {
    use glass_sys::tint;
    let _turn = one_glass();
    let root = fixture_root("glass-remote")?;
    let ui = Ui::new()?;
    let mut app = glass_app(&ui, &root)?;
    let knob = |app: &App| -> Result<u32> {
        let tree = view::frame(app.ui, app.theme, &app.store, &app.view, false)?.tree;
        Ok(tree.rect_of(glass_slider(app)?.id + 3).ok_or("knob")?[0])
    };
    let before = knob(&app)?;
    let seen = app.glass;
    tint::set_liquid(30);
    assert_ne!(seen, tint::generation(), "the loop hears of it");
    app.relight()?;
    assert_eq!(app.glass, tint::generation());
    assert_eq!(app.theme.liquid, 30);
    assert_eq!(before - knob(&app)?, 126, "the slider shows it");
    // Any redraw of this window before the file has it.
    app.rebuild(None)?;
    assert_eq!((app.theme.liquid, tint::liquid()), (30, 30));
    assert_eq!(
        app.store.get("glass_liquid"),
        None,
        "never written from here"
    );
    drop(app);
    tint::load_levels("");
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn glass_keys_and_reset_start_from_the_value_shown() -> Result<()> {
    let root = fixture_root("glass-keys")?;
    std::fs::write(Store::dir(&root).join(store::FILE), "glass_level=100\r\n")?;
    let ui = Ui::new()?;
    let mut app = row_app(&ui, &root, "Appearance")?;
    // An old frosted file has no `glass_liquid`: the keys step from 0, reset gives 100.
    app.view.focus = Some(glass_slider(&app)?.id);
    app.typed(u16::from(b'+'))?;
    assert_eq!(app.store.get("glass_liquid"), Some("1"));
    app.store.values.remove("glass_liquid");
    for _ in 0..2 {
        click(&mut app, |a| *a == Action::Button("reset_page"))?;
    }
    assert_eq!(app.store.get("glass_liquid"), Some("100"));
    app.view.focus = Some(glass_slider(&app)?.id);
    app.store.values.remove("glass_level");
    app.store.values.remove("glass_liquid");
    app.rebuild(None)?;
    app.typed(u16::from(b'-'))?;
    assert_eq!(
        app.store.get("glass_liquid"),
        Some("99"),
        "from the default"
    );
    drop(app);
    assert_eq!(saved(&root)?["glass_level"], "100", "old keys stay");
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn a_refused_page_logs_its_step_and_code() -> Result<()> {
    let root = fixture_root("page-code")?;
    let mut extra = extra::parse("page|Refused\ninfo|a|T|text\n");
    extra[0].words = view::UNBUILDABLE;
    catalog::set_extra(extra);
    let ui = Ui::new()?;
    let mut app = App::new(&ui, Store::open(&root, None)?, 0x192033, false, false)?;
    app.view.page = catalog::pages()
        .iter()
        .position(|p| p.name == "Refused")
        .ok_or("page")?;
    let e = app.draw(Some(instant())).expect_err("refused");
    assert_eq!(
        glass_sys::error_log::line("--settings page", &*e, "could not be built").as_deref(),
        Some("ERROR --settings page settings.animate HRESULT 0x80070057")
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn the_live_window_keeps_one_still_picture() {
    // Settings is a big panel: the surface its thread names before its host exists.
    let source = include_str!("lib.rs");
    let live = source
        .split("Local\\\\GlassV2Settings\"")
        .nth(1)
        .unwrap_or("");
    let live = live.split("result?").next().unwrap_or("");
    assert!(live.contains("draw_as(Some(glass_sys::tint::Surface::PANEL))"));
}
/// The pixels of a window rectangle (DIP at 100 %) in every frame of the next `ms`: a hidden
/// proof window, never the screen.
#[cfg(test)]
fn frames(
    o: &mut glass_ui::diagnostics::Observer,
    [x, y, w, h]: [u32; 4],
    ms: u64,
) -> Result<Vec<Vec<u8>>> {
    let (start, mut out) = (Instant::now(), vec![]);
    while start.elapsed() < Duration::from_millis(ms) {
        Input::pump(&mut [])?;
        glass_ui::flush_frame()?;
        o.inspect_fixture(None, |wide, _, px| {
            let row =
                |y: u32| &px[((y * wide + x) * 4) as usize..((y * wide + x + w) * 4) as usize];
            out.push((y..y + h).flat_map(row).copied().collect());
        })?;
    }
    Ok(out)
}
/// Another page's preview fades in whole: no frame has its Dock without the icons, and the
/// picture does not change at once.
#[test]
fn a_new_pages_preview_crossfades_with_its_dock() -> Result<()> {
    let _turn = one_glass();
    let root = fixture_root("preview-swap")?;
    let ui = Ui::new_proof()?;
    let mut app = row_app(&ui, &root, "Appearance")?;
    app.rebuild(None)?;
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    let go = |app: &mut App, o: &mut _, page: &str| -> Result<Vec<[f32; 4]>> {
        let at = (catalog::pages().iter().position(|p| p.name == page)).ok_or("page")?;
        // The middle of the first icon of the small Dock, away from its sign.
        let spot = |t: [u32; 4]| {
            [
                M + CX + t[0] + t[2] / 2 - 5,
                M + TOP + t[1] + t[3] / 2 - 5,
                2,
                2,
            ]
        };
        let now = app.frame.tiles.first().copied().map(spot);
        app.page(at, app.motion(Preset::Snappy, "settings_page"))?;
        let at = match now {
            Some(at) => at,
            None => spot(app.frame.tiles[0]),
        };
        Ok(frames(o, at, 700)?
            .iter()
            .map(|px| std::array::from_fn(|c| f32::from(px[c])))
            .collect())
    };
    for page in ["Screenshots", "Games", "Appearance"] {
        let seen = go(&mut app, &mut o, page)?;
        let (from, to) = (seen[0], *seen.last().ok_or("frames")?);
        let span: f32 = (0..4).map(|c| (to[c] - from[c]).powi(2)).sum();
        let off = |p: &[f32; 4]| {
            let along: f32 = (0..4).map(|c| (p[c] - from[c]) * (to[c] - from[c])).sum();
            let t = (along / span.max(1.)).clamp(0., 1.);
            let gap = |c: usize| (p[c] - from[c] - t * (to[c] - from[c])).abs();
            (t, (0..4).map(gap).fold(0., f32::max))
        };
        let worst = seen.iter().map(|p| off(p).1).fold(0., f32::max);
        eprintln!(
            "{page}: {from:?} to {to:?}, {} frames, worst {worst}",
            seen.len()
        );
        assert!(worst < 30., "{page}: something else stood there");
        if page != "Games" {
            let between = seen.iter().filter(|p| (0.1..0.9).contains(&off(p).0));
            assert!(between.count() > 2, "{page}: at once");
        }
    }
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The page you leave fades from where it was scrolled: its first rows never come back.
#[test]
fn a_scrolled_page_leaves_from_where_it_is() -> Result<()> {
    let _turn = one_glass();
    let root = fixture_root("scrolled-leave")?;
    let ui = Ui::new_proof()?;
    let mut app = row_app(&ui, &root, "Menu Bar")?;
    app.rebuild(None)?;
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    let area = [M + CX, M + app.frame.top, CW, app.frame.view];
    let first = frames(&mut o, area, 300)?.pop().ok_or("a frame")?;
    app.scroll.drag_to(400.)?;
    let scrolled = frames(&mut o, area, 300)?.pop().ok_or("a frame")?;
    let far = |a: &[u8], b: &[u8]| -> f32 {
        (a.iter().zip(b))
            .map(|(a, b)| f32::from(a.abs_diff(*b)))
            .sum()
    };
    let all = far(&scrolled, &first);
    // To a page, and to the results of a search: both lists start at their top.
    let games = (catalog::pages().iter().position(|p| p.name == "Games")).ok_or("page")?;
    for typed in [false, true] {
        if typed {
            app = row_app(&ui, &root, "Menu Bar")?;
            app.rebuild(None)?;
            o = glass_ui::diagnostics::Observer::proof(&app.host)?;
            app.scroll.drag_to(400.)?;
            frames(&mut o, area, 300)?;
            app.typed('z' as u16)?;
        } else {
            app.page(games, app.motion(Preset::Snappy, "settings_page"))?;
        }
        let way = frames(&mut o, area, 500)?;
        assert_eq!(app.scroll.position()?, 0.);
        let near = (way.iter().map(|px| far(px, &first) / all)).fold(f32::MAX, f32::min);
        let still = (way.iter()).filter(|px| (0.02..0.45).contains(&(far(px, &scrolled) / all)));
        eprintln!(
            "typed {typed}: nearest to its top {near}, {} fading",
            still.clone().count()
        );
        assert!(
            near > 0.3,
            "typed {typed}: the page jumped to its top, {near}"
        );
        assert!(still.count() > 0, "typed {typed}: it went at once");
    }
    // Results scrolled, one letter more: the old rows stay where they are while they fade, in a
    // layer of their own.
    app = row_app(&ui, &root, "Menu Bar")?;
    app.rebuild(None)?;
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    app.typed('a' as u16)?;
    frames(&mut o, area, 300)?;
    app.scroll.drag_to(200.)?;
    frames(&mut o, area, 300)?;
    assert!(app.scroll.position()? > 0.);
    let row = |turn: usize| view::RESULT + turn % 8 * 100_000;
    let turn = app.view.turn;
    assert!(app.host.layer(row(turn)).is_ok());
    app.typed('n' as u16)?;
    assert_eq!(app.view.turn, turn + 1);
    assert!(app.host.layer(row(turn)).is_err() && app.host.layer(row(turn + 1)).is_ok());
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// From a large picture to a small one: no row can be read on the old picture.
#[test]
fn rows_wait_for_the_large_picture_to_leave() -> Result<()> {
    let _turn = one_glass();
    let root = fixture_root("large-to-small")?;
    let ui = Ui::new_proof()?;
    let mut app = row_app(&ui, &root, "Screenshots")?;
    app.rebuild(None)?;
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    let bottom = app.frame.top - 16;
    let all = [M + CX, M + TOP, CW, 300];
    frames(&mut o, all, 300)?;
    let menu = (catalog::pages().iter().position(|p| p.name == "Menu Bar")).ok_or("page")?;
    app.page(menu, app.motion(Preset::Snappy, "settings_page"))?;
    let way = frames(&mut o, all, 800)?;
    assert!(app.frame.top + 20 < bottom, "the rows moved into its place");
    let green = |px: &[u8], x: u32, y: u32| f32::from(px[((y * CW + x) * 4 + 1) as usize]);
    // The old picture on its left edge, clear of every row; and the first words in its place.
    let edge = bottom - TOP - 12;
    let picture = |px: &Vec<u8>| green(px, 3, edge);
    let (from, to) = (picture(&way[0]), picture(way.last().ok_or("a frame")?));
    assert!((from - to).abs() > 20., "{from} to {to}");
    let words = |px: &Vec<u8>| {
        let row = |y| (16..40).map(move |x| green(px, x, y));
        (app.frame.top + 8 - TOP..bottom - TOP)
            .map(|y| row(y).fold(0., f32::max) - row(y).fold(255., f32::min))
            .fold(0., f32::max)
    };
    let last = words(way.last().ok_or("a frame")?);
    let over = (way.iter())
        .map(|px| ((picture(px) - to) / (from - to), words(px) / last))
        .filter(|(old, _)| *old > 0.35)
        .map(|(_, words)| words)
        .fold(0., f32::max);
    eprintln!("words {over} of {last} over the old picture");
    assert!(over < 0.35, "words {over} over the old picture");
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// A page change with full motion and with Windows' animations off (a remote session does that):
/// the old page's title, rows and picture are nearly gone before the new ones can be read.
#[test]
fn the_old_page_goes_before_the_new_can_be_read() -> Result<()> {
    let _turn = one_glass();
    let root = fixture_root("page-order")?;
    let ui = Ui::new_proof()?;
    // What stands out from the bare strip at the left, in groups of `wide` pixels, as far
    // as `to` pixels across.
    let ink = |px: &[u8], lines: std::ops::Range<usize>, [wide, to]: [usize; 2]| -> Vec<f32> {
        (px.as_chunks::<{ (CW as usize + 10) * 4 }>()
            .0
            .iter()
            .take(lines.end))
        .skip(lines.start)
        .flat_map(|line| {
            let off = |p: &[u8; 4]| {
                (0..3)
                    .map(|c| u32::from(p[c].abs_diff(line[c])))
                    .sum::<u32>()
            };
            (line[..to * 4].chunks_exact(wide * 4))
                .map(move |part| part.as_chunks().0.iter().map(off).sum::<u32>() as f32)
        })
        .collect()
    };
    let dot = |a: &[f32], b: &[f32]| -> f32 { a.iter().zip(b).map(|(a, b)| a * b).sum() };
    let mut late = vec![];
    for windows in [true, false] {
        for [from, to] in [
            ["Screenshots", "Menu Bar"],
            ["Menu Bar", "Island and Live Activities"],
            ["Menu Bar", "Notifications"],
        ] {
            let mut app = row_app(&ui, &root, from)?;
            app.windows = windows;
            app.rebuild(None)?;
            let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
            // From the bare strip left of the page; the lower part from the higher list's top.
            let area = [M + CX - 10, M + 16, CW + 10, 380];
            let still = frames(&mut o, area, 300)?.pop().ok_or("a frame")?;
            let old_top = app.frame.top;
            let page = (catalog::pages().iter().position(|p| p.name == to)).ok_or("page")?;
            app.page(page, app.motion(Preset::Snappy, "settings_page"))?;
            let way = frames(&mut o, area, 1000)?;
            let list = old_top.min(app.frame.top) as usize - 16;
            // Rows slide sideways, so a whole line of them counts as one; two titles stand on the
            // same lines, so theirs are taken apart, without the buttons beside them.
            for (part, lines, wide) in [
                ("title", 0..32, [2, 340]),
                ("list", list..list + 160, [CW as usize + 10; 2]),
            ] {
                let cut = |px: &[u8]| ink(px, lines.clone(), wide);
                let (old, new) = (cut(&still), cut(way.last().ok_or("a frame")?));
                let (oo, nn, on) = (dot(&old, &old), dot(&new, &new), dot(&old, &new));
                // How much of each page is in a frame: least squares over the lines.
                let share = |px: &Vec<u8>| {
                    let now = cut(px);
                    let (o, n, d) = (dot(&now, &old), dot(&now, &new), oo * nn - on * on);
                    [(o * nn - n * on) / d, (n * oo - o * on) / d]
                };
                let coming = way.iter().filter(|px| (0.1..0.9).contains(&share(px)[1]));
                assert!(coming.count() > 0, "{from} to {to}, {part}: at once");
                let over = (way.iter().map(share))
                    .filter(|[old, _]| *old > 0.1)
                    .map(|[_, new]| new)
                    .fold(0., f32::max);
                eprintln!("{from} to {to}, windows {windows}, {part}: new {over} over the old");
                if over > 0.2 {
                    late.push(format!("{from} to {to}, windows {windows}, {part}: {over}"));
                }
            }
        }
    }
    assert!(late.is_empty(), "both readable at once: {late:#?}");
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The same on every page with a preview, not only on Appearance, and the link's two wordings are
/// never drawn over each other.
#[test]
fn the_other_backdrop_fades_on_every_page() -> Result<()> {
    let _turn = one_glass();
    let root = fixture_root("backdrop-pages")?;
    let ui = Ui::new_proof()?;
    let pages = ["Screenshots", "Menu Bar", "Island and Live Activities"];
    for (page, windows) in pages.into_iter().flat_map(|p| [(p, true), (p, false)]) {
        let mut app = row_app(&ui, &root, page)?;
        app.windows = windows;
        app.rebuild(None)?;
        let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
        let tree = view::frame(app.ui, app.theme, &app.store, &app.view, false)?.tree;
        let [x, y, w, h] = tree.rect_of(PREVIEW).ok_or("a preview")?;
        // A strip of bare wallpaper low in the picture, then the whole link under it.
        let link = tree
            .rect_of(app.frame.link.ok_or("a link")?)
            .ok_or("a link")?;
        let area = [
            x + w / 2 - 30,
            y + h - 8,
            w / 2 + 30,
            link[1] + link[3] - (y + h - 8),
        ];
        let wall = |px: &Vec<u8>| f32::from(px[(area[2] as usize * 2 + 30) * 4 + 1]);
        let words = |px: &Vec<u8>| {
            let row = |y: u32| (y * area[2]) as usize..((y + 1) * area[2]) as usize;
            let ground = px[(row(link[1] - area[1]).start + 2) * 4 + 1];
            (link[1] - area[1]..area[3])
                .flat_map(row)
                .map(|i| f32::from(px[i * 4 + 1].abs_diff(ground)))
                .sum::<f32>()
        };
        let still = frames(&mut o, area, 300)?.pop().ok_or("a frame")?;
        app.view.compare = true;
        app.rebuild(Some(app.motion(Preset::Snappy, "switches")))?;
        let way = frames(&mut o, area, 600)?;
        let (from, to) = (wall(&still), wall(way.last().ok_or("a frame")?));
        assert!((to - from).abs() > 10., "{page}: {from} to {to}");
        let share = |px| (wall(px) - from) / (to - from);
        let between = way.iter().filter(|px| (0.1..0.9).contains(&share(px)));
        assert!(between.count() > 2, "{page}: the picture changed at once");
        let least = way.iter().map(words).fold(f32::MAX, f32::min);
        let share = least / words(&still);
        assert!(share < 0.35, "{page}: words over words, {share}");
    }
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// "Try dark backdrop": the wallpaper crosses over with its glass, and no label is an empty pill
/// on the way.
#[test]
fn the_other_backdrop_fades_in_with_its_labels() -> Result<()> {
    let _turn = one_glass();
    let root = fixture_root("backdrop")?;
    let ui = Ui::new_proof()?;
    let mut app = glass_app(&ui, &root)?;
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    let at = |app: &App, n: usize| -> Result<[u32; 4]> {
        let tree = view::frame(app.ui, app.theme, &app.store, &app.view, false)?.tree;
        Ok(tree.rect_of(n).ok_or("a part of the preview")?)
    };
    let picture = at(&app, preview::toned_key(0, app.theme.light))?;
    let tag = at(&app, preview::TAG)?;
    // From the label's top left corner; the picture's own strip is right of the label.
    let area = [tag[0], tag[1], tag[2] + 40, tag[3]];
    assert!(picture[0] + picture[2] > area[0] + area[2]);
    let light = |px: &[u8]| (f32::from(px[0]) + f32::from(px[1]) + f32::from(px[2])) / 3.;
    let read = |px: &Vec<u8>| {
        let wide = area[2] as usize;
        let at = |x: usize, y: usize| light(&px[(y * wide + x) * 4..]);
        let inside = (4..area[3] as usize - 4)
            .flat_map(|y| (8..tag[2] as usize - 8).map(move |x| (x, y)))
            .map(|(x, y)| at(x, y));
        let (low, high) = inside.fold((255f32, 0f32), |(a, b), v| (a.min(v), b.max(v)));
        (at(wide - 10, area[3] as usize / 2), high - low)
    };
    let still = frames(&mut o, area, 900)?;
    let from = read(still.last().ok_or("a frame")?);
    app.view.compare = !app.view.compare;
    app.rebuild(Some(app.motion(Preset::Snappy, "switches")))?;
    let way: Vec<_> = frames(&mut o, area, 700)?.iter().map(read).collect();
    let to = *way.last().ok_or("a frame")?;
    let share = |v: f32| (v - from.0) / (to.0 - from.0);
    let between = way.iter().filter(|v| (0.1..0.9).contains(&share(v.0)));
    let faint = way.iter().map(|v| v.1).fold(255., f32::min);
    eprintln!("{from:?} to {to:?}, {} frames, faintest {faint}", way.len());
    assert!((to.0 - from.0).abs() > 10.);
    assert!(between.count() > 2, "the picture changed at once");
    assert!(faint > 100., "a label without its words");
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn the_preview_percentage_follows_a_drag() -> Result<()> {
    let _turn = one_glass();
    let root = fixture_root("glass-preview")?;
    let ui = Ui::new_proof()?;
    let mut app = glass_app(&ui, &root)?;
    let tree = view::frame(app.ui, app.theme, &app.store, &app.view, false)?.tree;
    let line = tree
        .rect_of(preview::level_key(app.theme.light))
        .ok_or("preview")?;
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    let before = frames(&mut o, line, 400)?.pop().ok_or("no frame")?;
    glass_sys::tint::set_liquid(30);
    app.relight()?;
    let after = frames(&mut o, line, 400)?.pop().ok_or("no frame")?;
    assert!(before != after, "it still names the old value");
    drop(app);
    glass_sys::tint::load_levels("");
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The cards start stacked and end apart, once; a changed setting never lifts them again.
#[test]
fn the_glass_preview_lifts_apart_once() -> Result<()> {
    let root = fixture_root("glass-lift")?;
    let ui = Ui::new_proof()?;
    let mut app = row_app(&ui, &root, "General")?;
    let to = catalog::pages()
        .iter()
        .position(|p| p.name == "Appearance")
        .ok_or("page")?;
    app.windows = true;
    app.battery = false;
    let v = View {
        page: to,
        percent: 100,
        ..Default::default()
    };
    let tree = view::frame(app.ui, app.theme, &app.store, &v, false)?.tree;
    let [x, y, _, h] = tree.rect_of(preview::LAYER).ok_or("card")?;
    // Left of the glass once apart: only the wallpaper card is here, and only when it is home.
    let strip = [x + 10, y + h / 2, 12, 12];
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    app.page(to, app.motion(Preset::Snappy, "settings_page"))?;
    let lift = frames(&mut o, strip, 900)?;
    let home = lift.last().ok_or("no frame")?.clone();
    assert!(lift.iter().any(|f| *f != home), "it lifts");
    // A changed setting redraws the page and leaves the cards where they are.
    app.store.show("glass_colour", "ruby".into());
    app.rebuild(None)?;
    assert!(
        frames(&mut o, strip, 400)?.iter().all(|f| *f == home),
        "no second lift"
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The clicked name turns white for the blue pill, which only arrives after it: the dark one
/// stays under it until then.
#[test]
fn the_clicked_page_name_never_goes_blank() -> Result<()> {
    let root = fixture_root("side-label")?;
    let ui = Ui::new_proof()?;
    let store = Store::open(&root, None)?;
    let mut app = App::new(&ui, store, 0xcccccc, false, false)?;
    let to = catalog::pages().len() - 1;
    let tree = view::frame(app.ui, app.theme, &app.store, &app.view, false)?.tree;
    let name = tree.rect_of(side_id(to) + 3).ok_or("name")?;
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    // How far the darkest and the brightest pixel of the name are apart over a white window.
    let reads = |px: &Vec<u8>| {
        let light = |c: &[u8; 4]| {
            c[..3].iter().map(|&v| u32::from(v)).sum::<u32>() / 3 + 255 - u32::from(c[3])
        };
        let all: Vec<u32> = px.as_chunks().0.iter().map(light).collect();
        all.iter().max().unwrap_or(&0) - all.iter().min().unwrap_or(&0)
    };
    let rest = frames(&mut o, name, 400)?.last().map(reads).unwrap_or(0);
    let full = Motion::resolve(Preset::Snappy, "", |_| None, true, false, false);
    app.page(to, full)?;
    let mut all = frames(&mut o, name, 225)?;
    app.tick()?;
    assert!(
        app.view.riding.is_none() && app.ride.is_none(),
        "one step, no timer left"
    );
    all.extend(frames(&mut o, name, 400)?);
    let seen: Vec<u32> = all.iter().map(reads).collect();
    let least = seen.iter().min().copied().unwrap_or(0);
    assert!(
        rest > 100 && least > rest / 4,
        "{rest} at rest, then {seen:?}"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// A name the pill passes turns white exactly under it: never dark ink on the blue.
#[test]
fn names_read_under_the_gliding_pill() -> Result<()> {
    let root = fixture_root("side-ride")?;
    let ui = Ui::new_proof()?;
    let mut app = App::new(&ui, Store::open(&root, None)?, 0xcccccc, false, false)?;
    let tree = view::frame(app.ui, app.theme, &app.store, &app.view, false)?.tree;
    let to = catalog::pages().len() - 1;
    let rows: Vec<_> = (1..to)
        .filter_map(|i| Some((i, tree.rect_of(side_id(i))?, tree.rect_of(side_id(i) + 3)?)))
        .collect();
    let [x, top, w, _] = rows[0].1;
    let [_, y, _, h] = rows[rows.len() - 1].1;
    let area = [x, top, w, y + h - top];
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    frames(&mut o, area, 300)?;
    let full = Motion::resolve(Preset::Snappy, "", |_| None, true, false, false);
    let mut covered = 0;
    // There and, clicked half-way, back again.
    for (page, ms) in [(to, 90), (0, 300)] {
        app.page(page, full)?;
        for (n, px) in frames(&mut o, area, ms)?.iter().enumerate() {
            let at = |px_x: u32, px_y: u32| {
                let i = (((px_y - top) * w + px_x - x) * 4) as usize;
                [px[i], px[i + 1], px[i + 2]]
            };
            // The pill's blue (BGR of 0764c4), line by line: the pill is often between rows.
            let blue = |c: [u8; 3]| c[0] > 150 && c[1].abs_diff(100) < 30 && c[2] < 60;
            for (i, [rx, _, rw, _], [nx, ny, nw, nh]) in &rows {
                for line in (*ny..ny + nh).filter(|&line| blue(at(rx + rw - 12, line))) {
                    covered += 1;
                    let dark = (*nx..nx + nw).map(|x| at(x, line)[1]).min();
                    assert!(dark > Some(70), "frame {n} row {i} line {line}: {dark:?}");
                }
            }
        }
    }
    assert!(covered > 0, "no frame had the pill on a row");
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The plates of the glass taken apart follow the finger, and letting go changes nothing more.
#[test]
fn the_preview_plates_follow_a_drag() -> Result<()> {
    let _turn = one_glass();
    let root = fixture_root("glass-plates")?;
    let ui = Ui::new_proof()?;
    // Another test may have left the process's value anywhere.
    glass_sys::tint::set_liquid(100);
    let mut app = glass_app(&ui, &root)?;
    let tree = view::frame(app.ui, app.theme, &app.store, &app.view, false)?.tree;
    let [x, y, w, _] = tree.rect_of(preview::PLATES[0]).ok_or("plate")?;
    // Over the wallpaper, above the front card and right of the words.
    let patch = [x + w - 64, y + 8, 8, 8];
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    let mut last = vec![];
    // Nothing changed: no new frame, and the last one still shows.
    let mut now = || -> Result<Vec<u8>> {
        if let Some(px) = frames(&mut o, patch, 300)?.pop() {
            last = px;
        }
        Ok(last.clone())
    };
    let clear = now()?;
    // The real glass behind it still settles by a level or two.
    let same = |px: &[u8]| px.iter().zip(&clear).all(|(a, b)| a.abs_diff(*b) <= 5);
    let mut seen = vec![clear.clone()];
    for value in [60, 20] {
        let h = glass_slider(&app)?;
        app.slide(h, at(h, value))?;
        app.relight()?;
        seen.push(now()?);
    }
    assert!(seen[0] != seen[1] && seen[1] != seen[2], "step by step");
    // Back to 100, and the page is rebuilt before the finger is up.
    let h = glass_slider(&app)?;
    app.slide(h, at(h, 100))?;
    app.rebuild(None)?;
    assert!(same(&now()?), "a rebuild keeps no old tint");
    app.commit()?;
    assert!(same(&now()?), "nothing left to jump");
    drop(app);
    glass_sys::tint::load_levels("");
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// A row the facts bring late moves the rows under it over frames, not in one step.
#[test]
fn a_row_the_facts_bring_moves_the_others() -> Result<()> {
    let _turn = one_glass();
    let root = fixture_root("late-row")?;
    let ui = Ui::new_proof()?;
    let mut app = row_app(&ui, &root, "General")?;
    // Reduce motion moves nothing, and a remote session turns Windows' animations off.
    app.windows = true;
    app.view.bare = true;
    app.rebuild(None)?;
    let rows = |app: &App| -> Vec<[u32; 4]> {
        let page = app.frame.hits.iter().filter(|h| h.scroll);
        page.map(|h| h.r).collect()
    };
    let before = rows(&app);
    let last = *before.last().ok_or("rows")?;
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    frames(&mut o, last, 300)?;
    app.early = Some(std::thread::spawn(|| {
        vec![("keyboard_light".into(), "2".into())]
    }));
    while app.early.as_ref().is_some_and(|t| !t.is_finished()) {
        std::thread::yield_now();
    }
    app.furnish()?;
    assert!(rows(&app).len() > before.len(), "the row came");
    let way = frames(&mut o, last, 600)?;
    let end = way.last().ok_or("a frame")?;
    let moving = way.iter().filter(|px| *px != end).count();
    assert!(moving > 2, "{moving} of {} frames differ", way.len());
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The preview fades in, also when the facts come with it and the rebuild is an animated one:
/// it stood there at full strength in its first frame.
#[test]
fn the_late_preview_fades_in() -> Result<()> {
    let _turn = one_glass();
    let root = fixture_root("late-preview")?;
    let ui = Ui::new_proof()?;
    for facts in [false, true] {
        let mut app = row_app(&ui, &root, "Battery and Power")?;
        app.view.bare = true;
        app.rebuild(None)?;
        let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
        app.view.bare = false;
        let tree = view::frame(app.ui, app.theme, &app.store, &app.view, false)?.tree;
        app.view.bare = true;
        let [x, y, w, h] = tree.rect_of(PREVIEW).ok_or("preview")?;
        // Wallpaper in the middle of the left half.
        let spot = [x + w / 4, y + h / 2, 4, 4];
        let mut way = frames(&mut o, spot, 300)?;
        let empty = way.pop().ok_or("a frame")?;
        app.early = facts.then(|| std::thread::spawn(Vec::new));
        while app.early.as_ref().is_some_and(|t| !t.is_finished()) {
            std::thread::yield_now();
        }
        app.furnish()?;
        let way = frames(&mut o, spot, 600)?;
        let full = way.last().ok_or("a frame")?;
        let far = |a: &[u8], b: &[u8]| -> u32 {
            a.iter()
                .zip(b)
                .map(|(a, b)| u32::from(a.abs_diff(*b)))
                .sum()
        };
        let all = far(&empty, full);
        assert!(all > 200, "the picture shows: {all}");
        let part = |px: &Vec<u8>| (all / 10..all * 9 / 10).contains(&far(px, full));
        let fading = way.iter().filter(|px| part(px)).count();
        assert!(fading > 3, "facts {facts}: {fading} of {}", way.len());
    }
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The window opens as glass, then all its words at their place; only the picture comes after.
#[test]
fn the_window_opens_before_its_page_is_built() -> Result<()> {
    let root = fixture_root("bare-window")?;
    let ui = Ui::new_proof()?;
    let mut app = row_app(&ui, &root, "Notifications")?;
    let size = app.frame.panel_h;
    (app.view.bare, app.view.plate) = (true, true);
    app.rebuild(None)?;
    assert_eq!(app.frame.panel_h, size);
    // The very first frame is glass alone: words were most of its cost. Nothing on it can be
    // pressed yet, and the names fade in on it.
    fn words(n: &Node) -> bool {
        matches!(n.paint(), Paint::Text { .. }) || n.children().iter().any(words)
    }
    let first = view::frame(app.ui, app.theme, &app.store, &app.view, false)?;
    assert!(!words(&first.tree) && first.hits.is_empty());
    assert!(first.tree.rect_of(SIDE).is_some());
    app.tick()?;
    assert!(!app.view.plate && app.view.bare);
    assert!(app.host.layer(side_id(3)).is_ok() && !app.frame.hits.is_empty());
    assert!(app.host.layer(PREVIEW).is_err());
    let rows = |app: &App| -> Vec<_> {
        let page = app.frame.hits.iter().filter(|h| h.scroll);
        page.map(|h| (h.id, h.r)).collect()
    };
    let before = (rows(&app), app.frame.top);
    assert!(!before.0.is_empty(), "the page's rows come with the words");
    let first = view::frame(app.ui, app.theme, &app.store, &app.view, false)?.tree;
    let [x, y, _, h] = first.rect_of(SIDE).ok_or("sidebar")?;
    let mut o = glass_ui::diagnostics::Observer::proof(&app.host)?;
    let seen = frames(&mut o, [x, y, 40, h], 200)?;
    let bare = seen.last().ok_or("frame")?;
    assert!(bare.iter().any(|&v| v > 0), "the frame shows by itself");
    app.tick()?;
    assert!(!app.view.bare && app.host.layer(PREVIEW).is_ok());
    assert!(
        first.rect_of(view::BLANK).is_some(),
        "the picture's place is filled from the first frame"
    );
    assert_eq!(
        (rows(&app), app.frame.top),
        before,
        "the picture moves none"
    );
    // On every page: its place is kept at the height it will have.
    for page in 0..catalog::pages().len() {
        app.view.page = page;
        let tops = [true, false].map(|bare| {
            app.view.bare = bare;
            view::frame(app.ui, app.theme, &app.store, &app.view, false).map(|f| f.top)
        });
        let [bare, full] = tops;
        assert_eq!(bare?, full?, "{}", catalog::pages()[page].name);
    }
    // Nothing slow stands between the click and the window (`furnish` does it afterwards).
    let source = include_str!("lib.rs");
    let open = source.split("fn furnish(&mut self)").next().unwrap_or("");
    assert!(open.contains("chrome::present(self.host") && !open.contains("wallpaper_tone()"));
    // The one exception is asked for only with that glass colour.
    assert!(open.contains("== Some(\"wallpaper\")"));
    drop(app);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The plate the shell shows is the window's own first frame at its own place, and it leaves the
/// screen reads when the window asks, so the window never cuts its glass from the plate.
#[test]
fn the_plate_is_the_windows_first_frame() -> Result<()> {
    let root = fixture_root("plate")?;
    let ui = Ui::new_proof()?;
    let one = |ui| App::new(ui, Store::open(&root, None)?, 0x192033, false, true);
    let place = |app: &App| {
        let [x, y] = chrome::origin(app.host.hwnd());
        let size = app.host.layer(ROOT).and_then(|l| l.Size()).expect("root");
        (x, y, app.frame.panel_h, size)
    };
    let (mut plate, window) = (one(&ui)?, one(&ui)?);
    assert_eq!(place(&plate), place(&window));
    // It has the sidebar's words, and the window that takes its place has them in its own first
    // frame: they came a third of a second after the glass.
    fn words(n: &Node) -> bool {
        matches!(n.paint(), Paint::Text { .. }) || n.children().iter().any(words)
    }
    plate.view.plate = false;
    let first = view::frame(plate.ui, plate.theme, &plate.store, &plate.view, false)?;
    assert!(plate.view.bare && words(&first.tree));
    let source = include_str!("lib.rs");
    let body = |name: &str| source.split_once(name).map_or("", |s| s.1);
    let shell = body("\nfn plate_here(");
    let own = body("    fn arrive(&mut self)");
    for (at, wordy, shown) in [
        (shell, "app.view.plate = false;", "WINDOW.open("),
        (own, "self.view.plate = plate.is_none();", "self.behind()?"),
    ] {
        let wordy = at.find(wordy).ok_or("words")?;
        assert!(wordy < at.find(shown).ok_or("shown")?);
    }
    // Both read V1's file for what only it has: the plate showed Glow 14 px where the window has 9.
    let here = shell.split_once("\nfn fixture_root(").ok_or("end")?.0;
    let window_store = body("pub fn run(args")
        .split_once("\n#[test]")
        .ok_or("run")?
        .0;
    assert!(here.contains("v1())") && window_store.contains("open(&root, v1(), true)"));
    assert!(!plate.host.visible() && !window.host.visible());
    let hwnd = plate.host.hwnd();
    assert!(!plate::ask_aside(hwnd, true), "only a plate answers");
    // Still opening: the window waits for it, or it would cut the opening short.
    plate::hear(hwnd, false);
    assert!(!plate::ask_aside(hwnd, true) && !plate.host.capture_excluded()?);
    plate::hear(hwnd, true);
    assert!(plate::ask_aside(hwnd, true) && plate.host.capture_excluded()?);
    // The look is over: recordings see the plate again until the window stands.
    assert!(plate::ask_aside(hwnd, false) && !plate.host.capture_excluded()?);
    // A window about to stand there: no plate comes any more.
    WINDOW.announce(window.host.hwnd());
    assert!(WINDOW.arriving());
    drop((plate, window));
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// Where the time before the first glass goes, in a process that has drawn nothing yet. Hidden.
#[test]
#[ignore = "timing: run it alone"]
fn the_way_to_the_first_glass() -> Result<()> {
    let root = fixture_root("first-glass")?;
    let start = Instant::now();
    let mut last = start;
    let mut lap = |name: &str| {
        eprintln!("{name}: {:.1} ms", last.elapsed().as_secs_f32() * 1000.);
        last = Instant::now();
    };
    let ui = Ui::new()?;
    lap("graphics device");
    let store = Store::open(&root, None)?;
    lap("settings file");
    let tone = glass_ui::Tone::windows().ground();
    lap("tone");
    let mut app = App::new(&ui, store, tone, false, false)?;
    lap("a whole window");
    (app.view.bare, app.view.plate) = (true, true);
    app.rebuild(None)?;
    lap("bare glass");
    glass_ui::tone_at([200, 200, 900, 700], 2.);
    lap("a look behind");
    app.host.prepare_lens();
    lap("lens");
    drop(app);
    drop(ui);
    let again = Instant::now();
    let _ui = Ui::new()?;
    eprintln!(
        "a second device: {:.1} ms",
        again.elapsed().as_secs_f32() * 1000.
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// What is behind the window picks dark or light; the wallpaper only colours the glass.
#[test]
fn the_window_wears_the_shared_tone() -> Result<()> {
    use glass_ui::Tone;
    let root = fixture_root("window-tone")?;
    let mut store = Store::open(&root, None)?;
    store.show("glass_colour", "wallpaper".into());
    for (tone, wall) in [(Tone::Dark, 0xfafafa), (Tone::Light, 0x101010)] {
        let t = Theme::at(&store, tone.ground(), wall, 100);
        assert_eq!((t.light, t.wall), (tone == Tone::Light, wall));
        assert_eq!(t.material.wash, wall);
    }
    let was = Tone::Dark.ground();
    assert_eq!(still_tone(None, false, was), was, "it keeps the one it has");
    let light = Tone::Light;
    assert_eq!(still_tone(Some(light), false, was), light.ground());
    assert_eq!(still_tone(None, true, was), Tone::windows().ground());
    // The live window asks for it hidden, just before it shows, and nothing here reads the
    // wallpaper to choose.
    let source = include_str!("lib.rs");
    let open = source.split("fn close(&mut self)").next().unwrap_or("");
    let (before, arrive) = open.split_once("fn arrive(&mut self)").ok_or("arrive")?;
    assert!(before.contains("glass_ui::tone_at("));
    let asked = arrive.find("self.behind()?").ok_or("behind")?;
    assert!(asked < arrive.find("chrome::present(self").ok_or("present")?);
    drop(store);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
