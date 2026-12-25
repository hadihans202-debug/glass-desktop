//! A call: a known call app (or a browser) with a live capture session on any mic, muted
//! mics included (V1 Calls). Windows' session and device notifications wake the read; a
//! mic that drops for under 5 s keeps the call.
use super::{CALL_DEVICES, CALLS, Call, Signal};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Media::Audio::{Endpoints::*, *},
        System::Com::*,
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, GUID, Interface, PCWSTR, Ref, Result, implement},
};

const KNOWN: &[(&[&str], &str)] = &[
    (BROWSERS, "Browser"),
    (&["discord", "discordptb", "discordcanary"], "Discord"),
    (&["whatsapp", "whatsapp.root"], "WhatsApp"),
    (&["ms-teams", "teams"], "Teams"),
    (&["zoom", "cpthost"], "Zoom"),
    (&["slack"], "Slack"),
    (&["skype", "skypeapp"], "Skype"),
    (&["telegram"], "Telegram"),
    (&["phoneexperiencehost", "yourphone"], "Phone Link"),
];
const BROWSERS: &[&str] = &["chrome", "msedge", "firefox", "brave"];
const SITES: &[&str] = &[
    "Meet",
    "Zoom",
    "Teams",
    "Discord",
    "WhatsApp",
    "Slack",
    "Messenger",
    "Telegram",
    "Skype",
];
const GRACE: Duration = Duration::from_secs(5);

