//! Windows glue: volume and brightness events, the hotkey and clipboard window, folder
//! watchers, clipboard and file pictures, ShareX and the shell. Never logs a name or path.
use crate::logic::{Kind, Level, LightKey, Signs};
use std::{
    cell::Cell,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::*,
        Graphics::Imaging::*,
        Media::Audio::{Endpoints::*, *},
        Storage::FileSystem::*,
        System::{
            Com::{StructuredStorage::*, *},
            DataExchange::*,
            Environment::ExpandEnvironmentStringsW,
            Memory::*,
            Ole::*,
            Registry::*,
            SystemInformation::GetTickCount,
            Threading::*,
            Variant::*,
            Wmi::*,
        },
        UI::{
            Input::{KeyboardAndMouse::*, *},
            Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::{BSTR, GUID, HSTRING, Interface, PCWSTR, PWSTR, Result, implement, w},
};

pub type Wake = std::sync::Arc<dyn Fn() + Send + Sync>;
pub enum Ev {
    MicSource(std::time::Instant, bool),
    /// He talks while muted in a call (true), or that has ended.
    MutedTalk(glass_sys::muted_talk::Tell),
    Level(Level),
    /// The default output's name (for the caption only; never logged).
    Device(String),
    /// A new screenshot file (full path; never logged).
    File(String),
    /// The charger was plugged in (true) or out.
    Power(bool),
    /// --perf only: the synthetic thumbnail, a measurement mark, the end.
    Synthetic,
    /// A posted pointer message to our own thumbnail (0 press, 1 move, 2 release), client px.
    Post(u8, u32, u32),
    Mark(u8),
    Quit,
}

// ---- process names

pub fn exe_of(hwnd: HWND) -> String {
    let mut pid = 0;
    // SAFETY: a borrowed window handle and a stack output; the process handle is closed below.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        if ok.is_err() {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }
}
pub fn foreground_exe() -> String {
    // SAFETY: a borrowed handle, read only.
    exe_of(unsafe { GetForegroundWindow() })
}
pub fn idle_ms() -> u32 {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: a stack struct with its size set; only the tick is read.
    unsafe {
        if !GetLastInputInfo(&mut info).as_bool() {
            return 0;
        }
        GetTickCount().wrapping_sub(info.dwTime)
    }
}

// ---- the message window: hotkey and clipboard notices

thread_local! {
    /// Pressed hotkeys since the last take, one bit per id (1: F6, 2: the capture shortcut).
    static HOTKEY: Cell<u32> = const { Cell::new(0) };
    static CLIPBOARD: Cell<bool> = const { Cell::new(false) };
}
pub fn take_hotkey() -> u32 {
    HOTKEY.replace(0)
}
pub fn take_clipboard() -> bool {
    CLIPBOARD.replace(false)
}
unsafe extern "system" fn messages(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => HOTKEY.set(HOTKEY.get() | 1 << (w.0 & 31)),
        WM_CLIPBOARDUPDATE => CLIPBOARD.set(true),
        WM_INPUT => key_report(l),
        _ => {}
    }
    // SAFETY: default handling for our own message-only window on its thread.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}
pub struct Messages(pub HWND);
impl Drop for Messages {
    fn drop(&mut self) {
        // SAFETY: our own window on this thread; the hotkey id is ours.
        unsafe {
            let _ = UnregisterHotKey(Some(self.0), 1);
            let _ = UnregisterHotKey(Some(self.0), 2);
            let _ = RemoveClipboardFormatListener(self.0);
            let _ = DestroyWindow(self.0);
        }
    }
}
impl Messages {
    pub fn new(clipboard: bool) -> Result<Self> {
        // SAFETY: a message-only window (HWND_MESSAGE) of our own class on this STA.
        unsafe {
            let module = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(messages),
                hInstance: module.into(),
                lpszClassName: w!("GlassV2.Hud.Messages"),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(windows::core::Error::from_thread());
            }
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class.lpszClassName,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(class.hInstance),
                None,
            )?;
            let m = Self(hwnd);
            if clipboard {
                AddClipboardFormatListener(hwnd)?;
            }
            Ok(m)
        }
    }
    /// The ASUS keyboard's own channel comes to this window as raw input: only its special keys,
    /// never typing. No thread and no polling; a PC without one never sends any.
    // shortcut: Windows may keep these back while an admin's window is in front, read the
    // keyboard's HID channel directly if a key goes missing there.
    pub fn light_keys(&self) {
        let page = RAWINPUTDEVICE {
            usUsagePage: 0xff31,
            usUsage: 0,
            dwFlags: RIDEV_PAGEONLY | RIDEV_INPUTSINK,
            hwndTarget: self.0,
        };
        let size = size_of::<RAWINPUTDEVICE>() as u32;
        // SAFETY: our own window; the registration ends with the process.
        if let Err(e) = unsafe { RegisterRawInputDevices(&[page], size) } {
            eprintln!("keyboard keys: {e}");
        }
    }
    /// Registered once; let go only for a fullscreen game (see logic::hold_f6).
    pub fn hotkey(&self, on: bool, key: (u32, u32)) -> bool {
        self.hotkey_id(1, on, key)
    }
    /// Hotkey `id` (1: F6, 2: the capture shortcut) on or off.
    pub fn hotkey_id(&self, id: i32, on: bool, (mods, vk): (u32, u32)) -> bool {
        // SAFETY: our own window and id. A failure means another app holds the key.
        unsafe {
            if on {
                RegisterHotKey(Some(self.0), id, HOT_KEY_MODIFIERS(mods), vk).is_ok()
            } else {
                UnregisterHotKey(Some(self.0), id).is_ok()
            }
        }
    }
}

