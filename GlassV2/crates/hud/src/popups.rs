//! Production only: Windows' own hardware popup and G-Helper's popup give way to this HUD
//! (V1's way: an empty window region, so a held key never flashes it). Explorer keeps one
//! popup window for its whole life, so it is found at start and kept empty for the whole run
//! (set ahead, no first frame shows); new ones are emptied when created. A popup that shows
//! while this HUD shows nothing (airplane mode, a key at its limit) gets its area back until
//! it hides. Every region change runs on a worker, so a hung Explorer can't hang the HUD; the
//! area comes back in an exclusive-fullscreen game, on drop (normal exit, error or panic), and
//! at the next start (a killed process). G-Helper runs as admin, so Windows refuses this process
//! its window: ModePicker's admin helper empties that one, from the start of the run (see
//! `Areas::sync`). Without the helper G-Helper's popup shows and this HUD's stays back.
use crate::logic::{self, Osd, Popup};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::{
        CreateRectRgn, DeleteObject, GetMonitorInfoW, GetWindowRgnBox, MONITOR_DEFAULTTOPRIMARY,
        MONITORINFO, MonitorFromWindow, SetWindowRgn,
    },
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

enum Cmd {
    /// A popup created (None) or shown (Some: when).
    Seen(isize, u32, Osd, Option<Instant>),
    /// Shown but not a popup after all (placed somewhere a popup never is).
    Forget(isize),
    Destroyed(isize),
    Hidden(isize),
    Changed(Instant, logic::Kind),
    Game(bool),
    Stop(Sender<()>),
}
thread_local! {
    static TX: RefCell<Option<Sender<Cmd>>> = const { RefCell::new(None) };
}

fn class_and_title(h: HWND) -> (String, String) {
    let mut class = [0u16; 128];
    let mut title = [0u16; 64];
    // SAFETY: a borrowed window handle and stack buffers. GetWindowTextW on another
    // process's window reads the stored text (no message is sent), so it can't hang.
    let (c, t) = unsafe { (GetClassNameW(h, &mut class), GetWindowTextW(h, &mut title)) };
    (
        String::from_utf16_lossy(&class[..c.max(0) as usize]),
        String::from_utf16_lossy(&title[..t.max(0) as usize]),
    )
}
fn ex_style(h: HWND) -> u32 {
    // SAFETY: a plain read of a borrowed window's style.
    unsafe { GetWindowLongW(h, GWL_EXSTYLE) as u32 }
}
fn monitor(h: HWND) -> [i32; 4] {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: a borrowed window handle and a stack output.
    let r = unsafe {
        let ok = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY), &mut info);
        if ok.as_bool() {
            info.rcMonitor
        } else {
            RECT {
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
                ..Default::default()
            }
        }
    };
    [r.left, r.top, r.right, r.bottom]
}
/// The region's kind: 0 none (ERROR), 1 empty (NULLREGION), 2+ a real one.
fn region_kind(h: HWND) -> i32 {
    let mut r = RECT::default();
    // SAFETY: a borrowed handle and a stack output; reads the region's kind only.
    unsafe { GetWindowRgnBox(h, &mut r) }.0
}
/// Worker only: SetWindowRgn on another process's window can wait for that process.
fn region(h: isize, empty: bool) {
    let h = HWND(h as _);
    // SAFETY: SetWindowRgn owns the region on success; it is freed here on failure.
    unsafe {
        // Already so: nothing redrawn (a show re-sends what the window has).
        if !IsWindow(Some(h)).as_bool() || (region_kind(h) == 1) == empty {
            return;
        }
        if !empty {
            SetWindowRgn(h, None, true);
            return;
        }
        let r = CreateRectRgn(0, 0, 0, 0);
        if !r.is_invalid() && SetWindowRgn(h, Some(r), true) == 0 {
            let _ = DeleteObject(r.into());
        }
    }
}
/// None: not of a popup's class at all. Some(None): of that class, but not a popup.
fn classify(h: HWND) -> Option<Option<Osd>> {
    let (class, title) = class_and_title(h);
    if !class.starts_with("XamlExplorerHostIslandWindow") && !class.starts_with("WindowsForms10.") {
        return None;
    }
    let mut r = RECT::default();
    // SAFETY: a borrowed window handle and a stack output.
    let placed = unsafe { GetWindowRect(h, &mut r) }.is_ok();
    let rect = placed.then_some([r.left, r.top, r.right, r.bottom]);
    let exe = crate::sys::exe_of(h);
    Some(logic::osd(
        &class,
        &title,
        &exe,
        ex_style(h),
        rect,
        monitor(h),
    ))
}
unsafe extern "system" fn event(
    _: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    // Only whole windows (not carets, cursors or child objects), before any other work.
    if object != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || h.is_invalid() {
        return;
    }
    // A panic must not cross into Windows (it would abort the process).
    let _ = std::panic::catch_unwind(|| {
        // DESTROY often arrives after the window is no longer queryable.
        if event == EVENT_OBJECT_DESTROY {
            TX.with(|tx| {
                if let Ok(tx) = tx.try_borrow()
                    && let Some(tx) = tx.as_ref()
                {
                    let _ = tx.send(Cmd::Destroyed(h.0 as isize));
                }
            });
            return;
        }
        let Some(which) = classify(h) else { return };
        let at = Instant::now();
        let id = h.0 as isize;
        let cmd = match (event, which) {
            (EVENT_OBJECT_HIDE, Some(_)) => Cmd::Hidden(id),
            (EVENT_OBJECT_CREATE, Some(source)) => Cmd::Seen(id, owner(id), source, None),
            (EVENT_OBJECT_SHOW, Some(source)) => Cmd::Seen(id, owner(id), source, Some(at)),
            (EVENT_OBJECT_SHOW, None) => Cmd::Forget(id),
            _ => return,
        };
        TX.with(|tx| {
            if let Ok(tx) = tx.try_borrow()
                && let Some(tx) = tx.as_ref()
            {
                let _ = tx.send(cmd);
            }
        });
    });
}