fn stem(exe: &str) -> String {
    let file = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    let stem = file
        .len()
        .checked_sub(4)
        .filter(|&i| {
            file.get(i..)
                .is_some_and(|ext| ext.eq_ignore_ascii_case(".exe"))
        })
        .map_or(file, |i| &file[..i]);
    stem.to_ascii_lowercase()
}
/// The call app's friendly name from its exe path ("Browser" for a browser).
pub(super) fn friendly(exe: &str) -> Option<&'static str> {
    let s = stem(exe);
    KNOWN
        .iter()
        .find(|(names, _)| names.contains(&s.as_str()))
        .map(|k| k.1)
}
fn is_site(name: &str) -> bool {
    name == "Google Meet" || name == "Teams" || SITES.contains(&name)
}
/// Only a web page is searched for its mute button: a browser's call, or Teams (its mute may
/// only show there). Desktop Discord, Zoom and the like are read from their mic.
fn checks_web_mute(app: &str, path: &str) -> bool {
    is_site(app) && (app == "Teams" || BROWSERS.contains(&stem(path).as_str()))
}
/// A program whose call page may have a mute button to press.
pub(crate) fn has_web_mute(exe: &str) -> bool {
    BROWSERS.contains(&stem(exe).as_str()) || friendly(exe) == Some("Teams")
}
/// The shown call is the only call app recording. With another one he may well be talking
/// there, so the "You're muted" nudge must not be told of this one's mute.
fn alone(found: &[(String, String)], selected: Option<&str>) -> bool {
    found
        .iter()
        .all(|(_, path)| Some(path.as_str()) == selected)
}
#[test]
fn a_second_call_keeps_the_nudge_quiet() {
    let call = |p: &str| (String::new(), p.to_owned());
    let found = [call("chrome.exe"), call("discord.exe")];
    assert!(!alone(&found, Some("chrome.exe")));
    assert!(alone(&found[..1], Some("chrome.exe")) && alone(&[], None));
}
fn word(title: &str, w: &str) -> bool {
    title.match_indices(w).any(|(i, _)| {
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric() && c != '_');
        edge(title[..i].chars().next_back()) && edge(title[i + w.len()..].chars().next())
    })
}
/// A call site named in a browser window's title.
pub(super) fn site_in(title: &str) -> Option<&'static str> {
    SITES.iter().find(|s| word(title, s)).map(|&s| match s {
        "Meet" => "Google Meet",
        "Teams" => "Teams",
        s => s,
    })
}
/// "Gather and 2 more pages - Personal - Microsoft Edge" -> "Gather": the page's own name,
/// at most 18 characters, or None.
pub(super) fn tab_name(title: &str) -> Option<String> {
    let t: String = title
        .chars()
        .filter(|c| !('\u{200b}'..='\u{200f}').contains(c))
        .collect();
    let mut t = [" - ", " \u{2013} ", " \u{2014} "]
        .iter()
        .filter_map(|sep| t.find(sep))
        .min()
        .map_or(t.as_str(), |i| &t[..i])
        .trim_end();
    if let Some(i) = t.rfind(" and ") {
        let rest = &t[i + 5..];
        let n = rest
            .trim_end_matches(" more pages")
            .trim_end_matches(" more page");
        if n.len() < rest.len() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) {
            t = &t[..i];
        }
    }
    if let Some(rest) = t.strip_prefix('(')
        && let Some(end) = rest.find(')')
        && rest[..end]
            .trim_end_matches('+')
            .bytes()
            .all(|b| b.is_ascii_digit())
        && end > 0
    {
        t = rest[end + 1..].trim_start();
    }
    let t = t.trim();
    let generic = [
        "Google Chrome",
        "Microsoft Edge",
        "Mozilla Firefox",
        "Firefox",
        "Brave",
        "New Tab",
        "Untitled",
    ];
    if t.is_empty() || generic.iter().any(|g| g.eq_ignore_ascii_case(t)) {
        return None;
    }
    Some(if t.chars().count() > 18 {
        let cut: String = t.chars().take(17).collect();
        format!("{}…", cut.trim_end())
    } else {
        t.into()
    })
}
/// A browser on a call: the service in one of its window titles, else the topmost window's
/// tab name, else "Call" (Windows doesn't say which tab holds the mic).
fn site(exe: &str) -> String {
    struct Walk<'a> {
        exe: &'a str,
        found: Option<&'static str>,
        tab: Option<String>,
    }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        // SAFETY: l is the Walk borrowed for the duration of EnumWindows.
        let walk = unsafe { &mut *(l.0 as *mut Walk) };
        let mut buf = [0u16; 512];
        // SAFETY: a window handle from EnumWindows; writable buffer.
        let (visible, n, pid) = unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            (
                IsWindowVisible(h).as_bool(),
                GetWindowTextW(h, &mut buf),
                pid,
            )
        };
        if !visible || n <= 0 {
            return true.into();
        }
        if !crate::desktop::process_file(pid).is_ok_and(|p| p.eq_ignore_ascii_case(walk.exe)) {
            return true.into();
        }
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        if let Some(s) = site_in(&title) {
            walk.found = Some(s);
            return false.into();
        }
        if walk.tab.is_none() {
            walk.tab = tab_name(&title)
        }
        true.into()
    }
    let mut walk = Walk {
        exe,
        found: None,
        tab: None,
    };
    // SAFETY: the callback only borrows `walk` while EnumWindows runs.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut walk as isize));
    }
    walk.found
        .map(String::from)
        .or(walk.tab)
        .unwrap_or_else(|| "Call".into())
}

#[implement(
    IAudioSessionNotification,
    IAudioSessionEvents,
    IMMNotificationClient,
    IAudioEndpointVolumeCallback
)]
struct Nudge(Arc<Signal>);
impl IAudioSessionNotification_Impl for Nudge_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        self.0.mark(CALLS);
        Ok(())
    }
}
impl IAudioSessionEvents_Impl for Nudge_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        self.0.mark(CALLS);
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        self.0.mark(CALLS);
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        self.0.mark(CALLS);
        Ok(())
    }
}
impl IMMNotificationClient_Impl for Nudge_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.0.mark(CALL_DEVICES);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.0.mark(CALL_DEVICES);
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.0.mark(CALL_DEVICES);
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        self.0.mark(CALL_DEVICES);
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}
impl IAudioEndpointVolumeCallback_Impl for Nudge_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        // The mute key: shown at once (V1 Volume.MicChanged).
        self.0.mark(CALLS);
        Ok(())
    }
}