thread_local! { static FOREGROUND: Cell<bool> = const { Cell::new(false) }; }
pub fn take_foreground() -> bool {
    FOREGROUND.replace(false)
}
unsafe extern "system" fn foreground(
    _: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    FOREGROUND.set(true);
}
/// Foreground changes (out of context, delivered through this thread's message pump).
pub struct ForegroundHook(windows::Win32::UI::Accessibility::HWINEVENTHOOK);
impl Drop for ForegroundHook {
    fn drop(&mut self) {
        // SAFETY: our own hook handle.
        unsafe {
            let _ = windows::Win32::UI::Accessibility::UnhookWinEvent(self.0);
        }
    }
}
pub fn foreground_hook() -> ForegroundHook {
    use windows::Win32::UI::Accessibility::SetWinEventHook;
    // SAFETY: an out-of-context hook with a static callback that only sets a flag.
    ForegroundHook(unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    })
}
/// `p7-hud --quit` stops a running preview.
pub struct Exit(pub HANDLE);
impl Exit {
    const NAME: PCWSTR = w!(r"Local\GlassV2.P7Hud.Exit");
    /// None when a preview already runs.
    pub fn new() -> Result<Option<Self>> {
        // SAFETY: a named manual-reset event owned by this process.
        unsafe {
            let h = CreateEventW(None, true, false, Self::NAME)?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(h)?;
                return Ok(None);
            }
            Ok(Some(Self(h)))
        }
    }
    pub fn signal() -> Result<()> {
        // SAFETY: open, set and close our own named event.
        unsafe {
            let h = OpenEventW(EVENT_MODIFY_STATE, false, Self::NAME)?;
            let r = SetEvent(h);
            CloseHandle(h)?;
            r
        }
    }
    pub fn set(&self) -> bool {
        // SAFETY: our handle, zero-timeout check.
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}
impl Drop for Exit {
    fn drop(&mut self) {
        // SAFETY: our own handle.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

// ---- volume: endpoint callbacks on a COM worker (no polling)

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeEvents {
    tx: Sender<Ev>,
    wake: Wake,
    /// The microphone: only its mute changes count (0 on, 1 muted).
    mic: Option<std::sync::atomic::AtomicBool>,
}
impl IAudioEndpointVolumeCallback_Impl for VolumeEvents_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        // SAFETY: Windows passes a valid notification for the duration of this call.
        let Some(d) = (unsafe { data.as_ref() }) else {
            return Ok(());
        };
        let muted = d.bMuted.as_bool();
        let level = match &self.mic {
            Some(last) if last.swap(muted, std::sync::atomic::Ordering::Relaxed) == muted => {
                return Ok(());
            }
            Some(_) => Level {
                kind: Kind::Mic,
                value: 0.,
                flag: muted,
            },
            None => Level {
                kind: Kind::Volume,
                value: d.fMasterVolume,
                flag: muted,
            },
        };
        let _ = self.tx.send(Ev::Level(level));
        (self.wake)();
        Ok(())
    }
}
#[implement(IMMNotificationClient)]
struct DeviceEvents(Sender<()>, EDataFlow);
impl IMMNotificationClient_Impl for DeviceEvents_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == self.1 && role == eMultimedia {
            let _ = self.0.send(());
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}
/// The default output's volume (and its name), or with `mic` the default microphone's mute
/// (capture, multimedia: the one V1 and G-Helper switch). Rebound when the default changes.
pub fn watch_volume(tx: Sender<Ev>, wake: Wake, mic: bool) {
    let flow = if mic { eCapture } else { eRender };
    std::thread::spawn(move || {
        // SAFETY: an MTA worker that keeps the callbacks registered until the process ends.
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
            return;
        }
        retry(|| {
            // SAFETY: COM objects used on this MTA worker only.
            unsafe { volume_session(&tx, &wake, mic, flow) }
        })
    });
}
/// Runs `session` again after an error, waiting 1, 2, 4 ... 60 s (back to 1 s after a
/// session that lasted a minute).
fn retry(mut session: impl FnMut() -> Result<()>) {
    let mut wait = std::time::Duration::from_secs(1);
    loop {
        let began = std::time::Instant::now();
        if session().is_ok() {
            return;
        }
        if began.elapsed() > std::time::Duration::from_secs(60) {
            wait = std::time::Duration::from_secs(1);
        }
        std::thread::sleep(wait);
        wait = (wait * 2).min(std::time::Duration::from_secs(60));
    }
}
/// # Safety
/// Call on an MTA thread.
unsafe fn volume_session(tx: &Sender<Ev>, wake: &Wake, mic: bool, flow: EDataFlow) -> Result<()> {
    // SAFETY: the caller's MTA; callbacks stay registered until this returns.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let (again, rebind) = std::sync::mpsc::channel();
        let client: IMMNotificationClient = DeviceEvents(again, flow).into();
        devices.RegisterEndpointNotificationCallback(&client)?;
        let mut wait = std::time::Duration::from_secs(1);
        loop {
            // No microphone yet: wait for one to become the default.
            let bound = (|| -> Result<_> {
                let device = devices.GetDefaultAudioEndpoint(flow, eMultimedia)?;
                let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
                if !mic {
                    let mut value = device
                        .OpenPropertyStore(STGM_READ)?
                        .GetValue(&PKEY_Device_FriendlyName)?;
                    let mut name = [0u16; 256];
                    let read = PropVariantToString(&value, &mut name);
                    PropVariantClear(&mut value)?;
                    if read.is_ok() {
                        let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                        let _ = tx.send(Ev::Device(String::from_utf16_lossy(&name[..len])));
                        wake();
                    }
                }
                let callback: IAudioEndpointVolumeCallback = VolumeEvents {
                    tx: tx.clone(),
                    wake: wake.clone(),
                    mic: mic.then(|| {
                        std::sync::atomic::AtomicBool::new(
                            endpoint.GetMute().is_ok_and(|m| m.as_bool()),
                        )
                    }),
                }
                .into();
                endpoint.RegisterControlChangeNotify(&callback)?;
                Ok((endpoint, callback))
            })();
            // Bound: wait for a new default. Not bound (no device, a driver busy): also
            // try again on a growing timer, never wait forever on a failed bind.
            let next = if bound.is_ok() {
                rebind.recv().map_err(|_| ())
            } else {
                match rebind.recv_timeout(wait) {
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(()),
                    _ => Ok(()),
                }
            };
            wait = if bound.is_ok() {
                std::time::Duration::from_secs(1)
            } else {
                (wait * 2).min(std::time::Duration::from_secs(60))
            };
            while rebind.try_recv().is_ok() {}
            if let Ok((endpoint, callback)) = &bound {
                let _ = endpoint.UnregisterControlChangeNotify(callback);
            }
            if next.is_err() {
                let _ = devices.UnregisterEndpointNotificationCallback(&client);
                return Err(E_FAIL.into());
            }
        }
    }
}

// ---- charger: a power-setting callback (no window, no polling)

static POWER: std::sync::OnceLock<(Sender<Ev>, Wake, std::sync::atomic::AtomicU32)> =
    std::sync::OnceLock::new();