/// Every popup that exists now, also one a killed run left empty wherever it is. FindWindowExW,
/// not EnumWindows: Explorer's popup lives in a higher z-band, which EnumWindows skips.
fn sweep() -> Vec<isize> {
    let mut found = vec![];
    let mut after = None;
    // SAFETY: a plain walk of the top-level windows; each handle is only read.
    while let Ok(h) = unsafe { FindWindowExW(None, after, None, None) } {
        after = Some(h);
        let (class, title) = class_and_title(h);
        if !class.starts_with("XamlExplorerHostIslandWindow")
            && !class.starts_with("WindowsForms10.")
        {
            continue;
        }
        let (exe, ex) = (crate::sys::exe_of(h), ex_style(h));
        let stale = logic::stale_blank(&class, &title, &exe, ex, region_kind(h));
        if stale || classify(h).flatten().is_some() {
            found.push(h.0 as isize);
        }
    }
    found
}

#[derive(Default)]
struct Track {
    owner: u32,
    /// G-Helper's popup, not Windows'.
    theirs: bool,
    /// When it last showed, while it is up.
    shown: Option<Instant>,
    /// Limited retries while the producer lays out the popup after SHOW.
    retry: usize,
    /// The 0.6 s check for that show is done.
    checked: bool,
    /// Showing a notice this HUD has no look for: its area is back until it hides.
    lent: bool,
    matched_key: bool,
}
impl Track {
    fn match_key(&mut self, at: Instant) -> bool {
        if !self.lent
            && self
                .shown
                .is_some_and(|s| s <= at + logic::OSD_CHECK && at <= s + logic::OSD_CHECK)
        {
            self.matched_key = true;
        }
        self.matched_key
    }
}
fn owner(h: isize) -> u32 {
    let mut pid = 0;
    // SAFETY: the output is a stack DWORD; a destroyed HWND leaves pid zero.
    unsafe {
        GetWindowThreadProcessId(HWND(h as _), Some(&mut pid));
    }
    pid
}