fn mic_state(active: &[(Option<String>, bool)], selected: Option<&str>, web: bool) -> (bool, bool) {
    let mut recording = false;
    let mut matched = 0;
    let mut audible = false;
    for (path, muted) in active {
        if selected.is_some() && path.as_deref() == selected {
            matched += 1;
            audible |= !muted;
        } else {
            recording |= !muted;
        }
    }
    let app_muted = matched > 0 && (!audible || web);
    // Multiple capture sessions in the same browser can belong to separate tabs.
    (recording || (audible && (!web || matched > 1)), app_muted)
}

struct BrowserMute {
    exe: String,
    muted: Arc<std::sync::atomic::AtomicBool>,
}
impl BrowserMute {
    fn new(exe: String, signal: Arc<Signal>) -> Option<Self> {
        let muted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let weak = Arc::downgrade(&muted);
        let path = exe.clone();
        std::thread::Builder::new()
            .name("meet-status".into())
            .spawn(move || {
                let Ok(_com) = crate::status::Worker::new() else {
                    return;
                };
                let mut button = None;
                while weak.strong_count() != 0 {
                    // Nobody sees the mic mark with the screen off or locked.
                    if !crate::screen::wait_on(Duration::from_secs(1)) {
                        continue;
                    }
                    let off = !crate::desktop::game_foreground()
                        && meet_mute(&path, &mut button, &mut None) == Some(true);
                    let Some(value) = weak.upgrade() else { return };
                    if value.swap(off, std::sync::atomic::Ordering::AcqRel) != off {
                        signal.mark(CALLS)
                    }
                    drop(value);
                    std::thread::sleep(Duration::from_secs(1));
                }
            })
            .ok()?;
        Some(Self { exe, muted })
    }
}

/// The buttons that say the microphone is on now.
const LIVE_MIC: [&str; 3] = ["Turn off microphone", "Mute microphone", "Mute mic"];
/// The button found last, so a live mic costs one read a second instead of a walk of the
/// whole browser.
type Button = Option<(Element, Instant)>;
type Element = windows::Win32::UI::Accessibility::IUIAutomationElement;
/// Only a button that still says "live", is on screen and was found lately stands for a new
/// search. Never a "muted" one: a stale mute would hide a live mic.
fn trusted(age: Duration, offscreen: bool, name: &str) -> bool {
    age < Duration::from_secs(5) && !offscreen && LIVE_MIC.contains(&name)
}
/// Presses the page's own "microphone on" button: the owner asked for it ("Mute off"). Nothing
/// is pressed while a button says the microphone is on.
pub(crate) fn unmute_page(exe: &str) -> bool {
    use windows::Win32::UI::Accessibility::*;
    let mut off = None;
    meet_mute(exe, &mut None, &mut off) == Some(true)
        // SAFETY: the element was just found on this COM worker; one press of that button.
        && off.is_some_and(|b| unsafe {
            b.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .and_then(|p| p.Invoke())
                .is_ok()
        })
}
/// `off`: the button that says the microphone is off, when that is the answer.
fn meet_mute(exe: &str, button_seen: &mut Button, off: &mut Option<Element>) -> Option<bool> {
    use windows::Win32::{System::Variant::VARIANT, UI::Accessibility::*};
    struct Targets<'a> {
        exe: &'a str,
        windows: Vec<HWND>,
    }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        // SAFETY: callback runs synchronously while Targets is borrowed.
        unsafe {
            let targets = &mut *(l.0 as *mut Targets);
            if IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                if crate::desktop::process_file(pid)
                    .is_ok_and(|p| p.eq_ignore_ascii_case(targets.exe))
                {
                    targets.windows.push(h);
                }
            }
        }
        true.into()
    }
    // SAFETY: dedicated COM worker. Exact visible button matches only; the one text read is
    // that button's own label. No actions.
    unsafe {
        if let Some((found, at)) = button_seen.take()
            && let (Ok(off), Ok(name)) = (found.CurrentIsOffscreen(), found.CurrentName())
            && trusted(at.elapsed(), off.as_bool(), &name.to_string())
        {
            *button_seen = Some((found, at));
            return Some(false);
        }
        let mut targets = Targets {
            exe,
            windows: vec![],
        };
        EnumWindows(Some(each), LPARAM(&raw mut targets as isize)).ok()?;
        let ui: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        ui.SetConnectionTimeout(250).ok()?;
        ui.SetTransactionTimeout(250).ok()?;
        let button = ui
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_ButtonControlTypeId.0),
            )
            .ok()?;
        let visible = ui
            .CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))
            .ok()?;
        let visible_button = ui.CreateAndCondition(&button, &visible).ok()?;
        let condition = |label: &str| -> Result<IUIAutomationCondition> {
            ui.CreateAndCondition(
                &visible_button,
                &ui.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(label))?,
            )
        };
        // Only explicit microphone actions qualify. A generic "Mute" can
        // describe a video, speaker or participant instead of the local mic.
        let actions = |first: &str, second: &str, short: &str| -> Result<IUIAutomationCondition> {
            let any = ui.CreateOrCondition(&condition(first)?, &condition(second)?)?;
            ui.CreateOrCondition(&any, &condition(short)?)
        };
        let muted = actions("Turn on microphone", "Unmute microphone", "Unmute mic").ok()?;
        let live = actions(LIVE_MIC[0], LIVE_MIC[1], LIVE_MIC[2]).ok()?;
        let mut state = None;
        for h in targets.windows {
            let Ok(root) = ui.ElementFromHandle(h) else {
                continue;
            };
            if let Ok(found) = root.FindFirst(TreeScope_Descendants, &live) {
                *button_seen = Some((found, Instant::now()));
                return Some(false);
            }
            if let Ok(found) = root.FindFirst(TreeScope_Descendants, &muted) {
                *off = Some(found);
                state = Some(true)
            }
        }
        state
    }
}