const ACDC: GUID = GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548);
/// The screen's state, the power plan and the energy saver: what makes Windows change the
/// brightness by itself.
const DISPLAY: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);
const PLAN: GUID = GUID::from_u128(0x245d8541_3943_4422_b025_13a784f679b7);
const SAVER: GUID = GUID::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5);
static SIGNS: std::sync::Mutex<Signs> = std::sync::Mutex::new(Signs {
    key: None,
    dim: false,
    woke: None,
    plan: None,
    shown: None,
});
fn signs() -> std::sync::MutexGuard<'static, Signs> {
    SIGNS.lock().unwrap_or_else(|e| e.into_inner())
}
unsafe extern "system" fn power_changed(
    _: *const core::ffi::c_void,
    _: u32,
    setting: *const core::ffi::c_void,
) -> u32 {
    use windows::Win32::System::Power::POWERBROADCAST_SETTING;
    // SAFETY: Windows passes a POWERBROADCAST_SETTING whose data is one DWORD (a plan's: a GUID,
    // longer), valid for this call. ACDC: 0 charger, 1 battery, 2 UPS.
    let (what, source) = unsafe {
        let s = setting.cast::<POWERBROADCAST_SETTING>();
        if s.is_null() || (*s).DataLength < 4 {
            return 0;
        }
        (
            std::ptr::read_unaligned(std::ptr::addr_of!((*s).PowerSetting)),
            std::ptr::read_unaligned(std::ptr::addr_of!((*s).Data).cast::<u32>()),
        )
    };
    if what != ACDC {
        let now = Some(std::time::Instant::now());
        let mut signs = signs();
        if what == DISPLAY {
            // 0 off, 1 on, 2 dimmed.
            if signs.dim && source == 1 {
                signs.woke = now;
            }
            signs.dim = source != 1;
        } else {
            signs.plan = now;
        }
        return 0;
    }
    if let Some((tx, wake, last)) = POWER.get() {
        // The first call (at registration) only reports the current source.
        let before = last.swap(source, std::sync::atomic::Ordering::Relaxed);
        if before != u32::MAX && before != source {
            let _ = tx.send(Ev::Power(source == 0));
            wake();
        }
    }
    0
}
pub fn watch_power(tx: Sender<Ev>, wake: Wake) {
    use windows::Win32::System::Power::*;
    if POWER
        .set((tx, wake, std::sync::atomic::AtomicU32::new(u32::MAX)))
        .is_err()
    {
        return;
    }
    // Lives as long as the process (the registration is never undone).
    let params = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(power_changed),
        Context: std::ptr::null_mut(),
    }));
    for what in [ACDC, DISPLAY, PLAN, SAVER] {
        let mut handle = std::ptr::null_mut();
        // SAFETY: the parameters are leaked (static) and the callback only reads its argument.
        unsafe {
            let _ = PowerSettingRegisterNotification(
                &what,
                DEVICE_NOTIFY_CALLBACK,
                HANDLE(std::ptr::from_mut(params).cast()),
                &mut handle,
            );
        }
    }
}
/// The battery level, None without a battery.
pub fn battery_percent() -> Option<u8> {
    let mut s = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    // SAFETY: a stack output.
    unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut s) }.ok()?;
    (s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent)
}
fn on_charger() -> bool {
    let mut s = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    // SAFETY: a stack output.
    unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut s) }.is_ok()
        && s.ACLineStatus == 1
}

// ---- keyboard light and power mode: G-Helper saves each key step and mode to its config.json

/// The active power mode's name (glass-sys never returns raw custom labels).
fn active_mode() -> Option<String> {
    let plans = glass_sys::panel_data::plans().ok()?;
    plans.into_iter().find(|p| p.active).map(|p| p.name)
}

/// What config.json last said, to report only real changes.
struct ConfigWatch {
    last: [Option<u8>; 2],
    mode: Option<String>,
    saved: Option<std::time::SystemTime>,
}
impl ConfigWatch {
    /// One wake of the folder watcher. `at` is config.json's modified time: nothing is read
    /// while it stands still (G-Helper's logs change in the same folder).
    fn step(
        &mut self,
        at: Option<std::time::SystemTime>,
        levels: impl FnOnce() -> [Option<u8>; 2],
        mode: impl FnOnce() -> Option<String>,
        charging: bool,
    ) -> Vec<Level> {
        let mut out = Vec::new();
        if at == self.saved {
            return out;
        }
        self.saved = at;
        let now = levels();
        if let Some(lv) = crate::logic::keyboard_change(self.last, now, charging) {
            out.push(Level {
                kind: Kind::Keyboard,
                value: f32::from(lv) / 3.,
                flag: false,
            });
        }
        if now != [None, None] {
            self.last = now;
        }
        let new_mode = mode();
        if let Some(value) = crate::logic::mode_change(self.mode.as_deref(), new_mode.as_deref()) {
            out.push(Level {
                kind: Kind::Mode,
                value,
                flag: false,
            });
        }
        if new_mode.is_some() {
            self.mode = new_mode;
        }
        out
    }
}

/// G-Helper saves by renaming a temp file over config.json, which is only a name change.
const CONFIG_EVENTS: FILE_NOTIFY_CHANGE = FILE_NOTIFY_CHANGE(
    FILE_NOTIFY_CHANGE_FILE_NAME.0 | FILE_NOTIFY_CHANGE_LAST_WRITE.0 | FILE_NOTIFY_CHANGE_SIZE.0,
);
/// A change notification on one folder; the caller closes it.
fn config_events(dir: &Path) -> windows::core::Result<HANDLE> {
    // SAFETY: a path that outlives the call.
    unsafe { FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), false, CONFIG_EVENTS) }
}

/// The keyboard light last shown or saved, as `keyboard_levels` gives it.
fn light() -> std::sync::MutexGuard<'static, [Option<u8>; 2]> {
    static LIGHT: std::sync::Mutex<[Option<u8>; 2]> = std::sync::Mutex::new([None, None]);
    LIGHT.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn watch_keyboard(tx: Sender<Ev>, wake: Wake) {
    let Some(dir) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("GHelper")) else {
        return;
    };
    let file = dir.join("config.json");
    let stamp = move || std::fs::metadata(&file).and_then(|m| m.modified()).ok();
    let read = glass_sys::system_toasts::keyboard_levels;
    if !dir.is_dir() {
        return;
    }
    std::thread::spawn(move || {
        // SAFETY: one change notification on G-Helper's folder, closed when the loop ends.
        unsafe {
            let Ok(h) = config_events(&dir) else {
                return;
            };
            *light() = read();
            let mut watch = ConfigWatch {
                last: *light(),
                mode: active_mode(),
                saved: stamp(),
            };
            while WaitForSingleObject(h, INFINITE) == WAIT_OBJECT_0 {
                // One save is several write events.
                std::thread::sleep(std::time::Duration::from_millis(120));
                let _ = FindNextChangeNotification(h);
                // A key's level was shown at the press; this is its save, 2 s later.
                watch.last = *light();
                let changes = watch.step(stamp(), read, active_mode, on_charger());
                *light() = watch.last;
                for level in changes {
                    let _ = tx.send(Ev::Level(level));
                    wake();
                }
            }
            let _ = FindCloseChangeNotification(h);
        }
    });
}