/// Tells the installed helper to keep G-Helper's popup empty, or to give its area back. Just two
/// fixed messages: never invoke UAC, launch a process, wait for a reply or send a window handle.
/// False: not delivered. Without a helper nothing is left to give back.
fn ask_helper(empty: bool) -> bool {
    use std::io::Write;
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::{
        Security::{Authorization::ConvertSidToStringSidW, *},
        Storage::FileSystem::{SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT},
        System::Threading::*,
    };
    fn name() -> Option<String> {
        // SAFETY: query our own token into aligned storage, free both resources.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
            let mut buf = [0u64; 64];
            let mut used = 0;
            let ok = GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                size_of_val(&buf) as u32,
                &mut used,
            );
            let _ = CloseHandle(token);
            ok.ok()?;
            let user = &*buf.as_ptr().cast::<TOKEN_USER>();
            let mut sid = windows::core::PWSTR::null();
            ConvertSidToStringSidW(user.User.Sid, &mut sid).ok()?;
            let own = sid.to_string().ok();
            let _ = LocalFree(Some(HLOCAL(sid.0.cast())));
            Some(format!(r"\\.\pipe\GlassV2.ModePicker.Helper.{}", own?))
        }
    }
    let Some(pipe) = name() else { return false };
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags((SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION).0)
        .open(pipe);
    let mut f = match opened {
        Ok(f) => f,
        Err(e) => return !empty && e.kind() == std::io::ErrorKind::NotFound,
    };
    f.write_all(if empty {
        b"hud-mask\n"
    } else {
        b"hud-restore\n"
    })
    .is_ok()
}
/// Revalidate after queueing and on every restore, including abnormal shutdown.
/// A previously blank Explorer popup may have moved off its anchor.
fn change_region(id: isize, pid: u32, empty: bool) {
    let h = HWND(id as _);
    if pid == 0 || owner(id) != pid {
        return;
    }
    let valid = classify(h).flatten().is_some()
        || (!empty && {
            let (class, title) = class_and_title(h);
            logic::stale_blank(
                &class,
                &title,
                &crate::sys::exe_of(h),
                ex_style(h),
                region_kind(h),
            )
        });
    if valid && owner(id) == pid {
        region(id, empty);
    }
}
/// The popups' areas for one run (production only; Watch mode never gets here).
#[derive(Default)]
struct Areas {
    fallback: Option<Box<dyn Fn(Instant, bool) + Send>>,
    #[cfg(test)]
    test_region: Option<fn(isize, bool)>,
    /// The way to the admin helper; None (tests, Watch): nobody is asked.
    ask: Option<fn(bool) -> bool>,
    /// The helper was asked to keep G-Helper's popup empty.
    asked: bool,
    /// When to say "give it back" again, after it could not be delivered.
    again: Option<Instant>,
    /// How many times it was said again since.
    tries: u32,
    tracked: HashMap<isize, Track>,
    changed: Option<Instant>,
    key_probe: Option<(Instant, usize)>,
    /// G-Helper's popup kept its area last time (it runs as admin and no helper emptied it): only
    /// then is a key's own pill held back until that popup had its chance to show.
    refused: bool,
    game: bool,
}
impl Areas {
    fn apply(&mut self, h: isize) {
        let Some(t) = self.tracked.get(&h) else {
            return;
        };
        let empty = logic::blank(true, self.game) == Popup::Blank && !t.lent;
        let theirs = t.theirs;
        self.set_region(h, t.owner, empty);
        if !theirs {
            return;
        }
        let window = HWND(h as _);
        let kept = || {
            // SAFETY: a plain check of a borrowed handle.
            unsafe { IsWindow(Some(window)) }.as_bool() && (region_kind(window) == 1) != empty
        };
        if !kept() {
            return self.sync();
        }
        // Refused here: the helper does it. Asked again even if it was: it may have restarted.
        if self.tell(empty) {
            // Read back the real area instead of trusting an answer. Always the region worker.
            for _ in 0..15 {
                if !kept() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
    /// The helper keeps G-Helper's popup empty from before it shows, except in an exclusive game
    /// and while a notice this HUD has no look for is up.
    fn sync(&mut self) {
        let lent = self.tracked.values().any(|t| t.theirs && t.lent);
        let on = logic::helper_blanks(self.game, lent);
        if on != self.asked {
            self.tell(on);
        }
    }
    fn tell(&mut self, on: bool) -> bool {
        let Some(ask) = self.ask else { return false };
        let told = ask(on);
        if told {
            self.asked = on;
        }
        // "On" is asked again at the popup's next show; its area must come back without one.
        // Each wait doubles and it ends after a minute; the next popup starts over.
        let retry = !on && !told && self.tries < 8;
        self.again = retry.then(|| Instant::now() + Duration::from_millis(250) * (1 << self.tries));
        self.tries = if retry { self.tries + 1 } else { 0 };
        told
    }
    // An elevated helper may reject a region change. Verify before handing
    // this one press back. Keep the worker off the UI thread and never
    // suppress a future press merely because G-Helper is running.
    fn verify_key(&mut self, id: isize, at: Instant) {
        let Some(report) = &self.fallback else { return };
        let Some(t) = self.tracked.get_mut(&id) else {
            return;
        };
        let h = HWND(id as _);
        if !self.game && t.matched_key && !t.lent && owner(id)==t.owner
            && matches!(classify(h),Some(Some(Osd::Helper)))
            // SAFETY: read-only queries on the classified helper popup.
            && unsafe { IsWindowVisible(h) }.as_bool()
        {
            t.lent = region_kind(h) != 1;
            self.refused = t.lent;
            report(at, t.lent);
            // Theirs shows now: a helper that is only late must not empty it after all.
            self.sync();
        }
    }
    fn set_region(&self, h: isize, pid: u32, empty: bool) {
        #[cfg(test)]
        if let Some(set) = self.test_region {
            set(h, empty);
            return;
        }
        change_region(h, pid, empty);
    }
    fn cmd(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Seen(h, pid, source, shown) => {
                if pid == 0 || owner(h) != pid {
                    return;
                }
                let t = self.tracked.entry(h).or_default();
                *t = Track {
                    owner: pid,
                    theirs: source == Osd::Helper,
                    shown,
                    ..Track::default()
                };
                // SHOW can arrive after the last probe, or replace a match the
                // worker has already made. Use its event time and source directly.
                if source == Osd::Helper
                    && let Some((at, _)) = self.key_probe
                {
                    t.match_key(at);
                }
                self.apply(h);
                if source == Osd::Helper
                    && let Some((at, _)) = self.key_probe
                {
                    self.verify_key(h, at);
                }
            }
            Cmd::Forget(h) => {
                if let Some(t) = self.tracked.remove(&h) {
                    self.set_region(h, t.owner, false);
                }
            }
            Cmd::Destroyed(h) => {
                if self.tracked.remove(&h).is_some_and(|t| t.theirs) {
                    self.sync();
                }
            }
            Cmd::Hidden(h) => {
                if let Some(t) = self.tracked.get_mut(&h) {
                    let was_lent = t.lent;
                    *t = Track {
                        owner: t.owner,
                        theirs: t.theirs,
                        ..Track::default()
                    };
                    if was_lent {
                        self.apply(h);
                    }
                }
            }
            Cmd::Changed(at, kind) => {
                self.changed = Some(at);
                if !self.game {
                    if kind.ghelper_key() {
                        self.key_probe = Some((at, 0));
                        self.find_helper(at, Some(at));
                        if let Some(report) = &self.fallback
                            && answer_now(self.refused, helper_running)
                        {
                            report(at, false);
                        }
                    } else {
                        // A later hardware action owns its own popup. Never
                        // let an old key's probe adopt the next helper window.
                        self.key_probe = None;
                        self.find_helper(at, None);
                    }
                }
                let back: Vec<isize> = (self.tracked.iter_mut())
                    .filter(|(_, t)| {
                        !(t.lent && t.matched_key)
                            && t.shown.is_some_and(|s| logic::handled(Some(at), s))
                    })
                    .map(|(h, t)| {
                        t.lent = false;
                        *h
                    })
                    .collect();
                for h in back {
                    self.apply(h);
                }
            }
            Cmd::Game(game) if game != self.game => {
                self.game = game;
                self.key_probe = None;
                // SAFETY: plain checks of borrowed handles.
                self.tracked
                    .retain(|h, _| unsafe { IsWindow(Some(HWND(*h as _))) }.as_bool());
                for h in self.tracked.keys().copied().collect::<Vec<_>>() {
                    self.apply(h);
                }
                self.sync();
            }
            Cmd::Game(_) | Cmd::Stop(_) => {}
        }
    }
    // The mic endpoint can change before G-Helper creates its layered window
    // (340 ms observed). SHOW may arrive before the caption. Retry only the
    // named OSD, only after a real key's change, and never beyond 600 ms.
    const KEY_PROBE_MS: [u64; 5] = [60, 200, 380, 550, 600];
    fn probe_due(&self) -> Option<Instant> {
        let (at, index) = self.key_probe?;
        Some(at + Duration::from_millis(*Self::KEY_PROBE_MS.get(index)?))
    }
    fn find_helper(&mut self, now: Instant, mic: Option<Instant>) {
        #[cfg(test)]
        if self.test_region.is_some() {
            return;
        }
        // SAFETY: top-level lookup by fixed name. Check class, executable,
        // exact name and visibility again before tracking the borrowed HWND.
        let helper =
            unsafe { FindWindowExW(None, None, None, windows::core::w!("FloatingNativeWindow")) };
        if let Ok(h) = helper
            && matches!(classify(h), Some(Some(Osd::Helper)))
            // SAFETY: read-only query of the classified handle.
            && unsafe { IsWindowVisible(h) }.as_bool()
        {
            let id = h.0 as isize;
            let t = self.tracked.entry(id).or_default();
            if t.shown.is_none() {
                *t = Track {
                    owner: owner(id),
                    theirs: true,
                    shown: Some(now),
                    ..Track::default()
                };
            }
            if mic.is_some_and(|at| now == at) && t.matched_key && t.lent {
                // Rapid second press reuses the same visible helper HWND.
                t.lent = false;
                t.shown = mic;
            }
            if let Some(at) = mic
                && t.match_key(at)
            {
                self.apply(id);
                self.verify_key(id, at);
            }
        }
    }
    // Explorer and G-Helper may replace an empty region when composing their
    // first frames. Don't wait for the fallback deadline or poll while idle.
    const RETRY_MS: [u64; 3] = [8, 32, 96];
    fn deadline(t: &Track, shown: Instant) -> Instant {
        shown
            + Self::RETRY_MS
                .get(t.retry)
                .copied()
                .map_or(logic::OSD_CHECK, Duration::from_millis)
    }
    fn next(&self) -> Option<Instant> {
        (self.tracked.values())
            .filter(|t| !t.checked)
            .filter_map(|t| t.shown.map(|s| Self::deadline(t, s)))
            .chain(self.probe_due())
            .chain(self.again)
            .min()
    }
    fn checks(&mut self, now: Instant) {
        if self.again.is_some_and(|at| now >= at) {
            self.again = None;
            self.sync();
        }
        if let Some((at, _)) = self.key_probe
            && self.probe_due().is_some_and(|due| now >= due)
        {
            let elapsed = now.saturating_duration_since(at);
            let next =
                Self::KEY_PROBE_MS.partition_point(|&ms| Duration::from_millis(ms) <= elapsed);
            // Keep the timestamp for already queued SHOW events. An exhausted
            // cursor has no next deadline, and match_key enforces the time bound.
            self.key_probe = Some((at, next));
            if elapsed <= logic::OSD_CHECK && !self.game {
                self.find_helper(now, Some(at));
            }
        }
        let changed = self.changed;
        let lend: Vec<isize> = (self.tracked.iter_mut())
            .filter_map(|(h, t)| {
                let shown = t
                    .shown
                    .filter(|s| !t.checked && now >= Self::deadline(t, *s))?;
                if now < shown + logic::OSD_CHECK {
                    while t.retry < Self::RETRY_MS.len() && now >= Self::deadline(t, shown) {
                        t.retry += 1;
                    }
                    return (!self.game && classify(HWND(*h as _)).flatten().is_some())
                        .then_some(*h);
                }
                t.checked = true;
                t.lent |= !t.matched_key && !logic::handled(changed, shown);
                // Explorer can reset its region after SHOW. Recheck even on a handled
                // key. apply is a no-op when the region is already correct.
                Some(*h)
            })
            .collect();
        for h in lend {
            self.apply(h);
        }
    }
    /// Every area back (exit, error, panic).
    fn restore_all(&mut self) {
        for (h, t) in std::mem::take(&mut self.tracked) {
            self.set_region(h, t.owner, false);
        }
        if self.asked {
            // Not delivered: the helper gives it back itself once this process has ended.
            self.tell(false);
        }
    }
}

/// Our own pill at once, unless G-Helper's popup once kept its area and it still runs.
fn answer_now(refused: bool, helper: impl FnOnce() -> bool) -> bool {
    !refused || !helper()
}
// Only on a real mic or keyboard-light change, off the HUD thread. With no helper installed
// there is no reason to wait for the delayed-show deadline.
fn helper_running() -> bool {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    // SAFETY: local fixed-size record, initialized size and one owned snapshot.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return true;
        };
        let mut p = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut p);
        let mut found = more.is_err();
        while more.is_ok() {
            if p.szExeFile[11] == 0
                && p.szExeFile[..11]
                    .iter()
                    .zip(b"ghelper.exe")
                    .all(|(&c, b)| c < 128 && (c as u8).eq_ignore_ascii_case(b))
            {
                found = true;
                break;
            }
            more = Process32NextW(snapshot, &mut p);
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

fn worker(rx: Receiver<Cmd>, live: bool, fallback: impl Fn(Instant, bool) + Send + 'static) {
    if !live {
        // Watch: the hooks' cost only; nothing is changed.
        while let Ok(cmd) = rx.recv() {
            if let Cmd::Stop(ack) = cmd {
                let _ = ack.send(());
                return;
            }
        }
        return;
    }
    let mut p = Areas {
        fallback: Some(Box::new(fallback)),
        ask: Some(ask_helper),
        ..Areas::default()
    };
    // Found now and emptied ahead: Explorer's popup is never created again while it runs.
    for h in sweep() {
        p.tracked.insert(
            h,
            Track {
                owner: owner(h),
                theirs: class_and_title(HWND(h as _))
                    .0
                    .starts_with("WindowsForms10."),
                ..Track::default()
            },
        );
        p.apply(h);
    }
    p.sync();
    serve(p, rx);
}
fn serve(mut p: Areas, rx: Receiver<Cmd>) {
    loop {
        let cmd = match p.next() {
            Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match cmd {
            Ok(Cmd::Stop(ack)) => {
                p.restore_all();
                let _ = ack.send(());
                return;
            }
            Ok(cmd) => p.cmd(cmd),
            Err(RecvTimeoutError::Timeout) => p.checks(Instant::now()),
            Err(RecvTimeoutError::Disconnected) => return p.restore_all(),
        }
    }
}

pub enum Mode {
    /// Preview: nothing installed (V1 owns the popups).
    Off,
    /// --perf --rest --live: the hooks run and classify, nothing is changed (cost only).
    Watch,
    /// Production.
    Live,
}
/// Owns the hooks and the worker; dropping it gives every popup its area back.
pub struct Popups {
    hooks: [HWINEVENTHOOK; 2],
    tx: Sender<Cmd>,
    game: std::cell::Cell<Option<bool>>,
}
impl Popups {
    pub fn start(mode: Mode, fallback: impl Fn(Instant, bool) + Send + 'static) -> Option<Self> {
        let live = match mode {
            Mode::Off => return None,
            Mode::Watch => false,
            Mode::Live => true,
        };
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("p7-hud-popups".into())
            .spawn(move || worker(rx, live, fallback))
            .ok()?;
        TX.set(Some(tx.clone()));
        // Remove stale handles on destroy even when their classes cannot be read.
        let hook = |first, last| {
            // SAFETY: an out-of-context hook delivered through this thread's message pump.
            unsafe {
                SetWinEventHook(
                    first,
                    last,
                    None,
                    Some(event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            }
        };
        Some(Self {
            hooks: [
                hook(EVENT_OBJECT_CREATE, EVENT_OBJECT_DESTROY),
                hook(EVENT_OBJECT_SHOW, EVENT_OBJECT_HIDE),
            ],
            tx,
            game: None.into(),
        })
    }
    /// This HUD showed a change: a popup showing then stays empty.
    pub fn changed(&self, at: Instant, kind: logic::Kind) {
        let _ = self.tx.send(Cmd::Changed(at, kind));
    }
    /// An exclusive-fullscreen game holds the screen (the popups get their areas back).
    pub fn game(&self, exclusive_game: bool) {
        if self.game.replace(Some(exclusive_game)) != Some(exclusive_game) {
            let _ = self.tx.send(Cmd::Game(exclusive_game));
        }
    }
}
impl Drop for Popups {
    fn drop(&mut self) {
        for h in self.hooks {
            // SAFETY: our own hook handles.
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
        TX.set(None);
        let (ack, done) = mpsc::channel();
        if self.tx.send(Cmd::Stop(ack)).is_ok() {
            // Bounded: a hung Explorer must not keep this process alive.
            let _ = done.recv_timeout(Duration::from_secs(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A real top-level window of this process (no hooks, no other app touched).
    fn window() -> isize {
        // SAFETY: a hidden STATIC window owned by this test thread, destroyed by the caller.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                windows::core::w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                100,
                40,
                None,
                None,
                None,
                None,
            )
            .expect("test window")
            .0 as isize
        }
    }
    fn kind(h: isize) -> i32 {
        region_kind(HWND(h as _))
    }
    #[test]
    fn helper_may_show_before_the_endpoint_callback() {
        let at = Instant::now();
        for (ms, expected) in [(0, true), (300, true), (600, true), (601, false)] {
            let mut track = Track {
                shown: Some(at),
                ..Track::default()
            };
            assert_eq!(track.match_key(at + Duration::from_millis(ms)), expected);
        }
    }
    #[test]
    fn helper_show_survives_probe_deadline_and_only_for_mic() {
        let at = Instant::now();
        let mut p = Areas {
            test_region: Some(region),
            ..Areas::default()
        };
        let h = window();
        p.cmd(Cmd::Changed(at, logic::Kind::Mic));
        p.checks(at + logic::OSD_CHECK);
        assert!(p.next().is_none());
        for (source, ms, expected) in [
            (Osd::Helper, 551, 1),
            (Osd::Helper, 600, 1),
            (Osd::Helper, 601, 0),
            (Osd::Windows, 551, 0),
        ] {
            let shown = at + Duration::from_millis(ms);
            p.cmd(Cmd::Seen(h, owner(h), source, Some(shown)));
            p.checks(shown + logic::OSD_CHECK);
            assert_eq!(kind(h), expected);
            assert!(p.next().is_none());
        }
        p.restore_all();
        // SAFETY: only this test thread's hidden window.
        unsafe {
            let _ = DestroyWindow(HWND(h as _));
        }
    }
    #[test]
    fn a_mic_change_is_answered_at_once() {
        assert!(answer_now(false, || true) && answer_now(true, || false));
        assert!(!answer_now(true, || true));
        let at = Instant::now();
        let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = got.clone();
        let mut p = Areas {
            test_region: Some(region),
            fallback: Some(Box::new(move |at, helper| {
                seen.lock().expect("seen").push((at, helper))
            })),
            ..Areas::default()
        };
        // No 600 ms wait for a popup that only a G-Helper key press would bring.
        p.cmd(Cmd::Changed(at, logic::Kind::Mic));
        assert_eq!(*got.lock().expect("got"), [(at, false)]);
    }
    #[test]
    fn a_volume_change_retires_the_key_probe() {
        let at = Instant::now();
        let mut p = Areas {
            test_region: Some(region),
            ..Default::default()
        };
        p.cmd(Cmd::Changed(at, logic::Kind::Mic));
        assert!(p.probe_due().is_some());
        p.cmd(Cmd::Changed(
            at + Duration::from_millis(100),
            logic::Kind::Volume,
        ));
        assert!(p.key_probe.is_none());
    }
    #[test]
    fn the_keyboard_light_is_answered_like_the_mic() {
        let at = Instant::now();
        let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = got.clone();
        let mut p = Areas {
            test_region: Some(region),
            fallback: Some(Box::new(move |at, theirs| {
                seen.lock().expect("seen").push((at, theirs))
            })),
            ..Areas::default()
        };
        p.cmd(Cmd::Changed(at, logic::Kind::Keyboard));
        assert_eq!(*got.lock().expect("got"), [(at, false)], "at once");
        assert!(p.key_probe.is_some(), "and its popup is still expected");
    }
    thread_local! {
        static ASKS: RefCell<(Vec<bool>, bool)> = const { RefCell::new((vec![], true)) };
    }
    fn asks() -> Vec<bool> {
        ASKS.with(|a| std::mem::take(&mut a.borrow_mut().0))
    }
    /// What the admin helper is told over a run, with no pipe and no window of G-Helper's.
    #[test]
    fn the_helper_is_on_for_the_run_and_off_when_glass_shows_nothing() {
        fn ask(on: bool) -> bool {
            ASKS.with(|a| {
                let (said, up) = &mut *a.borrow_mut();
                said.push(on);
                *up
            })
        }
        let up = |up| ASKS.with(|a| a.borrow_mut().1 = up);
        let mut p = Areas {
            test_region: Some(region),
            ask: Some(ask),
            ..Areas::default()
        };
        p.sync();
        p.sync();
        assert_eq!(asks(), [true], "before any popup, once");
        p.cmd(Cmd::Game(true));
        assert_eq!(asks(), [false], "an exclusive game gets it back");
        p.cmd(Cmd::Game(false));
        assert_eq!(asks(), [true]);
        // A notice this HUD has no look for: back until it hides.
        let (h, t) = (window(), Instant::now());
        p.cmd(Cmd::Seen(h, owner(h), Osd::Helper, Some(t)));
        assert_eq!((asks(), kind(h)), (vec![], 1));
        p.checks(t + logic::OSD_CHECK);
        assert_eq!((asks(), kind(h)), (vec![false], 0));
        // It is destroyed without a HIDE.
        p.cmd(Cmd::Destroyed(h));
        assert_eq!(asks(), [true]);
        // "Off" that is not delivered is said again; "on" only waits for the next popup.
        up(false);
        p.cmd(Cmd::Game(true));
        assert_eq!(asks(), [false]);
        let due = p.next().expect("another try");
        up(true);
        p.checks(due);
        assert_eq!((asks(), p.next()), (vec![false], None));
        // A helper that stays silent is not asked for the whole game, only ever more rarely.
        p.cmd(Cmd::Game(false));
        up(false);
        p.cmd(Cmd::Game(true));
        let mut waits = vec![];
        while let Some(due) = p.next()
            && waits.len() < 20
        {
            waits.push(due.saturating_duration_since(Instant::now()));
            p.checks(due);
        }
        assert_eq!((waits.len(), asks().len()), (8, 10));
        assert!(waits[7] > waits[0] * 50, "{waits:?}");
        // The next popup starts over.
        p.sync();
        assert_eq!(asks(), [false]);
        assert!(p.next().is_some());
        up(true);
        p.sync();
        asks();
        up(false);
        p.cmd(Cmd::Game(false));
        assert_eq!((asks(), p.next()), (vec![true], None));
        up(true);
        p.sync();
        assert_eq!(asks(), [true]);
        p.restore_all();
        assert_eq!(asks(), [false], "the end of the run");
        // SAFETY: the test's own hidden window.
        unsafe {
            let _ = DestroyWindow(HWND(h as _));
        }
    }
    #[test]
    fn a_popup_the_helper_must_empty_is_asked_for_every_time() {
        // The region call is refused, as Windows does for an admin's window.
        fn refused(_: isize, _: bool) {}
        fn ask(on: bool) -> bool {
            ASKS.with(|a| a.borrow_mut().0.push(on));
            true
        }
        let mut p = Areas {
            test_region: Some(refused),
            ask: Some(ask),
            ..Areas::default()
        };
        p.sync();
        let h = window();
        p.cmd(Cmd::Seen(h, owner(h), Osd::Helper, None));
        assert_eq!(asks(), [true, true], "the helper may have restarted");
        p.cmd(Cmd::Seen(h, owner(h), Osd::Windows, None));
        assert!(asks().is_empty(), "never for Explorer's");
        // SAFETY: the test's own hidden window.
        unsafe {
            let _ = DestroyWindow(HWND(h as _));
        }
    }
    #[test]
    fn delayed_helper_only_keeps_the_matching_show_empty() {
        let at = Instant::now();
        let mut p = Areas {
            test_region: Some(region),
            ..Areas::default()
        };
        let h = window();
        p.cmd(Cmd::Changed(at, logic::Kind::Mic));
        let show = at + Duration::from_millis(340);
        assert!(!logic::handled(Some(at), show));
        p.cmd(Cmd::Seen(h, owner(h), Osd::Helper, Some(show)));
        p.checks(show);
        assert_eq!(p.probe_due(), Some(at + Duration::from_millis(380)));
        // A positive G-Helper classification on the 380 ms retry.
        assert!(
            p.tracked
                .get_mut(&h)
                .expect("shown popup tracked")
                .match_key(at)
        );
        p.checks(show + logic::OSD_CHECK);
        assert_eq!(kind(h), 1);
        assert!(p.next().is_none());
        p.cmd(Cmd::Hidden(h));
        let unrelated = at + Duration::from_secs(2);
        p.cmd(Cmd::Seen(h, owner(h), Osd::Helper, Some(unrelated)));
        assert!(
            !p.tracked
                .get_mut(&h)
                .expect("shown popup tracked")
                .match_key(at)
        );
        p.checks(unrelated + logic::OSD_CHECK);
        assert_eq!(kind(h), 0);
        p.cmd(Cmd::Changed(unrelated, logic::Kind::Mic));
        p.cmd(Cmd::Game(true));
        assert!(p.probe_due().is_none());
        assert_eq!(kind(h), 0);
        p.restore_all();
        // SAFETY: this test thread created this hidden window.
        unsafe {
            let _ = DestroyWindow(HWND(h as _));
        }
    }
    #[test]
    fn blanked_for_the_run_lent_for_unhandled_and_restored_on_shutdown() {
        let (a, b) = (window(), window());
        let mut p = Areas {
            test_region: Some(region),
            ..Areas::default()
        };
        let t = Instant::now();
        let ms = |m: u64| Duration::from_millis(m);
        // Created, then shown: empty from the start, and it stays so while this HUD shows.
        p.cmd(Cmd::Seen(a, owner(a), Osd::Windows, None));
        assert_eq!(kind(a), 1);
        p.cmd(Cmd::Seen(a, owner(a), Osd::Windows, Some(t)));
        region(a, false);
        p.cmd(Cmd::Changed(t + ms(40), logic::Kind::Volume));
        assert_eq!(kind(a), 1, "Explorer reset the popup after show");
        region(a, false);
        for delay in [8, 32, 96] {
            assert_eq!(p.next(), Some(t + ms(delay)));
            p.checks(t + ms(delay));
        }
        assert_eq!(p.next(), Some(t + logic::OSD_CHECK));
        p.checks(t + logic::OSD_CHECK);
        assert_eq!(kind(a), 1, "handled: stays empty");
        assert_eq!(p.next(), None);
        // Hidden and shown again much later with nothing from this HUD: lent until it hides.
        p.cmd(Cmd::Hidden(a));
        let t2 = t + Duration::from_secs(10);
        p.cmd(Cmd::Seen(a, owner(a), Osd::Windows, Some(t2)));
        p.checks(t2 + ms(100));
        assert_eq!(kind(a), 1, "not before the check");
        p.checks(t2 + logic::OSD_CHECK);
        assert_eq!(kind(a), 0, "airplane-style notice: shown");
        p.cmd(Cmd::Hidden(a));
        assert_eq!(kind(a), 1, "empty again once it hides");
        // An unrelated later change must leave a lent popup alone.
        let t3 = t2 + Duration::from_secs(10);
        p.cmd(Cmd::Seen(a, owner(a), Osd::Windows, Some(t3)));
        p.checks(t3 + logic::OSD_CHECK);
        assert_eq!(kind(a), 0);
        p.cmd(Cmd::Changed(t3 + ms(900), logic::Kind::Volume));
        assert_eq!(kind(a), 0);
        p.cmd(Cmd::Hidden(a));
        // An exclusive game gives every popup back; leaving it empties them again.
        p.cmd(Cmd::Seen(b, owner(b), Osd::Windows, None));
        p.cmd(Cmd::Game(true));
        assert_eq!((kind(a), kind(b)), (0, 0));
        p.cmd(Cmd::Seen(b, owner(b), Osd::Windows, Some(t3)));
        assert_eq!(kind(b), 0, "shown in the game: left alone");
        p.cmd(Cmd::Game(false));
        assert_eq!((kind(a), kind(b)), (1, 1));
        // Not a popup after all: given back and forgotten.
        p.cmd(Cmd::Forget(b));
        assert_eq!(kind(b), 0);
        assert_eq!(p.tracked.len(), 1);
        // Shutdown: every area back.
        p.cmd(Cmd::Seen(b, owner(b), Osd::Windows, None));
        p.restore_all();
        assert_eq!((kind(a), kind(b)), (0, 0));
        assert!(p.tracked.is_empty());
        // SAFETY: the test's own windows.
        unsafe {
            let _ = DestroyWindow(HWND(a as _));
            let _ = DestroyWindow(HWND(b as _));
        }
    }
    #[test]
    fn worker_restores_on_stop() {
        let h = window();
        let (tx, rx) = mpsc::channel();
        // serve, not worker: the start-up sweep would touch Explorer's real popup.
        let run = std::thread::spawn(move || serve(Areas::default(), rx));
        tx.send(Cmd::Seen(h, owner(h), Osd::Helper, None))
            .expect("worker");
        let (ack, done) = mpsc::channel();
        // Seen is handled before Stop (one channel, in order).
        tx.send(Cmd::Stop(ack)).expect("worker");
        // The window is this thread's: SetWindowRgn from the worker waits for it to pump.
        let until = Instant::now() + Duration::from_secs(5);
        while done.try_recv().is_err() {
            assert!(Instant::now() < until, "worker stopped");
            let mut msg = MSG::default();
            // SAFETY: this thread's own message queue.
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                // SAFETY: a message just taken from this thread's queue.
                unsafe { DispatchMessageW(&msg) };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        run.join().expect("joined");
        assert_eq!(kind(h), 0, "restored on shutdown");
        // SAFETY: the test's own window.
        unsafe {
            let _ = DestroyWindow(HWND(h as _));
        }
    }
}
