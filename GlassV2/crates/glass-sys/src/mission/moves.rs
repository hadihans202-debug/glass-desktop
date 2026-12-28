//! Private shell ABI isolated on one STA. Layout and IIDs checked against
//! Markus Scholtes, MIT, https://github.com/MScholtes/VirtualDesktop/blob/master/VirtualDesktop11-24H2.cs
//! A future build must earn a new entry. Never probe arbitrary vtable slots.
use super::*;
use std::{
    ffi::c_void,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows::{
    Win32::{
        System::{Com::*, Registry::*},
        UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager},
    },
    core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface},
};
type Raw = *mut c_void;
type Query = unsafe extern "system" fn(Raw, *const GUID, *const GUID, *mut Raw) -> HRESULT;
#[repr(C)]
struct Provider {
    base: IUnknown_Vtbl,
    query: Query,
}
#[repr(C)]
struct Desktops {
    base: IUnknown_Vtbl,
    count: unsafe extern "system" fn(Raw, *mut u32) -> HRESULT,
    move_view: unsafe extern "system" fn(Raw, Raw, Raw) -> HRESULT,
    can_move: unsafe extern "system" fn(Raw, Raw, *mut i32) -> HRESULT,
    skip: [usize; 8],
    find: unsafe extern "system" fn(Raw, *const GUID, *mut Raw) -> HRESULT,
}
#[repr(C)]
struct Views {
    base: IUnknown_Vtbl,
    skip: [usize; 3],
    get: unsafe extern "system" fn(Raw, HWND, *mut Raw) -> HRESULT,
}
#[repr(C)]
struct Pins {
    base: IUnknown_Vtbl,
    skip: [usize; 3],
    pinned: unsafe extern "system" fn(Raw, Raw, *mut i32) -> HRESULT,
}
#[derive(Clone, Copy)]
struct Version {
    manager: GUID,
    views: GUID,
    pins: GUID,
}
fn version(build: u32) -> Option<Version> {
    match build {
        26300 => Some(Version {
            manager: GUID::from_u128(0x53f5ca0b_158f_4124_900c_057158060b27),
            views: GUID::from_u128(0x1841c6d7_4f9d_42c0_af41_8747538f10e5),
            pins: GUID::from_u128(0x4ce81583_1e4c_4632_a621_07a53543148f),
        }),
        _ => None,
    }
}
fn build() -> Option<u32> {
    let mut data = [0u16; 16];
    let mut bytes = size_of_val(&data) as u32;
    // SAFETY: read a bounded system build string.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
    }
    String::from_utf16(&data[..data.iter().position(|&x| x == 0)?])
        .ok()?
        .parse()
        .ok()
}
fn acquire(f: impl FnOnce(*mut Raw) -> HRESULT) -> Result<IUnknown> {
    let mut p = std::ptr::null_mut();
    f(&mut p).ok()?;
    if p.is_null() {
        return Err(E_NOINTERFACE.into());
    }
    // SAFETY: a successful COM out parameter transfers one reference.
    Ok(unsafe { IUnknown::from_raw(p) })
}
struct Shell {
    manager: IUnknown,
    views: IUnknown,
    pins: IUnknown,
    public: IVirtualDesktopManager,
}
impl Shell {
    fn connect(v: Version) -> Result<Self> {
        let cls = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
        let provider = GUID::from_u128(0x6d5140c1_7436_11ce_8034_00aa006009fa);
        // SAFETY: COM STA, requested service IID selects the matching layout.
        unsafe {
            let root = acquire(|out| {
                CoCreateInstanceRaw(
                    &cls,
                    std::ptr::null_mut(),
                    CLSCTX_LOCAL_SERVER.0,
                    &provider,
                    out,
                )
            })?;
            let query = |service: GUID, iid: GUID| {
                acquire(|out| {
                    ((**(root.as_raw() as *const *const Provider)).query)(
                        root.as_raw(),
                        &service,
                        &iid,
                        out,
                    )
                })
            };
            let shell = Self {
                manager: query(
                    GUID::from_u128(0xc5e0cdca_7b6e_41b2_9fc4_d93975cc467b),
                    v.manager,
                )?,
                views: query(v.views, v.views)?,
                pins: query(
                    GUID::from_u128(0xb5a399e7_1c87_46b8_88e9_fc5747b171bd),
                    v.pins,
                )?,
                public: CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL)?,
            };
            let mut count = 0;
            (shell.table().count)(shell.manager.as_raw(), &mut count).ok()?;
            let (ids, current) = desktops::order().ok_or(E_FAIL)?;
            if count as usize != ids.len() {
                return Err(E_FAIL.into());
            }
            shell.find(&ids[current])?;
            Ok(shell)
        }
    }
    fn table(&self) -> &Desktops {
        // SAFETY: manager is owned for this lifetime and acquired by the versioned IID.
        unsafe { &**(self.manager.as_raw() as *const *const Desktops) }
    }
    fn find(&self, id: &GUID) -> Result<IUnknown> {
        // SAFETY: vtable slot 14, immutable GUID and owned out reference.
        acquire(|out| unsafe { (self.table().find)(self.manager.as_raw(), id, out) })
    }
    fn send(&self, r: Request) -> Result<bool> {
        let (ids, current) = desktops::order().ok_or(E_ACCESSDENIED)?;
        if ids != r.ids
            || ids[current] != r.source
            || r.source == r.target
            || !ids.contains(&r.target)
            || r.app.pid == std::process::id()
            || !force::interactive(&r.app)
        {
            return Err(E_ACCESSDENIED.into());
        }
        let h = HWND(r.app.id as _);
        // SAFETY: typed, version-gated interfaces never leave this apartment.
        // A pinned app reports an all-desktops sentinel rather than the source ID.
        unsafe {
            if GetForegroundWindow() != HWND(r.owner as _)
                || self.public.GetWindowDesktopId(h)? != r.source
            {
                return Err(E_ACCESSDENIED.into());
            }
            let view = acquire(|out| {
                ((**(self.views.as_raw() as *const *const Views)).get)(self.views.as_raw(), h, out)
            })?;
            let mut pinned = 1;
            ((**(self.pins.as_raw() as *const *const Pins)).pinned)(
                self.pins.as_raw(),
                view.as_raw(),
                &mut pinned,
            )
            .ok()?;
            let mut allowed = 0;
            (self.table().can_move)(self.manager.as_raw(), view.as_raw(), &mut allowed).ok()?;
            let dest = self.find(&r.target)?;
            if pinned != 0
                || allowed == 0
                || r.app.hidden()?
                || GetForegroundWindow() != HWND(r.owner as _)
            {
                return Err(E_ACCESSDENIED.into());
            }
            (self.table().move_view)(self.manager.as_raw(), view.as_raw(), dest.as_raw()).ok()?;
            // Only a confirmed wrong desktop disables moves; a failed read
            // keeps its HRESULT so a gone window or transient error is not fatal.
            Ok(self.public.GetWindowDesktopId(h)? == r.target)
        }
    }
}
#[link(name = "ole32")]
unsafe extern "system" {
    #[link_name = "CoCreateInstance"]
    fn CoCreateInstanceRaw(
        cls: *const GUID,
        outer: Raw,
        context: u32,
        iid: *const GUID,
        out: *mut Raw,
    ) -> HRESULT;
}
struct Request {
    app: AppWindow,
    owner: isize,
    ids: Vec<GUID>,
    source: GUID,
    target: GUID,
}
fn disconnected(code: HRESULT) -> bool {
    // Shell restart can surface as disconnected object or RPC server unavailable.
    code == RPC_E_DISCONNECTED || code == HRESULT::from_win32(1722)
}
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Keep,
    Reconnect,
    Disable,
}
fn outcome(result: Result<bool>) -> Outcome {
    match result {
        Err(e) if disconnected(e.code()) => Outcome::Reconnect,
        Err(e) if matches!(e.code(), E_NOINTERFACE | E_NOTIMPL) => Outcome::Disable,
        Ok(false) => Outcome::Disable,
        // Changed membership, pinned views and focus loss refuse this request only.
        _ => Outcome::Keep,
    }
}
/// The window did not move: anything but a move Windows then confirmed.
fn refuses(result: &Result<bool>) -> bool {
    !matches!(result, Ok(true))
}
fn record(on: bool) {
    use std::io::Write;
    // Each Mission open builds a mover; log only real on/off transitions.
    static LAST: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    if LAST.swap(1 + u8::from(on), Ordering::AcqRel) == 1 + u8::from(on) {
        return;
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("v2-errors.txt")
    {
        let _ = writeln!(
            file,
            "{} desktop move {}",
            crate::error_log::stamp(),
            if on { "on" } else { "off" }
        );
    }
}
pub struct Mover {
    active: Arc<AtomicBool>,
    refused: Arc<AtomicBool>,
    tx: mpsc::SyncSender<Option<Request>>,
}
impl Mover {
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::sync_channel(1);
        let active = Arc::new(AtomicBool::new(false));
        let enabled = active.clone();
        let refused = Arc::new(AtomicBool::new(false));
        let denied = refused.clone();
        std::thread::spawn(move || {
            let Some(v) = build().and_then(version) else {
                record(false);
                return;
            };
            // SAFETY: one new thread and one matching uninitialize after COM references drop.
            unsafe {
                if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                    record(false);
                    return;
                }
                let publish = |on| {
                    enabled.store(on, Ordering::Release);
                    record(on);
                    wake();
                };
                let mut shell = None;
                let mut command = None;
                loop {
                    if let Some(r) = command {
                        if let Some(ref connected) = shell {
                            let result = Shell::send(connected, r);
                            // Before any wake, so the woken caller reads it.
                            if refuses(&result) {
                                denied.store(true, Ordering::Release);
                            }
                            match outcome(result) {
                                Outcome::Keep => wake(),
                                Outcome::Disable => {
                                    publish(false);
                                    break;
                                }
                                Outcome::Reconnect => {
                                    shell = None;
                                    publish(false);
                                }
                            }
                        } else {
                            // Queued behind the move that lost the shell: it did not happen.
                            denied.store(true, Ordering::Release);
                            wake();
                        }
                    } else if shell.is_none() {
                        match Shell::connect(v) {
                            Ok(connection) => {
                                shell = Some(connection);
                                publish(true);
                            }
                            Err(e) => {
                                publish(false);
                                if !disconnected(e.code()) {
                                    break;
                                }
                            }
                        }
                    }
                    let Ok(next) = rx.recv() else { break };
                    command = next;
                }
                drop(shell);
                CoUninitialize();
            }
        });
        Self {
            active,
            refused,
            tx,
        }
    }
    /// True once after a requested move did not happen.
    pub fn take_refused(&self) -> bool {
        self.refused.swap(false, Ordering::AcqRel)
    }
    pub fn reopen(&self) {
        if !self.available() {
            let _ = self.tx.try_send(None);
        }
    }
    pub fn available(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
    /// True when the move was taken on; `take_refused` then tells if it did not happen.
    pub fn request(
        &self,
        app: &AppWindow,
        owner: HWND,
        ids: &[GUID],
        from: usize,
        to: usize,
    ) -> bool {
        if self.available()
            && from != to
            && let (Some(source), Some(target)) = (ids.get(from), ids.get(to))
        {
            return self
                .tx
                .try_send(Some(Request {
                    app: app.clone(),
                    owner: owner.0 as isize,
                    ids: ids.to_vec(),
                    source: *source,
                    target: *target,
                }))
                .is_ok();
        }
        false
    }
}
#[test]
fn only_a_confirmed_move_is_not_refused() {
    assert!(!refuses(&Ok(true)));
    assert!(refuses(&Ok(false)));
    assert!(refuses(&Err(E_ACCESSDENIED.into())));
}
#[test]
fn the_move_log_line_has_its_time() {
    let source = include_str!("moves.rs");
    let record = &source[source.find("fn record(on").expect("record")..];
    let record = &record[..record.find("pub struct Mover").expect("end")];
    assert!(record.contains("error_log::stamp()"));
}
#[test]
fn unknown_build_disables_before_com() {
    assert!(version(0).is_none());
    assert!(version(26301).is_none());
}
#[test]
#[ignore = "read-only shell capability probe"]
fn capability() -> Result<()> {
    if let Some(v) = build().and_then(version) {
        // SAFETY: test thread has its own apartment.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let result = Shell::connect(v).map(drop);
            CoUninitialize();
            assert!(result.is_ok(), "{:?}", result.err().map(|e| e.code()));
        }
    }
    Ok(())
}

#[test]
fn refused_moves_do_not_disable_desktop_drag() {
    assert_eq!(outcome(Err(E_ACCESSDENIED.into())), Outcome::Keep);
    assert_eq!(outcome(Err(E_INVALIDARG.into())), Outcome::Keep);
    assert_eq!(outcome(Err(RPC_E_DISCONNECTED.into())), Outcome::Reconnect);
    assert_eq!(outcome(Err(E_NOINTERFACE.into())), Outcome::Disable);
    assert_eq!(outcome(Ok(false)), Outcome::Disable);
    assert_eq!(outcome(Ok(true)), Outcome::Keep);
}