// ---- brightness: WMI brightness events, blocking on a worker (no polling)

pub fn watch_brightness(tx: Sender<Ev>, wake: Wake) {
    std::thread::spawn(move || {
        // SAFETY: an MTA worker.
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
            return;
        }
        let mut last = None;
        // WMI can take 20 s+ to connect at sign-in, and drops out on driver changes.
        retry(|| {
            // SAFETY: COM objects used on this MTA worker only.
            unsafe {
                wmi_events("WmiMonitorBrightnessEvent", w!("Brightness"), |raw| {
                    let was = last.replace(raw);
                    if !signs().news(was, raw, std::time::Instant::now()) {
                        return;
                    }
                    let asked = |pause: u64| {
                        std::thread::sleep(std::time::Duration::from_millis(pause));
                        let (now, signs) = (std::time::Instant::now(), signs());
                        (signs.asked(now), signs.sure(now))
                    };
                    // Windows may tell of a new plan or a dimmed screen just after the change.
                    let show = match asked(0) {
                        (true, false) => asked(150).0,
                        (show, _) => show,
                    };
                    if show {
                        show_brightness(&tx, &wake, raw.min(100) as f32 / 100.);
                    }
                })
            }
        })
    });
}
fn show_brightness(tx: &Sender<Ev>, wake: &Wake, value: f32) {
    signs().shown = Some(std::time::Instant::now());
    let _ = tx.send(Ev::Level(Level {
        kind: Kind::Brightness,
        value,
        flag: false,
    }));
    wake();
}
/// A light key as it came: over HID (true) or WMI, its number, Shift held, when.
type KeyPress = (bool, u32, bool, std::time::Instant);
static KEYS: std::sync::OnceLock<Sender<KeyPress>> = std::sync::OnceLock::new();
/// When the last light key was pressed: these never count as Windows input.
static PRESSED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
fn key_code(hid: bool, code: u32) {
    // SAFETY: a plain key-state read.
    let shift = unsafe { GetAsyncKeyState(i32::from(VK_SHIFT.0)) } < 0;
    if let Some(keys) = KEYS.get() {
        let _ = keys.send((hid, code, shift, std::time::Instant::now()));
    }
}
/// Time since the last light key; far in the past when there was none.
pub fn since_light_key() -> std::time::Duration {
    PRESSED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .map_or(std::time::Duration::MAX, |at| at.elapsed())
}
/// One raw-input message: every report in it.
fn key_report(l: LPARAM) {
    let mut buf = [0u64; 64];
    let mut size = size_of_val(&buf) as u32;
    // SAFETY: Windows writes at most `size` bytes into an aligned buffer that is large enough
    // for the header; the reports are read only inside what it says it wrote.
    unsafe {
        let got = GetRawInputData(
            HRAWINPUT(l.0 as _),
            RID_INPUT,
            Some(buf.as_mut_ptr().cast()),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        );
        if got == u32::MAX || (got as usize) < size_of::<RAWINPUTHEADER>() + 8 {
            return;
        }
        let input = buf.as_ptr().cast::<RAWINPUT>();
        if (*input).header.dwType != RIM_TYPEHID.0 {
            return;
        }
        let hid = std::ptr::addr_of!((*input).data.hid);
        let (each, count) = ((*hid).dwSizeHid as usize, (*hid).dwCount as usize);
        let from = std::ptr::addr_of!((*hid).bRawData).cast::<u8>();
        let start = from.offset_from(buf.as_ptr().cast::<u8>()) as usize;
        let end = (got as usize).min(size_of_val(&buf));
        if each == 0 || start > end {
            return;
        }
        let bytes = std::slice::from_raw_parts(from, end - start);
        for report in bytes.chunks_exact(each).take(count) {
            if let Some(code) = crate::logic::light_code(report) {
                key_code(true, code);
            }
        }
    }
}
/// The laptop's own light keys, each shown at the press and on a worker (a read can take a
/// moment). They come from the ASUS keyboard itself (`Messages::light_keys`) or, on older
/// laptops, as the firmware's WMI event; neither needs an administrator.
pub fn watch_light_keys(tx: Sender<Ev>, wake: Wake) {
    let (keys, pressed) = std::sync::mpsc::channel::<KeyPress>();
    if KEYS.set(keys).is_err() {
        return;
    }
    std::thread::spawn(move || {
        // SAFETY: an MTA worker.
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
            return;
        }
        let mut once = crate::logic::Once::default();
        for (hid, event, shift, at) in pressed {
            if let Some(key) = crate::logic::light_key(event, shift)
                && once.news(hid, event, at)
            {
                *PRESSED.lock().unwrap_or_else(|e| e.into_inner()) = Some(at);
                light_key_pressed(key, &tx, &wake);
            }
        }
    });
    watch_firmware_keys();
}
/// The firmware's event, blocking on a worker. A PC without it has no such class: the worker ends.
fn watch_firmware_keys() {
    std::thread::spawn(move || {
        // SAFETY: an MTA worker.
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
            return;
        }
        retry(|| {
            // SAFETY: COM objects used on this MTA worker only.
            let session = unsafe {
                wmi_events("AsusAtkWmiEvent", w!("EventID"), |event| {
                    key_code(false, event);
                })
            };
            match session {
                Err(e) if NEVER.contains(&e.code().0) => Ok(()),
                other => other,
            }
        })
    });
}
/// WMI's "invalid class" and "access denied": waiting changes neither.
const NEVER: [i32; 3] = [
    WBEM_E_INVALID_CLASS.0,
    WBEM_E_ACCESS_DENIED.0,
    E_ACCESSDENIED.0,
];
fn light_key_pressed(key: LightKey, tx: &Sender<Ev>, wake: &Wake) {
    if key == LightKey::Screen {
        let now = std::time::Instant::now();
        let read = {
            let mut signs = signs();
            signs.key = Some(now);
            signs.read(now)
        };
        if !read {
            return;
        }
        // At its limit the key changes nothing and Windows sends no brightness event.
        std::thread::sleep(std::time::Duration::from_millis(100));
        if let Ok(Some(now)) = glass_sys::status::panel_brightness() {
            show_brightness(tx, wake, now);
        }
        return;
    }
    let level = {
        let mut last = light();
        // Only G-Helper sets the light from these keys; without its file the level is unknown.
        if *last == [None, None] {
            return;
        }
        let own = &mut last[usize::from(!on_charger())];
        // 1: its own start value, for a power source it has saved nothing for yet.
        let Some(level) = crate::logic::light_after(key, own.unwrap_or(1)) else {
            return;
        };
        *own = Some(level);
        level
    };
    let _ = tx.send(Ev::Level(Level {
        kind: Kind::Keyboard,
        value: f32::from(level) / 3.,
        flag: false,
    }));
    wake();
}
/// Every event of a ROOT\WMI `class`, as the number in its `property`, until an error.
/// # Safety
/// Call on an MTA thread.
unsafe fn wmi_events(class: &str, property: PCWSTR, mut each: impl FnMut(u32)) -> Result<()> {
    // SAFETY: one WMI enumerator; each event object is read once.
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let empty = BSTR::new();
        let services = locator.ConnectServer(
            &BSTR::from(r"ROOT\WMI"),
            &empty,
            &empty,
            &empty,
            0,
            &empty,
            None,
        )?;
        CoSetProxyBlanket(
            &services,
            10,
            0,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )?;
        let events = services.ExecNotificationQuery(
            &BSTR::from("WQL"),
            &BSTR::from(format!("SELECT * FROM {class}")),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )?;
        loop {
            let mut row = [None];
            let mut count = 0;
            events.Next(-1, &mut row, &mut count).ok()?;
            let Some(item) = row[0].take() else { continue };
            let mut value = VARIANT::default();
            item.Get(property, 0, &mut value, None, None)?;
            let raw = if value.Anonymous.Anonymous.vt == VT_UI1 {
                u32::from(value.Anonymous.Anonymous.Anonymous.bVal)
            } else {
                u32::try_from(&value)?
            };
            each(raw);
        }
    }
}