#[test]
fn muted_call_does_not_mask_other_recorders() {
    let call = Some("browser".to_string());
    let mut active = vec![(call.clone(), false)];
    assert_eq!(mic_state(&active, call.as_deref(), true), (false, true));
    active.push((None, false));
    assert_eq!(mic_state(&active, call.as_deref(), true), (true, true));
    active[0].1 = true;
    assert_eq!(mic_state(&active, call.as_deref(), false), (true, true));
}
#[test]
#[ignore = "Requires owner-approved active visible Meet call"]
fn live_meet_reports_app_mute() -> Result<()> {
    let _com = crate::status::Worker::new()?;
    let mut calls = Calls::new(Signal::new()?);
    calls.bind()?;
    let expected = std::env::var("GLASS_EXPECT_MEET_MUTED").expect("mute expectation");
    assert!(matches!(expected.as_str(), "0" | "1"));
    let active: Vec<_> = calls
        .capture()
        .into_iter()
        .map(|(pid, mute)| (crate::desktop::process_file(pid).ok(), mute))
        .collect();
    let (selected, web) = active
        .iter()
        .filter_map(|(p, _)| p.as_deref())
        .filter(|p| friendly(p) == Some("Browser"))
        .find_map(|p| meet_mute(p, &mut None, &mut None).map(|state| (p, state)))
        .ok_or(E_FAIL)?;
    assert_eq!(web, expected == "1");
    let (recording, muted) = mic_state(&active, Some(selected), web);
    assert_eq!(muted, web);
    eprintln!(
        "active_sessions={} app_muted={muted} privacy_mic={recording}",
        active.len()
    );
    Ok(())
}
pub(super) struct Calls {
    /// At the last read: no other call app was recording.
    pub(super) alone: bool,
    browser: Option<BrowserMute>,
    signal: Arc<Signal>,
    nudge: IUnknown,
    devices: Option<IMMDeviceEnumerator>,
    managers: Vec<IAudioSessionManager2>,
    sessions: HashMap<String, IAudioSessionControl>,
    mic: Option<IAudioEndpointVolume>,
    shown: Option<(Call, String)>,
    heard: Option<Instant>,
}
use windows::core::IUnknown;
impl Calls {
    pub(super) fn new(signal: Arc<Signal>) -> Self {
        let nudge: IUnknown = Nudge(signal.clone()).into();
        // SAFETY: typed activation on the worker's MTA.
        let devices: Option<IMMDeviceEnumerator> =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() };
        if let (Some(d), Ok(client)) = (&devices, nudge.cast::<IMMNotificationClient>()) {
            // SAFETY: unregistered in Drop with the same client.
            unsafe {
                let _ = d.RegisterEndpointNotificationCallback(&client);
            }
        }
        Self {
            signal,
            alone: true,
            browser: None,
            nudge,
            devices,
            managers: vec![],
            sessions: HashMap::new(),
            mic: None,
            shown: None,
            heard: None,
        }
    }
    pub(super) fn due(&self) -> Option<Instant> {
        self.shown.as_ref().and(self.heard).map(|t| t + GRACE)
    }
    fn unbind(&mut self) {
        let notify = self.nudge.cast::<IAudioSessionNotification>().ok();
        let events = self.nudge.cast::<IAudioSessionEvents>().ok();
        let volume = self.nudge.cast::<IAudioEndpointVolumeCallback>().ok();
        // SAFETY: each was registered with these same callbacks.
        unsafe {
            for m in self.managers.drain(..) {
                if let Some(n) = &notify {
                    let _ = m.UnregisterSessionNotification(n);
                }
            }
            for (_, s) in self.sessions.drain() {
                if let Some(e) = &events {
                    let _ = s.UnregisterAudioSessionNotification(e);
                }
            }
            if let (Some(mic), Some(v)) = (self.mic.take(), &volume) {
                let _ = mic.UnregisterControlChangeNotify(v);
            }
        }
    }
    fn bind(&mut self) -> Result<()> {
        self.unbind();
        let Some(devices) = &self.devices else {
            return Ok(());
        };
        let notify: IAudioSessionNotification = self.nudge.cast()?;
        // SAFETY: COM calls on the worker's MTA; registrations are undone in `unbind`.
        unsafe {
            let all = devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            for i in 0..all.GetCount()? {
                let Ok(device) = all.Item(i) else { continue };
                let Ok(m) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                    continue;
                };
                // (Windows sends session notifications only after one enumeration.)
                let _ = m.GetSessionEnumerator();
                if m.RegisterSessionNotification(&notify).is_ok() {
                    self.managers.push(m)
                }
            }
            if let Ok(device) = devices.GetDefaultAudioEndpoint(eCapture, eCommunications)
                && let Ok(mic) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                && mic
                    .RegisterControlChangeNotify(
                        &self.nudge.cast::<IAudioEndpointVolumeCallback>()?,
                    )
                    .is_ok()
            {
                self.mic = Some(mic)
            }
        }
        Ok(())
    }
    /// Processes with an active capture session, in session order.
    fn capture(&mut self) -> Vec<(u32, bool)> {
        let mut pids = vec![];
        let mut seen = HashMap::new();
        let events = self.nudge.cast::<IAudioSessionEvents>().ok();
        for m in &self.managers {
            // SAFETY: enumeration on the worker; the instance id is CoTaskMem and freed here.
            unsafe {
                let Ok(list) = m.GetSessionEnumerator() else {
                    continue;
                };
                for i in 0..list.GetCount().unwrap_or(0) {
                    let Ok(s) = list.GetSession(i) else { continue };
                    let Ok(s2) = s.cast::<IAudioSessionControl2>() else {
                        continue;
                    };
                    // Privacy is independent of whether we can identify the app.
                    if s2.IsSystemSoundsSession() != S_OK
                        && s.GetState() == Ok(AudioSessionStateActive)
                    {
                        let pid = s2.GetProcessId().unwrap_or_default();
                        let muted = s
                            .cast::<ISimpleAudioVolume>()
                            .and_then(|v| v.GetMute())
                            .is_ok_and(|m| m.as_bool());
                        pids.push((pid, muted));
                    }
                    let Ok(id) = s2.GetSessionInstanceIdentifier() else {
                        continue;
                    };
                    let key = id.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(id.0.cast()));
                    if !self.sessions.contains_key(&key)
                        && let Some(e) = &events
                        && s.RegisterAudioSessionNotification(e).is_ok()
                    {
                        self.sessions.insert(key.clone(), s.clone());
                    }
                    seen.insert(key, ());
                }
            }
        }
        // Sessions that ended: stop listening to them.
        let gone: Vec<String> = self
            .sessions
            .keys()
            .filter(|k| !seen.contains_key(*k))
            .cloned()
            .collect();
        for k in gone {
            if let (Some(s), Some(e)) = (self.sessions.remove(&k), &events) {
                // SAFETY: registered above with the same callback.
                unsafe {
                    let _ = s.UnregisterAudioSessionNotification(e);
                }
            }
        }
        pids
    }
    pub(super) fn read(
        &mut self,
        devices: bool,
        now: Instant,
    ) -> (Option<Call>, bool, bool, String) {
        if devices || self.managers.is_empty() {
            let _ = self.bind();
        }
        let active: Vec<_> = self
            .capture()
            .into_iter()
            .map(|(pid, mute)| (crate::desktop::process_file(pid).ok(), mute))
            .collect();
        let found: Vec<(String, String)> = active
            .iter()
            .filter_map(|(path, _)| {
                let path = path.clone()?;
                let name = match friendly(&path)? {
                    "Browser" => site(&path),
                    n => n.into(),
                };
                Some((name, path))
            })
            .collect();
        // SAFETY: a read-only query of the bound mic.
        let muted = self
            .mic
            .as_ref()
            .and_then(|m| unsafe { m.GetMute().ok() })
            .is_some_and(|b| b.as_bool());
        let next = pick(self.shown.take(), &found, muted, now, &mut self.heard);
        self.shown = next.clone();
        let selected = next.as_ref().map(|(_, path)| path.as_str());
        self.alone = alone(&found, selected);
        let web_muted = if let Some((call, path)) = &next
            && checks_web_mute(&call.app, path)
            && found.iter().any(|(_, active_path)| active_path == path)
        {
            if self.browser.as_ref().is_none_or(|b| b.exe != *path) {
                self.browser = BrowserMute::new(path.clone(), self.signal.clone());
            }
            self.browser
                .as_ref()
                .is_some_and(|b| b.muted.load(std::sync::atomic::Ordering::Acquire))
        } else {
            self.browser = None;
            false
        };
        let (recording, app_muted) = mic_state(&active, selected, web_muted);
        let mut names = Vec::new();
        for (path, off) in &active {
            if *off {
                continue;
            }
            let Some(path) = path else { continue };
            if app_muted
                && Some(path.as_str()) == selected
                && active
                    .iter()
                    .filter(|(p, _)| p.as_ref() == Some(path))
                    .count()
                    == 1
            {
                continue;
            }
            let name = match stem(path).as_str() {
                "chrome" => "Google Chrome".into(),
                "msedge" => "Microsoft Edge".into(),
                "firefox" => "Firefox".into(),
                "brave" => "Brave".into(),
                _ => friendly(path)
                    .map(String::from)
                    .unwrap_or_else(|| stem(path)),
            };
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
        (next.map(|c| c.0), recording, app_muted, names.join(", "))
    }
}
/// V1 Apply: the app already shown stays; a dedicated call app beats a browser; switching
/// tabs mid-call keeps the call's name; a brief mic drop keeps the call.
fn pick(
    shown: Option<(Call, String)>,
    found: &[(String, String)],
    muted: bool,
    now: Instant,
    heard: &mut Option<Instant>,
) -> Option<(Call, String)> {
    if found.is_empty() {
        let mut keep = shown.filter(|_| heard.is_some_and(|t| now < t + GRACE))?;
        keep.0.muted = muted;
        return Some(keep);
    }
    *heard = Some(now);
    let browser = |p: &str| BROWSERS.contains(&stem(p).as_str());
    let (name, path) = shown
        .as_ref()
        .and_then(|(_, exe)| found.iter().find(|f| &f.1 == exe))
        .or_else(|| found.iter().find(|f| !browser(&f.1)))
        .unwrap_or(&found[0]);
    let since = shown.as_ref().map_or(now, |s| s.0.since);
    let app = match &shown {
        Some((c, exe)) if exe == path && c.app != "Call" && !is_site(name) => c.app.clone(),
        _ => name.clone(),
    };
    Some((Call { app, since, muted }, path.clone()))
}
impl Drop for Calls {
    fn drop(&mut self) {
        self.unbind();
        if let (Some(d), Ok(client)) = (&self.devices, self.nudge.cast::<IMMNotificationClient>()) {
            // SAFETY: registered in `new` with this client.
            unsafe {
                let _ = d.UnregisterEndpointNotificationCallback(&client);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_web_calls_and_teams_are_searched_for_a_mute_button() {
        assert!(checks_web_mute("Google Meet", r"C:\x\chrome.exe"));
        assert!(checks_web_mute("Discord", r"C:\x\msedge.exe"));
        assert!(checks_web_mute("Teams", r"C:\x\ms-teams.exe"));
        assert!(!checks_web_mute("Discord", r"C:\x\Discord.exe"));
        assert!(!checks_web_mute("Zoom", r"C:\x\Zoom.exe"));
        assert!(!checks_web_mute("Call", r"C:\x\chrome.exe"));
    }
    #[test]
    fn call_apps_and_tab_names() {
        assert_eq!(friendly(r"C:\x\Discord.exe"), Some("Discord"));
        assert_eq!(friendly(r"C:\x\ms-teams.exe"), Some("Teams"));
        assert_eq!(friendly(r"C:\x\msedge.exe"), Some("Browser"));
        assert_eq!(friendly(r"C:\x\notepad.exe"), None);
        assert_eq!(
            tab_name("Gather - Google Chrome").as_deref(),
            Some("Gather")
        );
        assert_eq!(
            tab_name("Gather and 2 more pages - Personal - Microsoft\u{200b} Edge").as_deref(),
            Some("Gather")
        );
        assert_eq!(
            tab_name("Office | CheckDev - Profile 1 - Microsoft Edge").as_deref(),
            Some("Office | CheckDev")
        );
        assert_eq!(
            tab_name("(3) A very long page title here - Google Chrome").as_deref(),
            Some("A very long page…")
        );
        assert_eq!(
            tab_name("Gather \u{2014} Mozilla Firefox").as_deref(),
            Some("Gather")
        );
        for none in ["New Tab - Google Chrome", "Google Chrome", ""] {
            assert_eq!(tab_name(none), None);
        }
        assert_eq!(
            site_in("Meet - abc-defg-hij - Google Chrome"),
            Some("Google Meet")
        );
        assert_eq!(site_in("Meeting notes - Google Chrome"), None);
        assert_eq!(site_in("Chat | Microsoft Teams"), Some("Teams"));
    }
    #[test]
    fn calls_keep_their_app_and_survive_a_short_drop() {
        let t0 = Instant::now();
        let mut heard = None;
        let both = [
            ("Google Meet".to_string(), r"C:\b\chrome.exe".to_string()),
            ("Discord".to_string(), r"C:\d\Discord.exe".to_string()),
        ];
        let c = pick(None, &both, false, t0, &mut heard).expect("call");
        assert_eq!(c.0.app, "Discord");
        // A tab switch in the browser doesn't rename a browser call.
        let tab = [("Inbox".to_string(), r"C:\b\chrome.exe".to_string())];
        let meet = pick(None, &both[..1], false, t0, &mut heard).expect("meet");
        let later = t0 + Duration::from_secs(60);
        let c2 = pick(Some(meet), &tab, true, later, &mut heard).expect("still");
        assert_eq!(
            (c2.0.app.as_str(), c2.0.since, c2.0.muted),
            ("Google Meet", t0, true)
        );
        // Mic gone: kept for 5 s, then over.
        let kept = pick(
            Some(c2),
            &[],
            false,
            later + Duration::from_secs(4),
            &mut heard,
        );
        assert!(kept.is_some());
        assert!(pick(kept, &[], false, later + GRACE, &mut heard).is_none());
    }
}

#[test]
fn only_a_fresh_visible_live_button_is_trusted() {
    let s = Duration::from_secs;
    assert!(trusted(s(1), false, "Mute microphone"));
    assert!(
        !trusted(s(1), false, "Unmute microphone"),
        "muted: search again"
    );
    assert!(!trusted(s(1), true, "Mute microphone"), "off screen");
    assert!(
        !trusted(s(5), false, "Mute microphone"),
        "every few seconds"
    );
}
