//! Glass V2 Settings window (Phase 7 part B). `GlassV2.exe --settings` opens it on the V2 profile;
//! `--fixture` uses a throwaway profile, `--pictures <dir>` renders hidden PNGs,
//! `--exercise` drives every control on a hidden window, `--keys` lists every key.
mod apply;
mod catalog;
mod extra;
mod facts;
mod preview;
mod store;
mod view;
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
const V1: &str = r"C:\Program Files\G14 Tools\ModePicker\Glass\glass-settings.txt";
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
    velvet: Option<(
        &'static str,
        std::sync::mpsc::Receiver<std::result::Result<&'static str, &'static str>>,
    )>,
    verification: Option<std::sync::mpsc::Receiver<bool>>,
    verified: bool,
    return_query: Option<String>,
    flash_until: Option<Instant>,
    tone: u32,
    battery: bool,
    windows: bool,
    live: bool,
    warned: bool,
    /// Page row under the pointer (its fill id).
    row: Option<usize>,
}
type Result<T> = view::Result<T>;
impl<'a> App<'a> {
    fn new(ui: &'a Ui, mut store: Store, tone: u32, live: bool, visible: bool) -> Result<Self> {
        facts::fill(&mut store, live);
        let page = store
            .get("settings_page")
            .and_then(|n| catalog::pages().iter().position(|p| p.name == n))
            .unwrap_or(0);
        let view = View {
            page,
            work_h: work_h(1.),
            ..Default::default()
        };
        let theme = Theme::new(&store, tone);
        let mut frame = frame(ui, theme, &store, &view, false)?;
        let mut input = Input::default();
        // Space types into search; on a focused control it is handled in `typed`.
        input.separate_space();
        // Moves inside the page region drive the per-row hover.
        input.report_moves(true);
        let host = ui.host(
            Kind::Popup,
            &frame.tree,
            if visible { 0 } else { 100 },
            false,
        )?;
        let scroll = Scroll::attach(&host, VIEW, ROWS)?;
        let (regions, targets) = frame.regions();
        host.regions(&regions)?;
        // The host keeps the tree; holding a second copy only costs memory.
        frame.tree = Node::leaf(1, 1, Paint::Empty)?;
        if visible {
            // Window class: opens from 0.96 and clear (see `App::open`).
            host.seed(ROOT, 0.96, 0.)?;
            if live {
                host.prepare_lens();
            }
            chrome::present(host.hwnd());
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
            targets,
            pressed: None,
            keyed: None,
            mouse: false,
            window_drag: None,
            scale: 1.,
            warm: false,
            knob: None,
            admin: None,
            velvet: None,
            verification: None,
            verified: false,
            return_query: None,
            flash_until: None,
            tone,
            battery: glass_sys::status::power().is_ok_and(|p| p.ac == Some(false)),
            windows: glass_ui::windows_motion().unwrap_or(true),
            live,
            warned: false,
            row: None,
        };
        if catalog::pages()[app.view.page].name == "About" {
            app.request_admin("admin_probe");
        }
        // The first frame was drawn at 100 %; redraw previews at the window's real density.
        if app.host.scale() != 1. {
            app.rebuild(None)?;
        }
        if visible {
            let m = app.motion(Preset::Snappy, "settings_page");
            app.host.transition(ROOT, OPEN, false, m)?;
        }
        Ok(app)
    }
    /// Close: 150 ms leave fade to 0.96 with the queue pumped until the compositor reports it done, then hide.
    fn close(&mut self) -> Result<()> {
        if self.host.visible() {
            let m = self.motion(Preset::Snappy, "settings_page");
            let done = self
                .host
                .batched(|h| h.transition(ROOT, CLOSE_FX, true, m))?;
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
        let next = if self.view.hover == Some(298_001)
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
    fn rebuild(&mut self, motion: Option<Motion>) -> Result<()> {
        if self.live {
            sync_material(&self.store);
        }
        self.theme = Theme::new(&self.store, self.tone);
        self.view.percent = (self.host.scale() * 100.).round() as u32;
        self.view.work_h = work_h(self.host.scale());
        self.warned = self.store.failed.load(Ordering::Relaxed);
        // The new tree starts with clear row fills.
        self.row = None;
        let mut f = frame(self.ui, self.theme, &self.store, &self.view, self.warned)?;
        let tree = std::mem::replace(&mut f.tree, Node::leaf(1, 1, Paint::Empty)?);
        match motion {
            Some(m) => self
                .host
                .animate_tree(tree, m)
                .map_err(|e| format!("animate {e}"))?,
            None => drop(self.host.set_tree(tree)?),
        }
        let (regions, targets) = f.regions();
        self.host
            .regions(&regions)
            .map_err(|e| format!("regions {e}"))?;
        self.targets = targets;
        let rescaled = self.host.scale() != self.scale;
        self.scale = self.host.scale();
        if rescaled || (f.height, f.view) != (self.frame.height, self.frame.view) {
            let at = self.scroll.position()?;
            self.scroll.resize(&self.host, VIEW, ROWS)?;
            self.scroll.drag_to(at)?;
        }
        self.frame = f;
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
        let (Some(value), Action::Slider(key, min, max)) = (h.level(x), h.action) else {
            return Ok(());
        };
        let before = self.view.slider.replace((h.id, value));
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
        if self.store.get(key) != Some(value.to_string().as_str()) {
            self.store.set(key, &value.to_string());
        }
        if before != Some((h.id, value)) {
            let label = slider_value(self.ui, value, unit(key), self.theme.muted)?;
            if self.host.replace(h.id + 4, label).is_err() {
                // One more digit widens the label: relayout once, then follow again.
                self.rebuild(None)?;
                self.knob = None;
            }
        }
        Ok(())
    }
    fn commit(&mut self) -> Result<()> {
        if self.view.slider.take().is_some() {
            self.knob = None;
            self.rebuild(None)?;
        }
        Ok(())
    }
    fn page(&mut self, page: usize, motion: Motion) -> Result<()> {
        self.view.awake_open = false;
        self.view.release_result = None;
        let old = self.view.page;
        self.view.page = page;
        self.view.compare = false;
        if catalog::pages()[page].name == "About" && self.store.get("admin_status").is_none() {
            self.request_admin("admin_probe");
        }
        self.view.focus = None;
        self.store.set("settings_page", catalog::pages()[page].name);
        // Old rows leave (100 ms, 8 px); new rows slide 16 px in with a 30 ms stagger.
        self.view.slide = if page >= old { 1. } else { -1. };
        let built = self.rebuild(Some(motion));
        self.view.slide = 0.;
        built.map_err(|e| format!("rebuild {e}"))?;
        self.scroll.drag_to(0.).map_err(|e| format!("drag {e}"))?;
        Ok(())
    }
    /// Ends a field edit: saved, or dropped (Esc). A secret's draft is wiped either way.
    fn finish(&mut self, save: bool) -> Result<()> {
        let implicit_empty = self.view.edit.as_ref().is_some_and(|(_, row, draft)| {
            matches!(row.ctl, catalog::Ctl::Secret) && draft.trim().is_empty()
        });
        self.submit(save && !implicit_empty)
    }
    fn submit(&mut self, save: bool) -> Result<()> {
        let Some((id, row, draft)) = self.view.edit.take() else {
            return Ok(());
        };
        // Only an explicit Enter may submit an empty secret (clear credential).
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
    /// Returns false to close the window.
    fn act(&mut self, h: Hit) -> Result<bool> {
        // Anything else clicked ends the edit, keeping what was typed.
        if self.view.edit.as_ref().is_some_and(|e| e.0 != h.id) {
            self.finish(true)?;
            if self.view.edit_failed {
                return Ok(true);
            }
        }
        match h.action {
            Action::Edit(_) if self.view.edit.is_some() => {}
            Action::Edit(row) => {
                self.view.edit = Some((h.id, row, extra::draft(&self.store, row)));
                self.view.focus = Some(h.id);
                self.rebuild(Some(self.motion(Preset::Snappy, "buttons")))?;
            }
            Action::Close => return Ok(false),
            Action::Page(i) => {
                self.return_query = None;
                let searching = !self.view.query.is_empty();
                self.view.query.clear();
                self.view.field = false;
                if i != self.view.page || searching {
                    self.page(i, self.motion(Preset::Snappy, "settings_page"))?;
                }
            }
            Action::Field => {
                if self.view.query.is_empty()
                    && let Some(q) = self.return_query.take()
                {
                    self.view.query = q;
                    self.scroll.drag_to(0.)?;
                }
                self.view.field = true;
                self.rebuild(Some(self.motion(Preset::Snappy, "settings_page")))?;
            }
            Action::Clear => {
                self.view.query.clear();
                self.rebuild(Some(self.motion(Preset::Snappy, "settings_page")))?;
                self.scroll.drag_to(0.)?;
            }
            Action::Set("bar_island_look", value) => {
                let old = self.store.get("bar_island_look").unwrap_or("default");
                self.view.island_preview = (old != value).then_some(value);
                self.rebuild(Some(self.motion(Preset::Snappy, "switches")))?;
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
            Action::Set(key, value) => {
                self.view.awake_open = false;
                self.store.set(key, value);
                // Same-material fills crossfade inside animate_tree; the pill glides by FLIP.
                let id = if key == "glass_colour" {
                    "glass_colour"
                } else {
                    "switches"
                };
                self.rebuild(Some(self.motion(Preset::Default, id)))?;
            }
            Action::Toggle(key, def, check) => {
                let on = !self.store.on(key, def);
                self.store.set(key, if on { "1" } else { "0" });
                if self.live {
                    apply::changed(key, on);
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
                    "cc_layout" => self.store.set("cc_layout", ""),
                    "open_folder" if self.live => {
                        if let Some(dir) = profile() {
                            let _ = std::process::Command::new("explorer.exe")
                                .arg(Store::dir(&dir))
                                .spawn();
                        }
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
                self.page(f.page, self.motion(Preset::Snappy, "settings_page"))?;
            }
            Action::Open(f) => {
                self.return_query = Some(std::mem::take(&mut self.view.query));
                self.view.field = false;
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
                    // page() just reset the scroll to the top.
                    self.scroll_to(top, bottom, Some(0.))?;
                }
            }
        }
        Ok(true)
    }
    /// Keys into the field being edited: Enter saves, Backspace, Ctrl+V pastes.
    fn edit_key(&mut self, c: u16) -> Result<bool> {
        let Some((_, row, draft)) = self.view.edit.as_mut() else {
            return Ok(false);
        };
        match (c, char::from_u32(c.into())) {
            (13, _) => return self.submit(true).map(|_| true),
            (8, _) => drop(draft.pop()),
            (22, _) => {
                if let Some(text) = glass_sys::lyrics_paste::read() {
                    let one = text.lines().map(str::trim).filter(|l| !l.is_empty());
                    let one: Vec<&str> = one.collect();
                    draft.push_str(&if matches!(row.ctl, catalog::Ctl::List(_)) {
                        one.join("; ")
                    } else {
                        one.concat()
                    });
                }
            }
            (_, Some(ch)) if !ch.is_control() => draft.push(ch),
            _ => return Ok(true),
        }
        // shortcut: no caret movement or selection; Backspace and retyping only.
        if draft.chars().count() > 4096 {
            *draft = draft.chars().take(4096).collect();
        }
        self.rebuild(None)?;
        Ok(true)
    }
    fn typed(&mut self, c: u16) -> Result<bool> {
        if self.edit_key(c)? {
            return Ok(true);
        }
        if c == 11 {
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
            (8, _) => drop(self.view.query.pop()),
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
                let now: u32 = self
                    .store
                    .get(key)
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(min);
                let next = if ch == '-' {
                    now.saturating_sub(1)
                } else {
                    now.saturating_add(1)
                }
                .clamp(min, max);
                self.store.set(key, &next.to_string());
                self.rebuild(None)?;
                return Ok(true);
            }
            (_, Some(ch)) if !ch.is_control() && self.view.query.chars().count() < 40 => {
                self.view.query.push(ch)
            }
            _ => return Ok(true),
        }
        self.view.field = true;
        self.view.focus = None;
        self.rebuild(Some(self.motion(Preset::Snappy, "settings_page")))?;
        self.scroll.drag_to(0.)?;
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
                    // Enter while searching opens the top result, whatever has focus.
                    if !self.view.query.trim().is_empty() {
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
            }
            Event::Move(_) => self.row_hover()?,
            Event::Character(c) => return self.typed(c),
            Event::Focus(id) if id == CONTENT || id == DRAG => chrome::tab(self.host.hwnd()),
            Event::Focus(id) => {
                if self.view.edit.as_ref().is_some_and(|e| e.0 != id) {
                    self.finish(true)?;
                    if self.view.edit_failed {
                        return Ok(true);
                    }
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
                if self.host.visible()
                    && self.view.query.is_empty()
                    && let Some(q) = self.return_query.take()
                {
                    self.view.query = q;
                    self.view.field = true;
                    self.view.flash = None;
                    self.flash_until = None;
                    self.rebuild(Some(self.motion(Preset::Snappy, "settings_page")))?;
                    self.scroll.drag_to(0.)?;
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
        // A Windows confirmation can remain open indefinitely. Poll both background
        // jobs without holding back save warnings or keyboard search feedback.
        let mut wait = Duration::from_secs(2);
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
            self.rebuild(None)?;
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
            drop(frame(self.ui, self.theme, &self.store, &v, false)?);
        }
        Ok(if self.warned {
            wait.min(Duration::from_millis(500))
        } else {
            wait
        })
    }
}
fn profile() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("GlassV2"))
}
fn sync_material(store: &Store) {
    use glass_sys::tint;
    let depth = store
        .get("glass_lens_strength")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(75)
        .clamp(1, 100) as u8;
    tint::preview_lens_with_sample(
        if store.on("glass_lens_big", false) {
            depth
        } else {
            0
        },
        store.on("glass_lens_sample", false),
    );
    tint::set_glass_level(Some(tint::Surface::Menus), Some(Theme::menu_level(store)));
}
fn open(root: &Path, v1: Option<&Path>, live: bool) -> Result<()> {
    let ui = Ui::new()?;
    let store = Store::open(root, v1)?;
    let tone = if live {
        sync_material(&store);
        glass_sys::preview::wallpaper_tone().unwrap_or(0x182233)
    } else {
        0xc9d6e8
    };
    let changed = Arc::new(AtomicBool::new(false));
    let flag = changed.clone();
    let wake = glass_sys::preview::wake();
    let _watch = glass_sys::preview::Changes::new(&Store::dir(root), move || {
        flag.store(true, Ordering::Relaxed);
        wake()
    })?;
    let mut app = App::new(&ui, store, tone, live, true)?;
    chrome::ask_on_close(app.host.hwnd());
    let mut epoch = glass_ui::preferences_epoch();
    loop {
        let event = Input::pump(&mut [(&mut app.input, &mut app.host, &app.targets)])?;
        app.key_up(false)?;
        if chrome::close_asked() {
            app.finish(true)?;
            if app.view.edit_failed {
                continue;
            }
            break;
        }
        // During a slider drag the flag waits, so the reload still happens afterwards.
        if app.view.slider.is_none() && changed.swap(false, Ordering::Relaxed) && app.store.reload()
        {
            app.rebuild(None)?;
        }
        if app.host.scale() != app.scale {
            app.rebuild(None)?;
        }
        if glass_ui::preferences_epoch() != epoch {
            epoch = glass_ui::preferences_epoch();
            if live {
                app.tone = glass_sys::preview::wallpaper_tone().unwrap_or(app.tone);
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
        let wait = app.tick()?;
        Input::wait_events(Some(&app.host), &[], wait)?;
    }
    // Leaves on its exit, then hides; the last writes finish while the store drops.
    app.close()?;
    drop(app);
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
        slider: Some((slider, 64)),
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
    for (name, colour, material, wall) in [
        ("bright-ocean", "ocean", "liquid", walls[0].1),
        ("dark-ocean", "ocean", "liquid", walls[1].1),
        ("dark-rose-frosted", "rose", "frosted", walls[1].1),
        ("bright-mint-frosted", "mint", "frosted", walls[0].1),
    ] {
        s.set("glass_colour", colour);
        s.set("glass_material", material);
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
        app.event(Event::Wheel(VIEW, delta))?;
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
            let root = profile().ok_or("no profile")?;
            // The full one-time V1 import first: this window's own import keeps only its page
            // keys, which would leave out apps_*, reminders and others the shell reads.
            let _ = glass_core::shared();
            let v1 = Path::new(V1);
            let previous = glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
            let result = open(&root, v1.is_file().then_some(v1), true);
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