// ---- folders

fn known(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the shell allocates the string; it is freed after the copy.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from)
    }
}
/// Pictures\Screenshots (it can be moved).
pub fn screenshots() -> Option<PathBuf> {
    known(&FOLDERID_Screenshots)
}
fn reg_string(root: HKEY, key: &str, value: Option<&str>) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut bytes = (buf.len() * 2) as u32;
    let value = value.map(HSTRING::from);
    // SAFETY: a bounded REG_SZ read into a stack buffer.
    let ok = unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(key),
            value
                .as_ref()
                .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    let len = (bytes as usize / 2).saturating_sub(1).min(buf.len());
    (ok.is_ok() && len > 0).then(|| String::from_utf16_lossy(&buf[..len]))
}
fn expand(s: &str) -> String {
    let mut out = [0u16; 1024];
    // SAFETY: a bounded output buffer; the result length is checked.
    let n = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(s), Some(&mut out)) } as usize;
    if n == 0 || n > out.len() {
        return s.into();
    }
    String::from_utf16_lossy(&out[..n - 1])
}
pub fn lightshot_folder() -> Option<PathBuf> {
    reg_string(
        HKEY_CURRENT_USER,
        r"Software\SkillBrains\Lightshot",
        Some("LastSavedDir"),
    )
    .map(PathBuf::from)
    .filter(|p| p.is_dir())
}
pub struct ShareX {
    pub exe: String,
    personal: String,
}
impl ShareX {
    pub fn find() -> Option<Self> {
        let mut tries = vec![];
        for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
            tries.extend(reg_string(
                root,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\ShareX.exe",
                None,
            ));
        }
        for (var, tail) in [
            ("ProgramFiles", r"ShareX\ShareX.exe"),
            ("ProgramFiles(x86)", r"ShareX\ShareX.exe"),
            ("LOCALAPPDATA", r"Programs\ShareX\ShareX.exe"),
        ] {
            if let Some(base) = std::env::var_os(var) {
                tries.push(Path::new(&base).join(tail).to_string_lossy().into_owned());
            }
        }
        let exe = crate::logic::pick_exe(&tries, |p| Path::new(p).is_file())?;
        let personal = [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
            .into_iter()
            .find_map(|root| reg_string(root, r"SOFTWARE\ShareX", Some("PersonalPath")))
            .filter(|p| !p.trim().is_empty())
            .map(|p| expand(&p))
            .unwrap_or_else(|| {
                // ShareX's docs: Documents\ShareX; Documents can be moved (OneDrive).
                let moved = known(&FOLDERID_Documents).map(|d| d.join("ShareX"));
                let plain = known(&FOLDERID_Profile).map(|d| d.join(r"Documents\ShareX"));
                match (moved, plain) {
                    (Some(m), Some(p)) if !m.is_dir() && p.is_dir() => p,
                    (Some(m), _) => m,
                    (None, p) => p.unwrap_or_default(),
                }
                .to_string_lossy()
                .into_owned()
            });
        Some(Self { exe, personal })
    }
    fn config(&self) -> Option<String> {
        std::fs::read_to_string(Path::new(&self.personal).join("ApplicationConfig.json")).ok()
    }
    /// Pictures only when ShareX won't upload them by itself.
    pub fn usable(&self) -> bool {
        !crate::logic::uploads_every_capture(self.config().as_deref())
    }
    pub fn folder(&self) -> PathBuf {
        PathBuf::from(expand(&crate::logic::sharex_folder(
            &self.personal,
            self.config().as_deref(),
        )))
    }
    /// A second ShareX.exe only hands `args` to the one already running and quits. That one
    /// got no key press, so Windows kept its region picker and after-capture menu behind the
    /// front app (the picker unseen, the capture waiting on a menu nobody saw). This process
    /// just got the hotkey, so it may pass the front on: to the running one and the new one.
    pub fn run(&self, args: &[&str]) -> bool {
        // shortcut: the running ShareX is found by its overlay window's class (ShareX 22.5);
        // another version without it still gets the new process's allowance below.
        // SAFETY: a class lookup and a pid read on a borrowed handle; the allowance only lets
        // that process take the front once.
        unsafe {
            let mut after = None;
            for _ in 0..16 {
                let Ok(h) = FindWindowExW(None, after, w!("ShareX.NativeOverlay"), None) else {
                    break;
                };
                after = Some(h);
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                // A class name alone does not identify the running receiver.
                if pid != 0 && exe_of(h).eq_ignore_ascii_case(&self.exe) {
                    let _ = AllowSetForegroundWindow(pid);
                    break;
                }
            }
        }
        let Ok(child) = std::process::Command::new(&self.exe).args(args).spawn() else {
            return false;
        };
        // SAFETY: as above, for the process just started.
        let _ = unsafe { AllowSetForegroundWindow(child.id()) };
        true
    }
}
/// Opens a screenshot for editing: ShareX's editor, else Snipping Tool's, else the picture app.
pub fn edit(file: &Path) {
    let name = file.to_string_lossy();
    let sharex = ShareX::find();
    let mut key = HKEY::default();
    // SAFETY: a read-only existence check of a fixed key; an opened handle is closed at once.
    let snip = unsafe {
        let ok = RegOpenKeyExW(
            HKEY_CLASSES_ROOT,
            w!("ms-screensketch"),
            None,
            KEY_READ,
            &mut key,
        )
        .is_ok();
        if ok {
            let _ = RegCloseKey(key);
        }
        ok
    };
    match (crate::logic::editor(&name, sharex.is_some(), snip), sharex) {
        (crate::logic::Editor::ShareX, Some(s)) => {
            if !s.run(&["-ImageEditor", &name]) {
                shell_open(&name);
            }
        }
        (crate::logic::Editor::Open(target), _) => {
            shell_open(&target);
        }
        _ => {}
    }
}
pub fn shell_open(target: &str) -> bool {
    // SAFETY: a fixed verb on a caller-chosen absolute file or a fixed system URI.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(target),
            None,
            None,
            SW_SHOWNORMAL,
        )
        .0 as usize
            > 32
    }
}

/// New screenshots in a folder: a blocking directory read on a worker (no polling).
pub fn watch_folder(dir: PathBuf, deep: bool, lightshot: bool, tx: Sender<Ev>, wake: Wake) {
    std::thread::spawn(move || -> Result<()> {
        // SAFETY: one directory handle owned by this worker; the buffer is u32-aligned and
        // each record is bounds-checked against the bytes Windows returned.
        unsafe {
            let handle = CreateFileW(
                &HSTRING::from(dir.as_os_str()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )?;
            let mut buf = vec![0u32; 16 * 1024];
            loop {
                let mut got = 0;
                if ReadDirectoryChangesW(
                    handle,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * 4) as u32,
                    deep,
                    FILE_NOTIFY_CHANGE_FILE_NAME,
                    Some(&mut got),
                    None,
                    None,
                )
                .is_err()
                {
                    let _ = CloseHandle(handle);
                    return Ok(());
                }
                let bytes = std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), got as usize);
                let mut at = 0usize;
                while at + 12 <= bytes.len() {
                    let word = |i: usize| {
                        u32::from_le_bytes([
                            bytes[at + i],
                            bytes[at + i + 1],
                            bytes[at + i + 2],
                            bytes[at + i + 3],
                        ])
                    };
                    let (next, action, len) = (word(0) as usize, word(4), word(8) as usize);
                    let name: Vec<u16> = bytes
                        .get(at + 12..at + 12 + len)
                        .unwrap_or_default()
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c))
                        .collect();
                    let name = String::from_utf16_lossy(&name);
                    if [FILE_ACTION_ADDED.0, FILE_ACTION_RENAMED_NEW_NAME.0].contains(&action)
                        && crate::logic::counts(&name, lightshot)
                    {
                        let _ = tx.send(Ev::File(dir.join(&name).to_string_lossy().into()));
                        wake();
                    }
                    if next == 0 {
                        break;
                    }
                    at += next;
                }
            }
        }
    });
}

// ---- pictures

/// Decoder-ready bytes. Add the BMP header during the one required clipboard copy.
pub struct Clip {
    bytes: Vec<u8>,
    png: bool,
}
/// A screenshot tool (not this process) put the clipboard's new contents there.
pub fn clipboard_from_tool() -> bool {
    // SAFETY: borrowed handles, read only.
    let owner = unsafe { GetClipboardOwner() }
        .map(exe_of)
        .unwrap_or_default();
    let own =
        std::env::current_exe().is_ok_and(|e| owner.eq_ignore_ascii_case(&e.to_string_lossy()));
    !own && crate::logic::from_tool(&owner, &foreground_exe())
}
/// The clipboard image: PNG when offered, else the DIB.
pub fn read_clipboard(hwnd: HWND) -> Option<Clip> {
    // SAFETY: the clipboard is opened and closed here; the global memory is locked only
    // for the copy, and its size bounds the read.
    unsafe {
        let png = RegisterClipboardFormatW(w!("PNG"));
        if !open_clipboard(hwnd) {
            return None;
        }
        let read = |format: u32| -> Option<Vec<u8>> {
            IsClipboardFormatAvailable(format).ok()?;
            let h = HGLOBAL(GetClipboardData(format).ok()?.0);
            let size = GlobalSize(h);
            if size == 0 || size > 256 << 20 {
                return None;
            }
            let p = GlobalLock(h);
            if p.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(p.cast::<u8>(), size);
            let v = if format == png {
                Some(bytes.to_vec())
            } else {
                bmp(bytes)
            };
            let _ = GlobalUnlock(h);
            v
        };
        let clip = (png != 0)
            .then(|| read(png))
            .flatten()
            .map(|bytes| Clip { bytes, png: true })
            .or_else(|| read(u32::from(CF_DIB.0)).map(|bytes| Clip { bytes, png: false }));
        let _ = CloseClipboard();
        clip
    }
}
/// A DIB with a BMP file header in front, for WIC's BMP decoder.
fn bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let u =
        |i: usize| -> Option<u32> { Some(u32::from_le_bytes(dib.get(i..i + 4)?.try_into().ok()?)) };
    let header = u(0)?;
    let bits = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?);
    let (compression, used) = (u(16)?, u(32)?);
    let masks = if header == 40 && compression == 3 {
        12
    } else {
        0
    };
    let colors = if used > 0 {
        used
    } else if bits <= 8 {
        1 << bits
    } else {
        0
    };
    // Header fields come from another app: no overflow, and the offset stays inside the data.
    let offset = colors
        .checked_mul(4)?
        .checked_add(header)?
        .checked_add(masks)?
        .checked_add(14)?;
    let total = u32::try_from(dib.len()).ok()?.checked_add(14)?;
    if offset > total {
        return None;
    }
    let mut out = Vec::with_capacity(dib.len() + 14);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(dib);
    Some(out)
}
fn wic() -> Result<IWICImagingFactory> {
    // SAFETY: the UI thread is an STA (glass-ui's dispatcher queue).
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}
fn frame_of(factory: &IWICImagingFactory, clip: &Clip) -> Result<IWICBitmapFrameDecode> {
    // SAFETY: SHCreateMemStream copies the bytes into a stream it owns.
    unsafe {
        let stream =
            SHCreateMemStream(Some(&clip.bytes)).ok_or(windows::core::Error::from(E_FAIL))?;
        factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)?
            .GetFrame(0)
    }
}
/// The picture fitted for the card: premultiplied BGRA at twice the DIP size (sharp at 200 %).
pub struct Picture {
    pub dip: (u32, u32),
    pub px: (u32, u32),
    pub bgra: std::sync::Arc<[u8]>,
}
fn picture(factory: &IWICImagingFactory, source: &IWICBitmapSource) -> Result<Picture> {
    // SAFETY: sizes are bounded before the exact BGRA buffer is allocated.
    unsafe {
        let (mut w, mut h) = (0, 0);
        source.GetSize(&mut w, &mut h)?;
        if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) {
            return Err(E_INVALIDARG.into());
        }
        let dip = crate::logic::fit(
            w,
            h,
            crate::shot::CARD - 2 * crate::shot::PAD,
            crate::shot::MAX_PIC,
        );
        let px = (dip.0 * 2, dip.1 * 2);
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(
            source,
            px.0,
            px.1,
            WICBitmapInterpolationModeHighQualityCubic,
        )?;
        let pbgra = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &scaler)?;
        let mut bgra = vec![0; (px.0 * px.1 * 4) as usize];
        pbgra.CopyPixels(std::ptr::null(), px.0 * 4, &mut bgra)?;
        Ok(Picture {
            dip,
            px,
            bgra: bgra.into(),
        })
    }
}
pub fn clip_picture(clip: &Clip) -> Result<Picture> {
    let factory = wic()?;
    picture(&factory, &frame_of(&factory, clip)?.cast()?)
}
pub fn file_picture(path: &Path) -> Result<Picture> {
    let factory = wic()?;
    // SAFETY: WIC opens the file read-only for this decode.
    let frame = unsafe {
        factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnLoad,
            )?
            .GetFrame(0)?
    };
    picture(&factory, &frame.cast()?)
}
thread_local! { static OWN: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) }; }
/// A file this process saved itself (a clipboard shot): its folder notice is not a new shot.
pub fn our_save(path: &Path) -> bool {
    let p = path.to_string_lossy().to_lowercase();
    OWN.with_borrow_mut(|own| {
        let found = own.iter().position(|o| *o == p);
        found.map(|i| own.remove(i)).is_some()
    })
}
/// Gives a key press back to the window in front (a game that turned fullscreen while F6
/// was still ours): F6 down and up.
pub fn send_f6() {
    let key = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_F6,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    };
    // SAFETY: two plain keyboard inputs from a stack array.
    unsafe {
        SendInput(
            &[key(false), key(true)],
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}
/// Saves a clipboard-only screenshot where V1 does (Pictures\Screenshots), as V1 names it.
pub fn save_clip(clip: &Clip) -> Option<PathBuf> {
    let dir = screenshots()?;
    std::fs::create_dir_all(&dir).ok()?;
    // SAFETY: GetLocalTime returns a copied value.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let name = crate::logic::shot_name(t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    // Never overwrites: the name is taken with create_new, " (2)", " (3)" ... when in use.
    let (path, mut out) = (1..100).find_map(|n| {
        let path = if n == 1 {
            dir.join(&name)
        } else {
            dir.join(format!("{} ({n}).png", name.trim_end_matches(".png")))
        };
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .ok()?;
        Some((path, file))
    })?;
    OWN.with_borrow_mut(|own| {
        // Folder notifications can be lost. Bound the pending self-save markers.
        if own.len() >= 64 {
            own.remove(0);
        }
        own.push(path.to_string_lossy().to_lowercase());
    });
    if clip.png {
        use std::io::Write;
        if out.write_all(&clip.bytes).is_err() {
            drop(out);
            let _ = std::fs::remove_file(&path);
            return None;
        }
        return Some(path);
    }
    drop(out);
    // SAFETY: one encoder writing one frame from a decoded source into the file reserved above.
    let encoded = (|| unsafe {
        let factory = wic().ok()?;
        let frame = frame_of(&factory, clip).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream
            .InitializeFromFilename(&HSTRING::from(path.as_os_str()), GENERIC_WRITE.0)
            .ok()?;
        let encoder = factory
            .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
            .ok()?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let mut out = None;
        encoder
            .CreateNewFrame(&mut out, std::ptr::null_mut())
            .ok()?;
        let out = out?;
        out.Initialize(None).ok()?;
        out.WriteSource(&frame, std::ptr::null()).ok()?;
        out.Commit().ok()?;
        encoder.Commit().ok()
    })();
    if encoded.is_none() {
        // Only the empty file this call created.
        let _ = std::fs::remove_file(&path);
        return None;
    }
    Some(path)
}
/// Drag the file into another app. True when it was dropped somewhere.
pub fn drag_out(owner: HWND, file: &Path) -> bool {
    // SAFETY: OLE scoped to this call; the shell's own data object for the item; copy only.
    unsafe {
        if OleInitialize(None).is_err() {
            return false;
        }
        let dropped = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(file), None)
            .and_then(|item| item.BindToHandler::<_, IDataObject>(None, &BHID_DataObject))
            .and_then(|data| SHDoDragDrop(Some(owner), &data, None, DROPEFFECT_COPY))
            .is_ok_and(|effect| effect != DROPEFFECT_NONE);
        OleUninitialize();
        dropped
    }
}

/// Another program often holds the clipboard open for a moment: five tries, 40 ms apart.
fn try_open(mut open: impl FnMut() -> bool, mut wait: impl FnMut()) -> bool {
    for left in (0..5).rev() {
        if open() {
            return true;
        }
        if left > 0 {
            wait();
        }
    }
    false
}
fn open_clipboard(hwnd: HWND) -> bool {
    try_open(
        // SAFETY: our own window; every successful open is closed by the caller.
        || unsafe { OpenClipboard(Some(hwnd)) }.is_ok(),
        || std::thread::sleep(std::time::Duration::from_millis(40)),
    )
}
#[test]
fn a_busy_clipboard_is_tried_again() {
    let (mut tries, mut waits) = (0, 0);
    assert!(try_open(
        || {
            tries += 1;
            tries == 3
        },
        || waits += 1
    ));
    assert_eq!((tries, waits), (3, 2));
    let mut tries = 0;
    assert!(!try_open(
        || {
            tries += 1;
            false
        },
        || {}
    ));
    assert_eq!(tries, 5);
}
/// Copy: the file and the picture (PNG bytes for modern apps, a DIB for the rest) to the
/// clipboard, as V1's Copy did.
pub fn copy_out(owner: HWND, file: &Path) -> bool {
    let wide: Vec<u16> = file.as_os_str().encode_wide().chain([0, 0]).collect();
    let header = std::mem::size_of::<DROPFILES>();
    let mut drop = vec![0u8; header];
    drop[..4].copy_from_slice(&(header as u32).to_le_bytes());
    drop[16..20].copy_from_slice(&1u32.to_le_bytes()); // fWide
    drop.extend(wide.iter().flat_map(|c| c.to_le_bytes()));
    let png = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        .then(|| std::fs::read(file).ok())
        .flatten();
    let dib = dib_of(file);
    // SAFETY: the clipboard is opened and closed here; each global block is filled before it is
    // handed over, and freed by us only when SetClipboardData did not take it.
    unsafe {
        if !open_clipboard(owner) {
            return false;
        }
        let _ = EmptyClipboard();
        let put = |format: u32, bytes: &[u8]| {
            let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else {
                return false;
            };
            let p = GlobalLock(g);
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast(), bytes.len());
                let _ = GlobalUnlock(g);
                if SetClipboardData(format, Some(HANDLE(g.0))).is_ok() {
                    return true;
                }
            }
            let _ = GlobalFree(Some(g));
            false
        };
        let mut copied = put(u32::from(CF_HDROP.0), &drop);
        if let Some(png) = &png {
            copied |= put(RegisterClipboardFormatW(w!("PNG")), png);
        }
        if let Some(dib) = &dib {
            copied |= put(u32::from(CF_DIB.0), dib);
        }
        CloseClipboard().is_ok() && copied
    }
}
/// The picture as a bottom-up 32-bit DIB.
fn dib_of(file: &Path) -> Option<Vec<u8>> {
    let factory = wic().ok()?;
    // SAFETY: WIC reads the file; sizes are bounded before the buffer is allocated.
    unsafe {
        let frame = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(file.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnLoad,
            )
            .ok()?
            .GetFrame(0)
            .ok()?;
        let bgra = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &frame).ok()?;
        let (mut w, mut h) = (0, 0);
        bgra.GetSize(&mut w, &mut h).ok()?;
        if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) {
            return None;
        }
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        bgra.CopyPixels(std::ptr::null(), w * 4, &mut pixels).ok()?;
        let mut out = Vec::with_capacity(40 + pixels.len());
        for v in [40u32, w, h] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(pixels.len() as u32).to_le_bytes());
        out.extend_from_slice(&[0; 16]);
        for row in pixels.chunks_exact((w * 4) as usize).rev() {
            out.extend_from_slice(row);
        }
        Some(out)
    }
}
/// Delete: to the Recycle Bin only. If the file can't be recycled (a drive without one),
/// Windows asks before deleting it for good (FOF_WANTNUKEWARNING); nothing else is asked.
pub fn recycle(owner: HWND, file: &Path) -> bool {
    let from: Vec<u16> = file.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        hwnd: owner,
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };
    // SAFETY: a double-null-terminated path that outlives the call.
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}

#[test]
fn clipboard_bmp_decodes_at_two_x_without_a_second_header() -> Result<()> {
    let _com = glass_sys::status::Worker::new()?;
    let mut dib = vec![0u8; 40 + 2880 * 1800 * 4];
    dib[..4].copy_from_slice(&40u32.to_le_bytes());
    dib[4..8].copy_from_slice(&2880u32.to_le_bytes());
    dib[8..12].copy_from_slice(&1800u32.to_le_bytes());
    dib[12] = 1;
    dib[14] = 32;
    let clip = Clip {
        bytes: bmp(&dib).expect("bitmap"),
        png: false,
    };
    drop(dib);
    let thumbnail = clip_picture(&clip)?;
    assert_eq!(thumbnail.px, (thumbnail.dip.0 * 2, thumbnail.dip.1 * 2));
    assert!(thumbnail.px.0 > thumbnail.px.1);
    Ok(())
}

#[test]
fn bmp_header_offsets() {
    let mut dib = vec![0u8; 40 + 12 + 4];
    dib[0] = 40;
    dib[14] = 32;
    let file = bmp(&dib).expect("header");
    assert_eq!(&file[..2], b"BM");
    assert_eq!(u32::from_le_bytes(file[10..14].try_into().expect("4")), 54);
    dib[16] = 3; // BI_BITFIELDS: three masks follow the header
    let file = bmp(&dib).expect("header");
    assert_eq!(u32::from_le_bytes(file[10..14].try_into().expect("4")), 66);
    assert!(bmp(&[0; 10]).is_none());
    // Hostile header fields: no overflow, no offset past the data.
    dib[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(bmp(&dib).is_none());
    dib[0] = 40;
    dib[1..4].fill(0);
    dib[32..36].copy_from_slice(&0x4000_0000u32.to_le_bytes());
    assert!(bmp(&dib).is_none());
}

#[test]
fn config_watch_reports_only_real_changes() {
    use std::time::{Duration, SystemTime};
    let at = |s| Some(SystemTime::UNIX_EPOCH + Duration::from_secs(s));
    let mut w = ConfigWatch {
        last: [Some(1), Some(1)],
        mode: Some("Silent".into()),
        saved: at(0),
    };
    let turbo = || Some("Turbo".to_owned());
    // The same stamp (a log file woke us): neither reader runs.
    assert!(
        w.step(at(0), || panic!("levels"), || panic!("mode"), true)
            .is_empty()
    );
    let out = w.step(at(1), || [Some(1), Some(1)], turbo, true);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].kind, Kind::Mode);
    assert_eq!(crate::logic::mode_of(out[0].value).0, "Turbo");
    assert!(w.step(at(2), || [Some(1), Some(1)], turbo, true).is_empty());
    let out = w.step(at(3), || [Some(3), Some(3)], turbo, true);
    assert_eq!(out.len(), 1);
    assert_eq!((out[0].kind, out[0].value), (Kind::Keyboard, 1.));
    // Unreadable: the baselines are kept, so the next good read still reports.
    assert!(w.step(at(4), || [None, None], || None, true).is_empty());
    assert_eq!(w.last, [Some(3), Some(3)]);
    let out = w.step(at(5), || [Some(3), Some(3)], || Some("Silent".into()), true);
    assert_eq!(out.len(), 1);
    // A watcher that started unreadable only takes its baseline.
    w.mode = None;
    assert!(w.step(at(6), || [Some(3), Some(3)], turbo, true).is_empty());
}

#[test]
fn a_save_by_rename_wakes_the_config_watcher() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-config-watch-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    // G-Helper's save: write config.json.tmp, then rename it over config.json.
    std::fs::write(dir.join("config.json.tmp"), "{}")?;
    let h = config_events(&dir).map_err(std::io::Error::other)?;
    std::fs::rename(dir.join("config.json.tmp"), dir.join("config.json"))?;
    // SAFETY: our own notification handle, closed once.
    let woke = unsafe {
        let woke = WaitForSingleObject(h, 2000);
        let _ = FindCloseChangeNotification(h);
        woke
    };
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(woke, WAIT_OBJECT_0);
    Ok(())
}
