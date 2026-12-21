#![deny(clippy::undocumented_unsafe_blocks)]
use windows::{
    Foundation::Size,
    Graphics::DirectX::*,
    UI::Composition::*,
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            DirectWrite::*,
            Dxgi::{Common::*, *},
        },
        System::{
            Power::{
                HPOWERNOTIFY, RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
            },
            WinRT::{Composition::*, *},
        },
    },
    core::{Interface, Result, w},
};

fn readback(
    device: &ID3D11Device,
    surface: &ICompositionDrawingSurfaceInterop2,
    size: Size,
) -> Result<Vec<u8>> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.Width as u32,
        Height: size.Height as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..Default::default()
    };
    // SAFETY: Copy only the completed synthetic surface into a same-size
    // staging texture. Map holds each padded row valid until Unmap.
    unsafe {
        let mut texture = None;
        device.CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture = texture.ok_or(E_FAIL)?;
        surface.CopySurface(&texture, 0, 0, None)?;
        let ctx = device.GetImmediateContext()?;
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&texture, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
        let mut pixels = Vec::new();
        for y in 0..desc.Height as usize {
            let ptr = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
            pixels.extend_from_slice(std::slice::from_raw_parts(ptr, desc.Width as usize * 4));
        }
        ctx.Unmap(&texture, 0);
        Ok(pixels)
    }
}

use crate::{Kind, Node, Paint, blur};
use std::{cell::RefCell, collections::HashMap};
use windows::{
    UI::Composition::Desktop::DesktopWindowTarget,
    Win32::UI::{HiDpi::*, WindowsAndMessaging::*},
};
use windows_numerics::Vector2;
use windows_numerics::Vector3;
struct Removal {
    device: ID3D11Device4,
    event: HANDLE,
    cookie: u32,
}
impl Removal {
    fn new(device: &ID3D11Device) -> Result<Self> {
        let device: ID3D11Device4 = device.cast()?;
        // SAFETY: manual reset event remains owned until registration is revoked.
        unsafe {
            let event = windows::Win32::System::Threading::CreateEventW(None, true, false, None)?;
            match device.RegisterDeviceRemovedEvent(event) {
                Ok(cookie) => Ok(Self {
                    device,
                    event,
                    cookie,
                }),
                Err(e) => {
                    let _ = CloseHandle(event);
                    Err(e)
                }
            }
        }
    }
}
impl Drop for Removal {
    fn drop(&mut self) {
        // SAFETY: one registration for this owned event and D3D device.
        unsafe {
            self.device.UnregisterDeviceRemoved(self.cookie);
            let _ = CloseHandle(self.event);
        }
    }
}
#[derive(PartialEq, Eq, Hash)]
struct LabelKey {
    text: String,
    size: u32,
    weight: i32,
    max: u32,
    digits: bool,
    symbol: bool,
}
/// DirectWrite shapes text independently of its brush. A hover, album colour
/// or opacity change needs the same layout with a different paint, not a
/// second cached scene node and its own DirectWrite allocation.
struct LabelLayout {
    width: u32,
    height: u32,
    layout: IDWriteTextLayout,
}
impl LabelLayout {
    fn node(&self, argb: u32) -> Result<Node> {
        Node::leaf(
            self.width,
            self.height,
            Paint::Text {
                layout: self.layout.clone(),
                argb,
            },
        )
    }
}
/// One D3D/D2D device pair per process, shared by every UI thread: a device
/// costs ~17-22 MB private on this driver, a UI thread without one ~1 MB.
/// Multithread-protected D3D plus multi-threaded D2D serialize the shared
/// immediate context; each STA keeps its own Compositor and graphics device.
struct Shared {
    device: ID3D11Device,
    d2d: ID2D1Device,
    generation: u64,
    users: usize,
}
static SHARED: std::sync::Mutex<Option<Shared>> = std::sync::Mutex::new(None);
/// Join the shared pair (creating it if needed). After a loss the first thread
/// whose generation is current rebuilds once; later threads adopt the new pair.
fn shared(join: bool, stale: Option<u64>) -> Result<(ID3D11Device, ID2D1Device, u64)> {
    let mut slot = SHARED.lock().map_err(|_| E_FAIL)?;
    match slot.as_mut() {
        // A removed device is rebuilt by whoever asks next, so a thread starting
        // after a driver reset never joins the dead pair.
        Some(s)
            if stale != Some(s.generation)
                // SAFETY: a read-only status query on a live interface.
                && unsafe { s.device.GetDeviceRemovedReason() }.is_ok() =>
        {
            s.users += usize::from(join);
            Ok((s.device.clone(), s.d2d.clone(), s.generation))
        }
        current => {
            let (device, d2d) = Ui::devices()?;
            let (generation, users) = current
                .as_ref()
                .map_or((0, 0), |s| (s.generation + 1, s.users));
            *slot = Some(Shared {
                device: device.clone(),
                d2d: d2d.clone(),
                generation,
                users: users + usize::from(join),
            });
            Ok((device, d2d, generation))
        }
    }
}
/// One counted user of the shared pair. Declared last in `Ui`, so it drops
/// after the thread's Compositor and graphics device are gone.
struct SharedUser;
impl Drop for SharedUser {
    fn drop(&mut self) {
        let Ok(mut slot) = SHARED.lock() else { return };
        let Some(s) = slot.as_mut() else { return };
        s.users = s.users.saturating_sub(1);
        if s.users == 0 {
            // The last UI thread gives the device back (games, memory pressure).
            *slot = None;
        } else {
            // Others still draw: return this thread's freed driver memory now.
            let (device, d2d) = (s.device.clone(), s.d2d.clone());
            drop(slot);
            trim_device(&device, &d2d);
        }
    }
}
/// DXGI Trim under D2D's own lock, so no other thread is mid-draw on the
/// shared immediate context.
fn trim_device(device: &ID3D11Device, d2d: &ID2D1Device) {
    d2d_locked(d2d, || {
        if let Ok(dxgi) = device.cast::<IDXGIDevice3>() {
            // SAFETY: only drops discardable driver allocations.
            unsafe { dxgi.Trim() };
        }
    })
}
/// Direct D3D/DXGI calls on the shared device run under D2D's lock, as
/// multi-threaded D2D requires, so no other thread is mid-draw.
fn d2d_locked<T>(d2d: &ID2D1Device, f: impl FnOnce() -> T) -> T {
    struct Leave(ID2D1Multithread);
    impl Drop for Leave {
        fn drop(&mut self) {
            // SAFETY: balances the Enter below, also on a panic.
            unsafe { self.0.Leave() }
        }
    }
    // SAFETY: the factory outlives this call; Enter is balanced by Leave.
    let _held = unsafe { d2d.GetFactory() }
        .and_then(|f| f.cast::<ID2D1Multithread>())
        .ok()
        .map(|lock| {
            // SAFETY: balanced by Leave's Drop.
            unsafe { lock.Enter() };
            Leave(lock)
        });
    f()
}
pub struct Ui {
    d2d: RefCell<ID2D1Device>,
    shared_generation: std::cell::Cell<u64>,
    labels: RefCell<HashMap<LabelKey, LabelLayout>>,
    materials: crate::liquid::Materials,
    hourly: RefCell<glass_sys::memory::Recorder>,
    removal: RefCell<Removal>,
    formats: RefCell<HashMap<(u32, i32, bool), IDWriteTextFormat>>,
    write: IDWriteFactory,
    graphics: CompositionGraphicsDevice,
    device: RefCell<ID3D11Device>,
    replaced: std::sync::mpsc::Receiver<()>,
    token: std::cell::Cell<i64>,
    notify: std::sync::mpsc::Sender<()>,
    rasters: std::cell::Cell<u64>,
    generation: std::cell::Cell<u64>,
    pub(crate) c: Compositor,
    _queue: windows::System::DispatcherQueueController,
    _user: SharedUser,
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}
// Registration reports the current supply and saver state to every new HWND.
// A duplicate must not discard the lens mounted just before the first pump.
fn supply_state() -> Option<(bool, bool)> {
    let p = glass_sys::status::power().ok()?;
    Some((p.ac?, p.saver))
}
thread_local! {
    static SUPPLY_STATE: std::cell::Cell<Option<(bool, bool)>> = std::cell::Cell::new(supply_state());
}
fn supply_changed() -> bool {
    let next = supply_state();
    SUPPLY_STATE.replace(next) != next || next.is_none()
}
const SAVER: windows::core::GUID =
    windows::core::GUID::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5);
const SOURCE: windows::core::GUID =
    windows::core::GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548);
struct Window(HWND, [Option<HPOWERNOTIFY>; 2]);
impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: only the creating STA owns this hidden or preview window.
        unsafe {
            for token in self.1.iter_mut().filter_map(Option::take) {
                let _ = UnregisterPowerSettingNotification(token);
            }
            let _ = DestroyWindow(self.0);
        }
    }
}
struct PendingTrim {
    batch: CompositionScopedBatch,
    token: i64,
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Drop for PendingTrim {
    fn drop(&mut self) {
        let _ = self.batch.RemoveCompleted(self.token);
    }
}
pub(crate) type RingParts = (
    ShapeVisual,
    CompositionSpriteShape,
    CompositionEllipseGeometry,
    CompositionColorBrush,
    u32,
    f32,
);
// Composition snapshots the animation on StartAnimation. Keep a template only
// for this tree walk, never across compositors, themes or speed changes.
#[derive(Default)]
struct MountPass {
    index: usize,
    tint: Option<(ColorKeyFrameAnimation, CompositionEasingFunction)>,
}
impl MountPass {
    fn tint(
        &mut self,
        c: &Compositor,
        brush: &CompositionColorBrush,
        fill: u32,
        ms: u16,
        motion: crate::Motion,
    ) -> Result<()> {
        use windows::core::h;
        if ms > 10_000 {
            return Err(E_INVALIDARG.into());
        }
        let d = if motion.fade {
            motion.fade_duration()
        } else {
            crate::effects::time(f32::from(ms), motion)
        };
        crate::motion::touch(false);
        if motion.instant || d.Duration < 10_000 {
            brush.StopAnimation(h!("Color"))?;
            return brush.SetColor(rgba(fill));
        }
        if self.tint.is_none() {
            self.tint = Some((
                c.CreateColorKeyFrameAnimation()?,
                crate::Curve::Standard.easing(c)?,
            ));
        }
        let (a, curve) = self.tint.as_ref().ok_or(E_FAIL)?;
        a.InsertKeyFrameWithEasingFunction(1., rgba(fill), curve)?;
        a.SetDuration(d)?;
        brush.StartAnimation(h!("Color"), a)
    }
}
pub struct Host<'a> {
    parked: std::cell::Cell<bool>,
    trim: Option<PendingTrim>,
    pub(crate) tree: Node,
    accessibility: crate::edit::Elements,
    target: DesktopWindowTarget,
    window: Window,
    layers: HashMap<usize, ContainerVisual>,
    // At most one outgoing sprite for each label replaced by the latest update.
    pub(crate) outgoing: HashMap<usize, Visual>,
    labels: HashMap<usize, Visual>,
    pub(crate) departing: HashMap<usize, crate::effects::Exit>,
    // When each layer's transition (false) or arrival (true) lands, for retargeting.
    pub(crate) settling: RefCell<HashMap<(usize, bool), std::time::Instant>>,
    // Last window size, margin and clip radius applied, so equal layouts skip SetWindowPos.
    window_key: std::cell::Cell<Option<(Vector2, i32, f32)>>,
    lighting: HashMap<usize, crate::liquid::Lighting>,
    fills: HashMap<usize, CompositionColorBrush>,
    flips: HashMap<usize, crate::Transform>,
    geometry: HashMap<usize, (CompositionRoundedRectangleGeometry, ContainerVisual)>,
    // Fills a glide owns: Some(target) from `fill_track_to`, None from `fill_seek`.
    glides: RefCell<HashMap<usize, Option<f32>>>,
    pub(crate) rings: RefCell<HashMap<usize, RingParts>>,
    pub(crate) clips: RefCell<HashMap<usize, InsetClip>>,
    // Smallest window content (DIP): page changes inside it never resize the window.
    reserve: [u32; 2],
    unclipped: bool,
    // Physical panel origin for the next window resize (`set_tree_at`).
    moving: std::cell::Cell<Option<[i32; 2]>>,
    root: ContainerVisual,
    backdrop: Option<ContainerVisual>,
    refresh_backdrop: bool,
    accessible_margin: u16,
    theme: u64,
    pub(crate) generation: u64,
    margin: i32,
    margin_dip: u16,
    radius: f32,
    scale_before: f32,
    scale: f32,
    hidden: bool,
    pub(crate) ui: &'a Ui,
}
// Only hosts with an exit transition opt in. Keep the HWND visible until its
// input loop consumes the close, including a synchronous Alt+F4 dispatch.
thread_local! {static CLOSING:std::cell::RefCell<HashMap<usize,bool>>=std::cell::RefCell::new(HashMap::new());}
impl Drop for Host<'_> {
    fn drop(&mut self) {
        CLOSING.with_borrow_mut(|m| m.remove(&(self.hwnd().0 as usize)));
        crate::edit::forget(self.hwnd());
        REGIONS.with_borrow_mut(|map| {
            map.remove(&(self.hwnd().0 as usize));
        });
        // Give a closed window's surfaces back now, not when the UI thread ends.
        self.layers.clear();
        self.outgoing.clear();
        self.labels.clear();
        self.departing.clear();
        self.lighting.clear();
        self.fills.clear();
        self.flips.clear();
        self.geometry.clear();
        self.rings.get_mut().clear();
        self.clips.get_mut().clear();
        self.backdrop = None;
        let _ = self.root.Close();
        let _ = self.target.Close();
        let _ = self.ui.graphics.Trim();
        self.ui.trim_device();
    }
}
fn subscribe(
    graphics: &CompositionGraphicsDevice,
    send: std::sync::mpsc::Sender<()>,
) -> Result<i64> {
    graphics.RenderingDeviceReplaced(&windows::Foundation::TypedEventHandler::new(move |_, _| {
        let _ = send.send(());
        Ok(())
    }))
}
impl Ui {
    /// Cumulative surface rasterizations and composition effect factory creations.
    pub fn counters(&self) -> (u64, u64) {
        (self.rasters.get(), self.materials.created.get())
    }
    /// Diagnostics only. Backdrop inputs come exclusively from visuals in this Ui.
    pub fn new_proof() -> Result<Self> {
        let mut ui = Self::new()?;
        ui.materials.proof = true;
        Ok(ui)
    }
    pub fn new() -> Result<Self> {
        // Start only the opt-in privacy check while the graphics device is built.
        // No pixel read happens until a guarded panel reveal.
        crate::liquid::sample::warm();
        // SAFETY: create a single-threaded dispatcher before all compositor objects.
        unsafe {
            let aware = || {
                AreDpiAwarenessContextsEqual(
                    GetThreadDpiAwarenessContext(),
                    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                )
                .as_bool()
            };
            if !aware()
                && let Err(error) =
                    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
                && !aware()
            {
                return Err(error);
            }
            // Join (or build) the shared device while the STA starts Composition.
            let setup = std::thread::Builder::new()
                .name("glass-device".into())
                .spawn(|| shared(true, None))
                .ok();
            let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            });
            let c = queue
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|_| Compositor::new());
            let (device, d2d, shared_generation) = match setup {
                Some(job) => job.join().map_err(|_| E_FAIL)??,
                None => shared(true, None)?,
            };
            // From here the pair is counted as ours: give it back if setup fails.
            let user = SharedUser;
            // Join the setup thread before failing, so its device count is returned.
            let (queue, c) = (queue?, c?);
            let graphics = c.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2d)?;
            let (send, replaced) = std::sync::mpsc::channel();
            let token = subscribe(&graphics, send.clone())?;
            let write = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let removal = RefCell::new(Removal::new(&device)?);
            Ok(Self {
                d2d: RefCell::new(d2d),
                shared_generation: std::cell::Cell::new(shared_generation),
                hourly: Default::default(),
                labels: Default::default(),
                materials: Default::default(),
                formats: Default::default(),
                write,
                graphics,
                removal,
                device: RefCell::new(device),
                replaced,
                token: std::cell::Cell::new(token),
                notify: send,
                rasters: Default::default(),
                generation: Default::default(),
                c,
                _queue: queue,
                _user: user,
                _thread: Default::default(),
            })
        }
    }
    /// Diagnostics only: the device pair alone, to size what sharing would save.
    pub fn probe_devices() -> Result<impl Sized> {
        Self::devices()
    }
    fn devices() -> Result<(ID3D11Device, ID2D1Device)> {
        // SAFETY: request the low-power adapter with BGRA support on this STA.
        unsafe {
            let factory: IDXGIFactory6 = CreateDXGIFactory1()?;
            let adapter: IDXGIAdapter =
                factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)?;
            let mut device = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device = device.ok_or(E_FAIL)?;
            // Returns the previous setting, not an error.
            let _ = device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            let d2d = D2D1CreateDevice(
                &device.cast::<IDXGIDevice>()?,
                Some(&D2D1_CREATION_PROPERTIES {
                    threadingMode: D2D1_THREADING_MODE_MULTI_THREADED,
                    debugLevel: D2D1_DEBUG_LEVEL_NONE,
                    options: D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
                }),
            )?;
            Ok((device, d2d))
        }
    }
    /// Release transient upload buffers after a surface is put away.
    /// Retain the committed tree and device for the next warm show.
    pub fn trim_idle(&self) {
        let _ = self.graphics.Trim();
        self.trim_device();
    }
    /// The last host on this UI thread has been discarded. Keep the device for
    /// remount, but release layout and texture references before trimming it.
    /// A briefly hidden, mounted window should use trim_idle instead.
    pub fn trim_unmounted(&self) {
        self.materials.clear();
        self.trim_closed_panel();
    }
    /// Closed panels share this UI with the live bar. Its nodes own their
    /// layouts, so release lookup copies but retain warm material factories.
    pub fn trim_closed_panel(&self) {
        self.labels.borrow_mut().clear();
        self.formats.borrow_mut().clear();
        if let Ok(device) = self.d2d.try_borrow() {
            d2d_locked(&device, || {
                // SAFETY: D2D releases only resources unused for four seconds.
                unsafe { device.ClearResources(4000) };
            });
        }
        self.trim_idle();
    }
    fn trim_device(&self) {
        if let (Ok(device), Ok(d2d)) = (self.device.try_borrow(), self.d2d.try_borrow()) {
            trim_device(&device, &d2d);
        }
    }
    pub(crate) fn removed_event(&self) -> HANDLE {
        self.removal.borrow().event
    }
    pub fn resume_device(&self) -> Result<()> {
        self.recover(false).map(|_| ())
    }
    pub fn simulate_replacement(&self) -> Result<()> {
        self.recover(true).map(|_| ())
    }
    fn recover(&self, simulate: bool) -> Result<u64> {
        // SAFETY: check and rebind on the UI thread outside any drawing transaction.
        unsafe {
            let lost = simulate || self.device.borrow().GetDeviceRemovedReason().is_err();
            let replaced = self.replaced.try_iter().count() != 0;
            if lost {
                // Cached layouts for prior titles and percentage strings can
                // be retired before the replacement. Mounted nodes retain
                // their own references until their new generation is ready.
                self.labels.borrow_mut().clear();
                // Release discardable allocations before two adapters overlap.
                // A real device loss may already have reclaimed these resources.
                self.materials.clear();
                self.trim_device();
                let (device, d2d, generation) = if simulate {
                    // A simulated replacement stays private to this thread.
                    let (device, d2d) = Self::devices()?;
                    (device, d2d, self.shared_generation.get())
                } else {
                    shared(false, Some(self.shared_generation.get()))?
                };
                let removal = Removal::new(&device)?;
                let interop = self.graphics.cast::<ICompositionGraphicsDeviceInterop>()?;
                // Our rebind already invalidates the generation. Listen only
                // for external replacements and restore the listener on error.
                self.graphics
                    .RemoveRenderingDeviceReplaced(self.token.get())?;
                let result = interop.SetRenderingDevice(&d2d);
                self.token
                    .set(subscribe(&self.graphics, self.notify.clone())?);
                result?;
                self.device.replace(device);
                self.d2d.replace(d2d);
                self.shared_generation.set(generation);
                self.removal.replace(removal);
            }
            if replaced || lost {
                if !lost {
                    self.materials.clear();
                }
                self.generation.set(self.generation.get() + 1);
            }
        }
        Ok(self.generation.get())
    }
    pub fn label(
        &self,
        text: &str,
        size: f32,
        weight: i32,
        max: u32,
        digits: bool,
        argb: u32,
    ) -> Result<Node> {
        self.text(text, size, weight, max, digits, argb, false)
    }
    pub fn symbol(&self, glyph: char, size: f32, argb: u32) -> Result<Node> {
        self.text(&glyph.to_string(), size, 400, 128, false, argb, true)
    }
    #[allow(clippy::too_many_arguments)]
    fn text(
        &self,
        text: &str,
        size: f32,
        weight: i32,
        max: u32,
        digits: bool,
        argb: u32,
        symbol: bool,
    ) -> Result<Node> {
        if !size.is_finite() || size <= 0. || max == 0 || max > 8192 || !(1..=999).contains(&weight)
        {
            return Err(E_INVALIDARG.into());
        }
        let mut formats = self.formats.borrow_mut();
        let key = (size.to_bits(), weight, symbol);
        let label = LabelKey {
            text: text.into(),
            size: key.0,
            weight,
            max,
            digits,
            symbol,
        };
        if let Some(cached) = self.labels.borrow().get(&label) {
            return cached.node(argb);
        }
        // SAFETY: DirectWrite copies the supplied UTF-16 input and retains format references.
        unsafe {
            if !formats.contains_key(&key) {
                let mut fonts = None;
                self.write.GetSystemFontCollection(&mut fonts, false)?;
                let fonts = fonts.ok_or(E_FAIL)?;
                let mut family = if symbol {
                    w!("Segoe Fluent Icons")
                } else if size >= 20. {
                    w!("Segoe UI Variable Display")
                } else {
                    w!("Segoe UI Variable Text")
                };
                let mut index = 0;
                let mut exists = Default::default();
                fonts.FindFamilyName(family, &mut index, &mut exists)?;
                if !exists.as_bool() {
                    family = if symbol {
                        w!("Segoe MDL2 Assets")
                    } else {
                        w!("Segoe UI")
                    }
                }
                let format = self.write.CreateTextFormat(
                    family,
                    None,
                    DWRITE_FONT_WEIGHT(weight),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-US"),
                )?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let sign = self.write.CreateEllipsisTrimmingSign(&format)?;
                format.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    },
                    &sign,
                )?;
                crate::make_room(&mut formats, 32);
                formats.insert(key, format);
            }
            let units = text.encode_utf16().collect::<Vec<_>>();
            let layout = self
                .write
                .CreateTextLayout(&units, &formats[&key], max as f32, 8192.)?;
            if digits {
                let typ = self.write.CreateTypography()?;
                typ.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                })?;
                layout.SetTypography(
                    &typ,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: units.len() as u32,
                    },
                )?;
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            let shaped = LabelLayout {
                width: (m.widthIncludingTrailingWhitespace.ceil() as u32).clamp(1, max),
                height: m.height.ceil() as u32,
                layout,
            };
            let node = shaped.node(argb)?;
            if text.len() <= 512 {
                let mut cache = self.labels.borrow_mut();
                crate::make_room(&mut cache, 256);
                cache.insert(label, shaped);
            }
            Ok(node)
        }
    }
    pub fn host<'a>(
        &'a self,
        kind: Kind,
        node: &Node,
        percent: u32,
        preview: bool,
    ) -> Result<Host<'a>> {
        let interactive = percent == 0 && !preview;
        let percent = if interactive { 100 } else { percent };
        if !(50..=400).contains(&percent) {
            return Err(E_INVALIDARG.into());
        }

        let width = ((node.width * percent + 50) / 100) as i32;
        let height = ((node.height * percent + 50) / 100) as i32;
        if width > 8192 || height > 8192 {
            return Err(E_INVALIDARG.into());
        }

        let mut style =
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED;
        if preview || matches!(kind, Kind::Bar | Kind::Overlay) {
            style |= WS_EX_NOACTIVATE
        }
        if preview || matches!(kind, Kind::Overlay) {
            style |= WS_EX_TRANSPARENT
        }
        // SAFETY: registered window class, no external owner. HWND retained until target closes.
        let (window, target) = unsafe {
            let module = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                cbWndExtra: size_of::<isize>() as i32,
                hInstance: module.into(),
                lpszClassName: w!("GlassV2.Host"),
                // No class cursor left whatever cursor was last shown (the busy one) over us.
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(windows::core::Error::from_thread());
            }
            let mut window = Window(
                CreateWindowExW(
                    style,
                    class.lpszClassName,
                    w!(""),
                    WS_POPUP,
                    (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
                    if preview {
                        200 - height / 2
                    } else {
                        ((GetSystemMetrics(SM_CYSCREEN) - height) / 2).max(0)
                    },
                    width,
                    height,
                    None,
                    None,
                    Some(class.hInstance),
                    None,
                )?,
                [None, None],
            );
            if preview || interactive {
                SUPPLY_STATE.with(|_| {});
                window.1 = [SAVER, SOURCE].map(|setting| {
                    RegisterPowerSettingNotification(
                        HANDLE(window.0.0),
                        &setting,
                        DEVICE_NOTIFY_WINDOW_HANDLE,
                    )
                    .ok()
                });
            }
            SetLayeredWindowAttributes(window.0, COLORREF(0), 255, LWA_ALPHA)?;
            let target = self
                .c
                .cast::<ICompositorDesktopInterop>()?
                .CreateDesktopWindowTarget(window.0, true)?;
            (window, target)
        };
        // SAFETY: the host owns the freshly created HWND.
        // Synthetic comparison windows use their requested raster scale only.
        let scale = if (preview && !self.materials.proof) || interactive {
            // SAFETY: the host owns the freshly created HWND.
            (unsafe { GetDpiForWindow(window.0) }) as f32 / 96.
        } else {
            percent as f32 / 100.
        };
        let mut host = Host {
            parked: Default::default(),
            trim: None,
            tree: node.clone(),
            accessibility: Default::default(),
            target,
            window,
            scale,
            hidden: !preview && !interactive,
            layers: HashMap::new(),
            outgoing: HashMap::new(),
            labels: HashMap::new(),
            departing: HashMap::new(),
            settling: Default::default(),
            window_key: Default::default(),
            lighting: HashMap::new(),
            fills: HashMap::new(),
            flips: HashMap::new(),
            geometry: HashMap::new(),
            glides: Default::default(),
            rings: Default::default(),
            clips: Default::default(),
            reserve: [0, 0],
            unclipped: false,
            moving: Default::default(),
            root: self.c.CreateContainerVisual()?,
            backdrop: None,
            refresh_backdrop: true,
            accessible_margin: 0,
            theme: THEME.get(),
            generation: self.generation.get(),
            margin: 0,
            margin_dip: 0,
            radius: 12.,
            scale_before: 0.,
            ui: self,
        };
        host.set_tree(node.clone())?;
        Ok(host)
    }
    /// Read back a fixture directly from the rendering device without an HWND.
    pub fn offscreen(&self, node: &Node, percent: u32) -> Result<Vec<u8>> {
        if !(50..=500).contains(&percent) {
            return Err(E_INVALIDARG.into());
        }
        let scale = percent as f32 / 100.;
        let v = extent(node, scale);
        if v.X > 8192. || v.Y > 8192. {
            return Err(E_INVALIDARG.into());
        }
        let surface = self.raster(node, scale)?;
        d2d_locked(&self.d2d.borrow(), || {
            readback(
                &self.device.borrow(),
                &surface.cast()?,
                Size {
                    Width: v.X,
                    Height: v.Y,
                },
            )
        })
    }
    pub(crate) fn proof_materials(&self) -> bool {
        self.materials.proof
    }
    pub(crate) fn raster(&self, node: &Node, scale: f32) -> Result<CompositionDrawingSurface> {
        let v = extent(node, scale);
        let size = Size {
            Width: v.X,
            Height: v.Y,
        };
        self.rasters.set(self.rasters.get() + 1);
        let drawing = self.graphics.CreateDrawingSurface(
            size,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        let surface = drawing.cast::<ICompositionDrawingSurfaceInterop2>()?;
        // SAFETY: one balanced draw. Release the DC even when painting fails.
        unsafe {
            let mut offset = POINT::default();
            let dc: ID2D1DeviceContext = surface.BeginDraw(None, &mut offset)?;
            dc.SetDpi(96. * scale, 96. * scale);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.Clear(None);
            let result = paint(
                &dc,
                node,
                offset.x as f32 / scale - node.x as f32,
                offset.y as f32 / scale - node.y as f32,
                scale,
                None,
            );
            drop(dc);
            surface.EndDraw()?;
            result?;
        }
        Ok(drawing)
    }
}
struct Layout<'a> {
    node: &'a Node,
    parent: Option<usize>,
    order: usize,
    rect: crate::Bounds,
}
impl std::ops::Deref for Layout<'_> {
    type Target = Node;
    fn deref(&self) -> &Node {
        self.node
    }
}

// Round both absolute edges, then express each origin in its parent's
// coordinate space. A centred capsule consumes an even pair of insets.
fn snapped(n: &Node, s: f32, origin: [u32; 2], parent: Option<&Node>) -> crate::Bounds {
    let px = |v: u32| (v as f32 * s).round();
    let [x, y] = origin;
    let l = px(x + n.x);
    let t = px(y + n.y);
    let height = if matches!(n.paint,Paint::Rect{radius,..}if radius>=n.height as f32*0.5)
        && let Some(p) = parent
        && n.y * 2 + n.height == p.height
    {
        px(y + p.height) - px(y) - 2. * (t - px(y))
    } else {
        px(y + n.y + n.height) - t
    };
    crate::Bounds {
        origin: [l - px(x) + n.ink_offset(s), t - px(y)],
        size: [(px(x + n.x + n.width) - l).max(1.), height.max(1.)],
    }
}
fn index_tree<'a>(
    n: &'a Node,
    s: f32,
    parent: Option<(usize, &'a Node)>,
    origin: [u32; 2],
    out: &mut HashMap<usize, Layout<'a>>,
) -> Result<()> {
    debug_assert!(
        n.material.is_none() || n.key.is_some(),
        "material needs a persistent key"
    );
    let order = out.len();
    let id = n.id(order);
    let rect = snapped(n, s, origin, parent.map(|p| p.1));
    let entry = Layout {
        node: n,
        parent: parent.map(|p| p.0),
        order,
        rect,
    };
    if n.key.is_some_and(|k| k >= crate::POSITION) || out.insert(id, entry).is_some() {
        return Err(E_INVALIDARG.into());
    }
    for child in &n.children {
        index_tree(
            child,
            s,
            Some((id, n)),
            [origin[0] + n.x, origin[1] + n.y],
            out,
        )?;
    }
    Ok(())
}
fn extent(node: &Node, s: f32) -> Vector2 {
    let [w, h] = snapped(node, s, [0, 0], None).size;
    Vector2::new(w, h)
}
fn attach(
    parent: &ContainerVisual,
    layer: &ContainerVisual,
    before: Option<&ContainerVisual>,
) -> Result<()> {
    if let Ok(previous) = layer.Parent() {
        previous.Children()?.Remove(layer)?;
    }
    if let Some(next) = before {
        parent.Children()?.InsertBelow(layer, next)
    } else {
        parent.Children()?.InsertAtTop(layer)
    }
}
const STILL: crate::Motion = crate::Motion {
    preset: crate::Preset::Default,
    fade: false,
    live: false,
    instant: true,
    speed: 1.,
};
fn same_material(a: Option<crate::Material>, b: Option<crate::Material>) -> bool {
    let style = |v: crate::Material| crate::Material { active: false, ..v };
    a.map(style) == b.map(style)
}
/// Whether a child of a rounded node (corner `r` DIP) reaches into a corner's
/// curve, so the subtree needs the rounded clip.
fn spills(node: &Node, r: f32) -> bool {
    let (w, h) = (node.width as f32, node.height as f32);
    node.children.iter().any(|child| {
        let (x0, y0) = (child.x as f32, child.y as f32);
        let (x1, y1) = (x0 + child.width as f32, y0 + child.height as f32);
        [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
            .into_iter()
            .any(|(x, y)| {
                let dx = (r - x).max(x - (w - r)).max(0.);
                let dy = (r - y).max(y - (h - r)).max(0.);
                dx * dx + dy * dy > r * r + 0.01
            })
    })
}
pub(crate) fn rgba(argb: u32) -> windows::UI::Color {
    let [a, r, g, b] = argb.to_be_bytes();
    windows::UI::Color {
        A: a,
        R: r,
        G: g,
        B: b,
    }
}
type Regions = HashMap<usize, (f32, Vec<(usize, [u32; 4])>)>;
fn inside([l, t, r, b]: [u32; 4], scale: f32, x: i32, y: i32) -> bool {
    let px = |v: u32| (v as f32 * scale).round() as i32;
    x >= px(l) && x < px(r) && y >= px(t) && y < px(b)
}
thread_local! {static REGIONS:RefCell<Regions>=RefCell::new(HashMap::new());}
fn target(hwnd: HWND, x: i32, y: i32) -> Option<Option<usize>> {
    REGIONS.with_borrow(|map| {
        map.get(&(hwnd.0 as usize)).map(|(scale, regions)| {
            regions
                .iter()
                .find_map(|(id, rect)| inside(*rect, *scale, x, y).then_some(*id))
        })
    })
}
pub fn preferences_epoch() -> u64 {
    THEME.get()
}
/// The Dock pumps its own window messages before pacing each active frame.
pub fn display_generation() -> u64 {
    DISPLAY_GENERATION.get()
}
thread_local! {static DISPLAY_GENERATION:std::cell::Cell<u64>=const{std::cell::Cell::new(0)};}
thread_local! {static THEME:std::cell::Cell<u64>=const{std::cell::Cell::new(0)};}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: called synchronously by Windows on the window thread. Use only the numeric DPI.
    unsafe {
        if msg == WM_NCHITTEST {
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_ok() {
                let x = l.0 as i16 as i32 - rect.left;
                let y = (l.0 >> 16) as i16 as i32 - rect.top;
                let tag = GetWindowLongPtrW(hwnd, WINDOW_LONG_PTR_INDEX(0)) as u32;
                let margin = (tag >> 16) as i32;
                let r = (tag & 65535) as i32;
                let (x, y) = (x - margin, y - margin);
                rect.right -= margin * 2;
                rect.bottom -= margin * 2;
                if x < 0 || y < 0 || x >= rect.right - rect.left || y >= rect.bottom - rect.top {
                    return LRESULT(HTTRANSPARENT as isize);
                }
                let dx = (r - x.min(rect.right - rect.left - 1 - x)).max(0) as i64;
                let dy = (r - y.min(rect.bottom - rect.top - 1 - y)).max(0) as i64;
                if dx * dx + dy * dy > i64::from(r * r) {
                    return LRESULT(HTTRANSPARENT as isize);
                }
                if target(hwnd, x, y) == Some(None) {
                    return LRESULT(HTTRANSPARENT as isize);
                }
                return LRESULT(HTCLIENT as isize);
            }
        }
        if msg == WM_ACTIVATE {
            if w.0 & 0xffff != WA_INACTIVE as usize {
                if GetForegroundWindow() == hwnd {
                    FRONTED.set(hwnd)
                }
            } else if FRONTED.get() == hwnd {
                // Only a menu that really had the front loses it. One Windows refused the
                // front is activated in the background and dropped at once: that is not
                // a click elsewhere, and it used to close every menu opened over an app.
                DEACTIVATED.set(hwnd)
            }
        }
        if msg == WM_CLOSE {
            if CLOSING.with_borrow_mut(|m| {
                m.get_mut(&(hwnd.0 as usize)).is_some_and(|pending| {
                    *pending = true;
                    true
                })
            }) {
                let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
                return LRESULT(0);
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            return LRESULT(0);
        }
        // WM_SETTINGCHANGE carries a system-owned UTF-16 section name
        // for this dispatch. AC source and energy saver share the theme epoch.
        if msg == WM_POWERBROADCAST && w.0 == PBT_POWERSETTINGCHANGE as usize {
            crate::liquid::invalidate_supply();
        }
        if matches!(msg, WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED)
            || (msg == WM_SETTINGCHANGE && w.0 == SPI_SETDESKWALLPAPER.0 as usize)
            || (msg == WM_SETTINGCHANGE
                && l.0 != 0
                && windows::core::PCWSTR(l.0 as *const u16).as_wide()
                    == w!("ImmersiveColorSet").as_wide())
            || (msg == WM_POWERBROADCAST
                && w.0 == PBT_POWERSETTINGCHANGE as usize
                && supply_changed())
        {
            THEME.set(THEME.get().wrapping_add(1));
        }
        if matches!(msg, WM_DISPLAYCHANGE | WM_DPICHANGED) {
            DISPLAY_GENERATION.set(DISPLAY_GENERATION.get().wrapping_add(1));
        }
        if msg == WM_DPICHANGED {
            // SAFETY: WM_DPICHANGED supplies a suggested RECT valid for this dispatch.
            if l.0 != 0 {
                let rect = *(l.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (w.0 & 65535) as isize);
            return LRESULT(0);
        }
        if msg == crate::edit::ACCESSIBLE_LATER {
            let _ = crate::edit::flush(hwnd);
            return LRESULT(0);
        }
        if msg == ACTIVATE_LATER {
            // `show_menu`'s activation, after the first frame was committed. Skipped if
            // the menu closed meanwhile.
            if ACTIVATING.get() == hwnd {
                ACTIVATING.set(HWND::default());
                take_front(hwnd);
                if GetForegroundWindow() == hwnd {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
                }
            }
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}
/// A menu opened by a click on the no-activate bar. A shell started by Task Scheduler has
/// no foreground right of its own (a terminal-started preview inherits its terminal's),
/// so Windows refuses a plain SetForegroundWindow: then borrow the front app's input
/// queue for the switch, as V1's activatable bar effectively did.
fn take_front(menu: HWND) {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    // A queued activation can outlive the click that requested it.
    if glass_sys::desktop::game_holds_screen() {
        DEACTIVATED.set(menu);
        // SAFETY: only the menu owned by this UI thread, without activation.
        unsafe {
            let _ = ShowWindow(menu, SW_HIDE);
        }
        return;
    }
    // SAFETY: borrowed handles; the input queues are joined only for this call.
    unsafe {
        let _ = SetForegroundWindow(menu);
        let front = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let me = GetCurrentThreadId();
        if GetForegroundWindow() != menu
            && front != 0
            && front != me
            && !glass_sys::desktop::game_holds_screen()
            && AttachThreadInput(me, front, true).as_bool()
        {
            let _ = BringWindowToTop(menu);
            let _ = SetForegroundWindow(menu);
            let _ = AttachThreadInput(me, front, false);
        }
        if GetForegroundWindow() == menu {
            FRONTED.set(menu)
        }
    }
}
const ACTIVATE_LATER: u32 = WM_APP + 0x47;
thread_local! {static ACTIVATING:std::cell::Cell<HWND>=const{std::cell::Cell::new(HWND(std::ptr::null_mut()))};}
// Windows may give focus to Explorer's taskbar or clear it while Show
// Desktop animates. Only a direct hit on a verified desktop counts then.
// A non-shell foreground (including a picker) never qualifies.
fn swipe_anchor(
    desktop_or_taskbar: bool,
    focus_empty: bool,
    covering_desktop: bool,
    topmost: bool,
) -> bool {
    (desktop_or_taskbar || focus_empty) && covering_desktop && !topmost
}

// An active Progman can reclaim the foreground above a non-activating
// HWND_TOP popup on the very next frame. Owned popups stay above their
// owner without being topmost. Bind only while Explorer owns this exact
// desktop and tile. Never acquire ownership from a taskbar or a picker.
fn desktop_binding(
    foreground: HWND,
    cover: HWND,
    widget: HWND,
    owner: Option<HWND>,
    verified_desktop: bool,
) -> Option<HWND> {
    (verified_desktop
        && !foreground.is_invalid()
        && (cover == foreground || (cover == widget && owner == Some(foreground))))
    .then_some(foreground)
}

#[test]
fn desktop_binding_releases_after_swipe_and_never_follows_a_picker() {
    let handles = [0_u8; 3];
    let [desktop, widget, app] = handles
        .each_ref()
        .map(|token| HWND(std::ptr::from_ref(token).cast_mut().cast()));
    let bound = desktop_binding(desktop, desktop, widget, None, true);
    assert_eq!(bound, Some(desktop));
    assert_eq!(desktop_binding(desktop, widget, widget, bound, true), bound);
    assert_eq!(desktop_binding(app, widget, widget, bound, false), None);
    assert_eq!(desktop_binding(desktop, app, widget, bound, true), None);
    assert_eq!(desktop_binding(app, app, widget, None, false), None);
    assert_eq!(desktop_binding(desktop, widget, widget, None, true), None);
}

// During mount, reflow or drop the current HWND can still be at its
// previous location. Probe only the destination that SetWindowPos will use.
fn widget_probe(position: [i32; 2], old: RECT) -> POINT {
    POINT {
        x: position[0] + (old.right - old.left) / 2,
        y: position[1] + (old.bottom - old.top) / 2,
    }
}
#[test]
fn swipe_anchor_requires_a_direct_desktop_cover() {
    let p = widget_probe(
        [-600, 410],
        RECT {
            left: 100,
            top: 30,
            right: 500,
            bottom: 230,
        },
    );
    assert_eq!((p.x, p.y), (-400, 510));
    assert!(swipe_anchor(true, false, true, false)); // Explorer desktop or taskbar
    assert!(swipe_anchor(false, true, true, false)); // between foreground windows
    assert!(!swipe_anchor(false, false, true, false)); // app active
    for empty in [true, false] {
        assert!(!swipe_anchor(!empty, empty, false, false)); // picker covers tile
        assert!(!swipe_anchor(!empty, empty, true, true)); // never enter topmost band
    }
}

impl Host<'_> {
    /// Explicit logical hit areas for stationary targets or transparent gaps.
    pub fn regions(&self, areas: &[(usize, [u32; 4])]) -> Result<()> {
        // Validate before touching the live map. Animated hit targets retain capacity.
        if areas.iter().any(|&(_, [x, y, w, h])| {
            w == 0
                || h == 0
                || x.checked_add(w).is_none_or(|end| end > self.tree.width)
                || y.checked_add(h).is_none_or(|end| end > self.tree.height)
        }) {
            return Err(E_INVALIDARG.into());
        }
        REGIONS.with_borrow_mut(|map| {
            let (scale, out) = map.entry(self.hwnd().0 as usize).or_default();
            *scale = self.scale;
            out.clear();
            out.extend(
                areas
                    .iter()
                    .map(|&(id, [x, y, w, h])| (id, [x, y, x + w, y + h])),
            );
        });
        Ok(())
    }
    /// Clicks reach this window only inside these logical rectangles; anywhere else they
    /// go to whatever is underneath, in any process (a window region: `regions`' gaps
    /// pass clicks to this thread's windows only). Content outside them is not shown,
    /// so cover what animates too. Empty: the whole window again. Use on a window that
    /// keeps its size (e.g. `reserve` room around a card).
    pub fn hit_area(&self, rects: &[[u32; 4]]) -> Result<()> {
        self.window_region(rects, self.scale, self.margin)
    }
    /// Clip native thumbnails to a marginless continuous plate after placement.
    pub fn clip_thumbnail_plate(&self, radius: f32) -> Result<()> {
        self.window_region(
            &crate::liquid::thumbnail_rows(self.root.Size()?, radius, self.scale),
            1.,
            0,
        )
    }
    fn window_region(&self, rects: &[[u32; 4]], scale: f32, margin: i32) -> Result<()> {
        use windows::Win32::Graphics::Gdi::{
            CombineRgn, CreateRectRgn, DeleteObject, RGN_OR, SetWindowRgn,
        };
        let px = |v: u32| (v as f32 * scale).round() as i32 + margin;
        // SAFETY: GDI regions owned here until SetWindowRgn takes the combined one.
        unsafe {
            if rects.is_empty() {
                SetWindowRgn(self.hwnd(), None, true);
                return Ok(());
            }
            let all = CreateRectRgn(0, 0, 0, 0);
            for &[x, y, w, h] in rects {
                let one = CreateRectRgn(px(x), px(y), px(x + w), px(y + h));
                CombineRgn(Some(all), Some(all), Some(one), RGN_OR);
                let _ = DeleteObject(one.into());
            }
            if SetWindowRgn(self.hwnd(), Some(all), true) == 0 {
                let _ = DeleteObject(all.into());
                return Err(windows::core::Error::from_thread());
            }
        }
        Ok(())
    }
    pub(crate) fn region_hit(&self, x: i32, y: i32) -> Option<Option<usize>> {
        target(self.hwnd(), x, y)
    }
    /// Read back capture protection on our own visible fixture.
    pub fn exclude_capture(&self) -> Result<()> {
        // SAFETY: the current process owns this host.
        unsafe { SetWindowDisplayAffinity(self.hwnd(), WDA_EXCLUDEFROMCAPTURE) }
    }
    pub fn capture_excluded(&self) -> Result<bool> {
        let mut affinity = 0;
        // SAFETY: query our own visible host and a stack-owned integer.
        unsafe {
            GetWindowDisplayAffinity(self.hwnd(), &mut affinity)?;
        }
        Ok(affinity == WDA_EXCLUDEFROMCAPTURE.0)
    }
    /// Explorer teardown may destroy a popup it owned. Only the creating
    /// thread may reuse or position its own hosts.
    pub fn desktop_host_alive(&self) -> bool {
        // SAFETY: read-only handle and calling thread queries.
        unsafe {
            GetWindowThreadProcessId(self.hwnd(), None)
                == windows::Win32::System::Threading::GetCurrentThreadId()
        }
    }

    pub fn desktop_owner(&self) -> Option<bool> {
        // SAFETY: only compare the current popup owner with the foreground.
        unsafe {
            GetWindow(self.hwnd(), GW_OWNER)
                .ok()
                .map(|h| h == GetForegroundWindow())
        }
    }

    /// Keep our tool window in the non-topmost band directly above the desktop.
    pub fn desktop(&self, position: [i32; 2], dim: bool) -> Result<()> {
        // SAFETY: only the owned host is modified. Explorer handles are Z-order anchors.
        unsafe {
            let hwnd = self.hwnd();
            if !self.desktop_host_alive() {
                return Ok(());
            }
            if self.hidden || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0 == 0 {
                return Err(E_INVALIDARG.into());
            }
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)?;
            let flags = SWP_NOACTIVATE | SWP_NOSIZE;
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 {
                // Demote directly to the bottom. A stale Explorer anchor below
                // must not leave the widget at the top of the normal window band.
                SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags | SWP_NOMOVE)?;
            }
            // The desktop's icon view lives in Progman or (Show Desktop, wallpaper apps) a
            // WorkerW. Only those: an old-style file dialog (a screenshot tool's Save As) also
            // holds a SHELLDLL_DefView, and anchoring to it put the widgets over every app.
            let shell = GetShellWindow();
            let mut shell_pid = 0;
            GetWindowThreadProcessId(shell, Some(&mut shell_pid));
            let explorer_surface = |h: HWND, allow_taskbar: bool| {
                if h.is_invalid() || shell_pid == 0 || !IsWindowVisible(h).as_bool() {
                    return false;
                }
                let mut pid = 0;
                if GetWindowThreadProcessId(h, Some(&mut pid)) == 0 || pid != shell_pid {
                    return false;
                }
                let mut class = [0u16; 32];
                let n = GetClassNameW(h, &mut class).max(0) as usize;
                let class = String::from_utf16_lossy(&class[..n]);
                matches!(class.as_str(), "Progman" | "WorkerW")
                    || (allow_taskbar
                        && matches!(class.as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"))
            };
            let explorer_desktop = |h| explorer_surface(h, false);
            let topmost = |h| GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
            let foreground = GetForegroundWindow();
            let shell_focus = explorer_surface(foreground, true);
            let mut r = RECT::default();
            let cover = if (shell_focus || foreground.is_invalid())
                && GetWindowRect(hwnd, &mut r).is_ok()
            {
                GetAncestor(WindowFromPoint(widget_probe(position, r)), GA_ROOT)
            } else {
                HWND::default()
            };
            let swipe = swipe_anchor(
                shell_focus,
                foreground.is_invalid(),
                explorer_desktop(cover),
                !cover.is_invalid() && topmost(cover),
            );
            let owner = GetWindow(hwnd, GW_OWNER).ok();
            let binding = desktop_binding(
                foreground,
                cover,
                hwnd,
                owner,
                explorer_desktop(foreground)
                    && !topmost(foreground)
                    && GetForegroundWindow() == foreground,
            );
            if owner != binding {
                // This is a WS_POPUP, so GWLP_HWNDPARENT sets its owner, not
                // its parent. No Explorer window or topmost flag is modified.
                SetWindowLongPtrW(
                    hwnd,
                    GWLP_HWNDPARENT,
                    binding.unwrap_or_default().0 as isize,
                );
            }
            if owner.is_some() && binding.is_none() && !shell_focus {
                // During swipe-back the active app can appear before Progman
                // drops behind it. Do not anchor to that still-raised desktop.
                SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags | SWP_NOMOVE)?;
                return Ok(());
            }
            let mut desktop = shell;
            // Explorer raises Progman in front of even cloaked/minimised
            // windows during Show Desktop. Its previous HWND is not a safe
            // insertion point there. Only lift when Explorer itself owns
            // focus AND the exact tile centre. Never join the topmost band.
            if swipe && foreground == cover && GetForegroundWindow() == cover {
                self.root.SetOpacity(if dim { 0.68 } else { 1. })?;
                return SetWindowPos(
                    hwnd,
                    Some(HWND_TOP),
                    position[0],
                    position[1],
                    0,
                    0,
                    flags | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
                );
            }
            if cover == hwnd && explorer_desktop(foreground) {
                // Already exposed on this desktop. A second recovery pass for a
                // neighbouring tile must not put this one under a sibling WorkerW.
                self.root.SetOpacity(if dim { 0.68 } else { 1. })?;
                return SetWindowPos(
                    hwnd,
                    None,
                    position[0],
                    position[1],
                    0,
                    0,
                    flags | SWP_NOZORDER | SWP_SHOWWINDOW,
                );
            }
            if swipe {
                desktop = cover;
            } else {
                let mut h = GetTopWindow(None).ok();
                for _ in 0..4096 {
                    let Some(current) = h else { break };
                    if explorer_desktop(current)
                        && !topmost(current)
                        && FindWindowExW(Some(current), None, w!("SHELLDLL_DefView"), None).is_ok()
                    {
                        desktop = current;
                        break;
                    }
                    h = GetWindow(current, GW_HWNDNEXT).ok();
                }
            }
            let mut anchor = GetWindow(desktop, GW_HWNDPREV).ok();
            for _ in 0..512 {
                let Some(a) = anchor else { break };
                if IsWindowVisible(a).as_bool() {
                    break;
                }
                anchor = GetWindow(a, GW_HWNDPREV).ok();
            }
            let anchor = anchor.filter(|v| !topmost(*v));
            let (anchor, flags) = match anchor {
                Some(a) if a == hwnd => (None, flags | SWP_NOZORDER),
                Some(a) => (Some(a), flags),
                // Show Desktop may put the icon view first in the normal band.
                // HWND_BOTTOM would bury every widget under that same view.
                // With no ordinary window above the desktop, TOP is the slot
                // immediately above it. Recheck foreground before using it.
                None if GetForegroundWindow() == foreground
                    && explorer_desktop(desktop)
                    && !topmost(desktop)
                    && (swipe
                        || (foreground == desktop
                            && FindWindowExW(
                                Some(desktop),
                                None,
                                w!("SHELLDLL_DefView"),
                                None,
                            )
                            .is_ok())) =>
                {
                    (Some(HWND_TOP), flags)
                }
                // No reliable desktop anchor during capture or Explorer restart.
                None => (Some(HWND_BOTTOM), flags),
            };
            self.root.SetOpacity(if dim { 0.68 } else { 1. })?;
            SetWindowPos(
                hwnd,
                anchor,
                position[0],
                position[1],
                0,
                0,
                flags | SWP_SHOWWINDOW,
            )
            .or_else(|_| {
                // An anchor can be protected or have disappeared: keep the widget where it is
                // (HWND_NOTOPMOST would lift it over every app); the next restack retries.
                SetWindowPos(
                    hwnd,
                    None,
                    position[0],
                    position[1],
                    0,
                    0,
                    SWP_SHOWWINDOW | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                )
            })
        }
    }
    fn prime_edge(&self, edge: f32) -> Result<()> {
        let x = edge * self.scale();
        let seed = self.ui.c.CreateScalarKeyFrameAnimation()?;
        seed.InsertKeyFrame(0., x)?;
        seed.InsertKeyFrame(1., x)?;
        seed.SetDuration(windows::Foundation::TimeSpan { Duration: 10000 })?;
        // Arrival animates Shift, not the layout offset. Parking on Offset.X
        // stranded the panel one width to the right on every later open.
        self.settling.borrow_mut().remove(&(1, true));
        crate::effects::shift(self.layer(1)?)?.StartAnimation(windows::core::h!("Shift.X"), &seed)
    }
    /// Commit opacity and hit transparency together on a retained nonactivating panel.
    pub fn panel_visible(&self, on: bool, edge: f32) -> Result<()> {
        // Hidden compositor measurements must never show a window. Submit
        // the same animation with visual opacity in place of DWM uncloaking.
        if self.hidden && self.ui.materials.proof {
            if !on || edge == 0. {
                self.prime_edge(edge)?;
            }
            // Visual capture ignores the transform and opacity of its root.
            self.layer(1)?.SetOpacity(if on { 1. } else { 0. })?;
            drop(self.ui.c.RequestCommitAsync()?);
            return Ok(());
        }
        // SAFETY: only change the mouse pass-through flag on our own layered tool host.
        unsafe {
            let h = self.hwnd();
            let style = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if self.hidden || style & WS_EX_NOACTIVATE.0 == 0 || style & WS_EX_LAYERED.0 == 0 {
                return Err(E_INVALIDARG.into());
            }
            let next = if on {
                style & !WS_EX_TRANSPARENT.0
            } else {
                style | WS_EX_TRANSPARENT.0
            };
            if next != style && SetWindowLongW(h, GWL_EXSTYLE, next as i32) == 0 {
                return Err(windows::core::Error::from_thread());
            }
        }

        use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
        if !on {
            self.clear_lens();
        } else if self.visible() {
            self.prepare_lens();
        }
        let cloak = i32::from(!on);
        // SAFETY: four-byte BOOL on our own retained panel. Opacity and mouse
        // pass-through remain the fallback on systems without cloaking.
        let cloaked = unsafe {
            DwmSetWindowAttribute(self.hwnd(), DWMWA_CLOAK, (&raw const cloak).cast(), 4).is_ok()
        };
        if (!on && cloaked) || (on && edge == 0.) {
            // Prime the rim behind the cloak. For instant or fade-only opens,
            // replace that animation explicitly even if the base offset is zero.
            self.prime_edge(edge)?;
        }
        self.root.SetOpacity(if on || cloaked { 1. } else { 0. })?;
        if on && !self.visible() {
            self.show_inactive()?
        }
        drop(self.ui.c.RequestCommitAsync()?);
        Ok(())
    }
    /// A resident surface keeps its redirection target initialized. The caller
    /// has released focus and capture before parking it.
    pub fn park(&self) {
        self.clear_lens();
        if ACTIVATING.get() == self.hwnd() {
            ACTIVATING.set(HWND::default());
        }
        if self.hidden {
            return;
        }
        if !self.visible() {
            // A pre-warm that was never shown: show it once behind the cloak, so DWM sets
            // up the window now and the first open is an uncloak (Apps 18 ms -> ~5 ms).
            if self.parked.get() || glass_sys::desktop::game_holds_screen() {
                return;
            }
            // SAFETY: only our own interactive tool window is shown, cloaked and inactive.
            let shown = self.cloak_resident(1).is_ok()
                && unsafe {
                    SetWindowPos(
                        self.hwnd(),
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    )
                }
                .is_ok();
            if shown {
                self.parked.set(true)
            } else {
                let _ = self.cloak_resident(0);
                self.conceal()
            }
            return;
        }
        if self.cloak_resident(1).is_ok() {
            self.parked.set(true)
        } else {
            self.conceal()
        }
    }
    fn cloak_resident(&self, value: i32) -> Result<()> {
        use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
        // SAFETY: BOOL is four bytes. This operation only affects the host owned by this STA.
        unsafe { DwmSetWindowAttribute(self.hwnd(), DWMWA_CLOAK, (&raw const value).cast(), 4) }
    }
    fn unpark(&self) -> Result<bool> {
        if !self.parked.get() {
            return Ok(false);
        }
        self.cloak_resident(0)?;
        self.parked.set(false);
        Ok(true)
    }
    pub fn clear_lens(&self) {
        for light in self.lighting.values() {
            light.clear_sample();
        }
    }
    pub fn prepare_lens(&self) {
        if self.hidden || self.ui.materials.proof || !glass_sys::tint::lens_sample() {
            return;
        }
        let _ = crate::liquid::sample::prepare(
            self.ui,
            self.hwnd(),
            &self.tree,
            &self.lighting,
            self.scale,
            self.margin,
        );
    }
    pub fn show_inactive(&self) -> Result<()> {
        // SAFETY: only our own interactive no-activate, tool-style HWND may be exposed.
        unsafe {
            let flags = GetWindowLongW(self.hwnd(), GWL_EXSTYLE) as u32;
            if self.hidden || flags & WS_EX_NOACTIVATE.0 == 0 || flags & WS_EX_TOOLWINDOW.0 == 0 {
                return Err(E_INVALIDARG.into());
            }
            // Backstop for every surface: nothing shows itself over a game (a topmost
            // window there knocked V1's games out of fullscreen). It stays hidden.
            if glass_sys::desktop::game_holds_screen() {
                return Ok(());
            }
            if !self.visible() || self.parked.get() {
                self.prepare_lens();
            }
            if self.unpark()? {
                return Ok(());
            }
            SetWindowPos(
                self.hwnd(),
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        }
    }
    /// Physical panel origin, logical corner radius and transparent shadow room.
    pub fn place(&mut self, origin: [i32; 2], radius: f32, margin: u16) -> Result<()> {
        if !(0.0..=4096.).contains(&radius) || margin > 256 {
            return Err(E_INVALIDARG.into());
        }
        self.clear_lens();
        let m = (margin as f32 * self.scale).round() as i32;
        self.radius = radius;
        self.margin = m;
        self.margin_dip = margin;
        self.set_tree(self.tree.clone())?;
        // SAFETY: move this STA's owned HWND without activation.
        unsafe {
            SetWindowPos(
                self.hwnd(),
                None,
                origin[0].saturating_sub(m),
                origin[1].saturating_sub(m),
                0,
                0,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
            )
        }
    }
    pub(crate) fn inset(&self) -> i32 {
        self.margin
    }
    /// Physical window extent, including any space retained for a shrinking panel.
    pub fn window_extent(&self) -> Result<[i32; 2]> {
        let mut r = RECT::default();
        // SAFETY: this host owns its window and the output rectangle.
        unsafe {
            GetWindowRect(self.hwnd(), &mut r)?;
        }
        Ok([r.right - r.left, r.bottom - r.top])
    }
    fn resize_window(&self, size: Vector2) -> Result<()> {
        let r = (self.radius * self.scale).min(size.X.min(size.Y) * 0.5);
        let key = Some((size, self.margin, r));
        let extent = [
            size.X as i32 + 2 * self.margin,
            size.Y as i32 + 2 * self.margin,
        ];
        let at = self.moving.take();
        if at.is_none()
            && !self.layers.is_empty()
            && self.window_key.get() == key
            && self.window_extent().is_ok_and(|e| e == extent)
        {
            return Ok(());
        }
        self.window_key.set(key);
        // SAFETY: size and centre our own content window without activation.
        unsafe {
            let [x, y] = at.map_or(
                [
                    (GetSystemMetrics(SM_CXSCREEN) - size.X as i32) / 2,
                    if GetWindowLongW(self.window.0, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0
                    {
                        200
                    } else {
                        GetSystemMetrics(SM_CYSCREEN) / 2
                    } - size.Y as i32 / 2,
                ],
                |[x, y]| [x.saturating_sub(self.margin), y.saturating_sub(self.margin)],
            );
            SetWindowPos(
                self.window.0,
                None,
                x,
                y,
                size.X as i32 + 2 * self.margin,
                size.Y as i32 + 2 * self.margin,
                SWP_NOACTIVATE
                    | SWP_NOZORDER
                    | if self.layers.is_empty() || at.is_some() {
                        SET_WINDOW_POS_FLAGS(0)
                    } else {
                        SWP_NOMOVE
                    },
            )?
        }
        let c = &self.ui.c;
        let root = self.root.clone();
        root.SetSize(size)?;
        root.SetOffset(Vector3::new(self.margin as f32, self.margin as f32, 0.))?;
        let geo = c.CreateRoundedRectangleGeometry()?;
        geo.SetSize(size)?;
        // SAFETY: our class reserves a pointer-sized extra word for hit-test geometry.
        unsafe {
            SetWindowLongPtrW(
                self.hwnd(),
                WINDOW_LONG_PTR_INDEX(0),
                ((self.margin << 16) | r.round() as i32) as isize,
            );
        }
        geo.SetCornerRadius(Vector2::new(r, r))?;
        if self.unclipped {
            root.SetClip(None::<&CompositionClip>)?;
        } else {
            root.SetClip(&c.CreateGeometricClipWithGeometry(&geo)?)?;
        }
        Ok(())
    }
    /// The window content size for a tree of this extent (at least `reserve`).
    fn room(&self, size: Vector2) -> Vector2 {
        let [w, h] = self.reserve.map(|v| (v as f32 * self.scale).round());
        Vector2::new(size.X.max(w), size.Y.max(h))
    }
    /// Keep the window at least `size` DIP (e.g. the tallest page) so page changes
    /// smaller than it never resize the window: the shell FLIPs its own height and
    /// clip inside. Use with a transparent tree whose glass has its own backdrop;
    /// set `regions` so the unused room is not a hit target. `[0, 0]` turns it off.
    pub fn reserve(&mut self, size: [u32; 2]) -> Result<()> {
        if size.iter().any(|v| *v > 8192) {
            return Err(E_INVALIDARG.into());
        }
        self.reserve = size;
        self.set_tree(self.tree.clone()).map(|_| ())
    }
    /// Without the root clip, content may travel into the `place` margin (a drop
    /// that starts above, an overshoot below) instead of being cut at the panel edge.
    pub fn clip_root(&mut self, on: bool) -> Result<()> {
        self.unclipped = !on;
        self.window_key.set(None);
        self.resize_window(self.root.Size()?)
    }
    /// Replace the tree and move the window in one step: one `SetWindowPos` (move
    /// and size together) in the same compositor tick as the new content. Use it to
    /// trim a bottom-anchored panel from the top after its shrink has landed.
    /// `origin` is the physical panel origin, as for `place`.
    pub fn set_tree_at(&mut self, tree: Node, origin: [i32; 2]) -> Result<()> {
        self.clear_lens();
        self.moving.set(Some(origin));
        let result = self.set_tree(tree).map(|_| ());
        self.moving.set(None);
        result
    }
    pub fn sync_dpi(&mut self) -> Result<()> {
        if self
            .trim
            .as_ref()
            .is_some_and(|t| t.done.load(std::sync::atomic::Ordering::Acquire))
        {
            self.resize_window(self.room(extent(&self.tree, self.scale)))?;
            self.trim = None;
        }
        let generation = self.ui.recover(false)?;
        self.observe_hour();
        let rebuild = self.generation != generation || self.theme != THEME.get();
        if self.generation != generation {
            fn refresh(host: &Host, node: &Node, index: &mut usize) -> Result<()> {
                let key = node.id(*index);
                *index += 1;
                if matches!(node.paint, Paint::Text { .. } | Paint::Image { .. }) {
                    host.redraw(host.layer(key)?, node)?
                }
                for child in &node.children {
                    refresh(host, child, index)?
                }
                Ok(())
            }
            refresh(self, &self.tree, &mut 0)?;
            self.labels.clear();
            self.outgoing.clear();
            self.generation = generation;
        }
        if rebuild {
            self.refresh_backdrop = true;
            self.theme = THEME.get();
            if !self.lighting.is_empty() || !self.tree.transparent {
                self.lighting.clear();
                self.set_tree(self.tree.clone())?;
            }
        }
        // SAFETY: this private class stores only the most recent pending DPI in user data.
        let dpi = unsafe { SetWindowLongPtrW(self.window.0, GWLP_USERDATA, 0) };
        if dpi > 0 && !self.hidden {
            self.scale = dpi as f32 / 96.;
            REGIONS.with_borrow_mut(|map| {
                if let Some((s, _)) = map.get_mut(&(self.hwnd().0 as usize)) {
                    *s = self.scale;
                }
            });
            self.margin = (self.margin_dip as f32 * self.scale).round() as i32;
            self.set_tree(self.tree.clone())?;
        }
        Ok(())
    }
    pub fn set_tree(
        &mut self,
        tree: Node,
    ) -> Result<HashMap<usize, (crate::Bounds, crate::Bounds)>> {
        self.update(tree, None)
    }
    /// Atomic layout + FLIP. Do not overwrite in-flight compositor properties.
    pub fn animate_tree(&mut self, tree: Node, motion: crate::Motion) -> Result<()> {
        // An animated rebuild answers a press itself (a knob that stretches, a row that
        // selects): the engine's default press stays off that event.
        crate::motion::touch(true);
        let retarget = self.tree.size() != tree.size();
        let changes = self.update(tree, Some(motion))?;
        let deferred = self.root.Size()? != self.room(extent(&self.tree, self.scale));
        if !deferred || retarget {
            self.trim = None;
        }
        // A hover or clock refresh with the same destination must not finish an ongoing shrink.
        if deferred && self.trim.is_none() {
            let batch = self
                .ui
                .c
                .CreateScopedBatch(CompositionBatchTypes::Animation)?;
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let signal = done.clone();
            // SAFETY: retain only the numeric ID of this STA to wake its normal message pump.
            let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
            let token =
                batch.Completed(&windows::Foundation::TypedEventHandler::new(move |_, _| {
                    signal.store(true, std::sync::atomic::Ordering::Release);
                    // SAFETY: WM_NULL has no side effects or pointer payload.
                    unsafe {
                        let _ = PostThreadMessageW(tid, WM_NULL, WPARAM(0), LPARAM(0));
                    }
                    Ok(())
                }));
            let result = changes
                .into_iter()
                .try_for_each(|(key, change)| self.flip(key, change, motion));
            batch.End()?;
            self.trim = Some(PendingTrim {
                batch,
                token: token?,
                done,
            });
            result
        } else {
            changes
                .into_iter()
                .try_for_each(|(key, change)| self.flip(key, change, motion))
        }
    }
    fn update(
        &mut self,
        tree: Node,
        animate: Option<crate::Motion>,
    ) -> Result<HashMap<usize, (crate::Bounds, crate::Bounds)>> {
        crate::motion::touch(false);
        // Borrow the old tree during reconciliation without cloning artwork.
        let previous = std::mem::replace(&mut self.tree, Node::leaf(1, 1, Paint::Empty)?);
        let result = self.update_from(&previous, tree, animate);
        if result.is_err() {
            self.tree = previous;
        }
        result
    }
    fn update_from(
        &mut self,
        previous: &Node,
        tree: Node,
        animate: Option<crate::Motion>,
    ) -> Result<HashMap<usize, (crate::Bounds, crate::Bounds)>> {
        self.outgoing.clear();
        let mut next = HashMap::new();
        index_tree(&tree, self.scale, None, [0, 0], &mut next)?;
        let mut old = HashMap::new();
        if !self.layers.is_empty() {
            index_tree(previous, self.scale_before, None, [0, 0], &mut old)?
        }
        let mut stop = crate::Motion::resolve(
            crate::Preset::Default,
            "layout",
            |_| None,
            true,
            false,
            false,
        );
        stop.instant = true;
        let mut dropped = Vec::new();
        for (&id, flight) in &mut self.flips {
            let unchanged = old.get(&id).zip(next.get(&id)).is_some_and(|(a, b)| {
                a.origin() == b.origin() && a.size() == b.size() && a.paint == b.paint
            });
            if (animate.is_some() || unchanged)
                && self.scale_before == self.scale
                && next.contains_key(&id)
            {
                continue;
            }
            if let Some(node) = next.get(&id).or_else(|| old.get(&id)) {
                let end = node.rect;
                flight.target(end.origin, [1., 1.], stop)?;
                if let Some((geo, _)) = self.geometry.get(&id) {
                    flight.resize(geo, end.size, end.size, stop)?;
                }
            }
            dropped.push(id);
        }
        let mut changed = HashMap::new();
        for (&id, node) in &next {
            if self.scale_before == self.scale
                && let Some(prev) = old.get(&id)
            {
                let mut a = prev.rect;
                let b = node.rect;
                // A progress track owns its geometry. Only translate it during
                // reflow, otherwise FLIP grows its fill to the old tile size.
                if node.progress.is_some() {
                    a.size = b.size;
                }
                if a.origin != b.origin || a.size != b.size {
                    changed.insert(id, (a, b));
                }
            }
        }
        let size = self.room(extent(&tree, self.scale));
        if size.X > 8192. || size.Y > 8192. {
            return Err(E_INVALIDARG.into());
        }
        let mut viewport = size;
        if animate.is_some_and(|m| !m.instant && !m.fade) && self.scale_before == self.scale {
            let prior = self.root.Size()?;
            viewport = Vector2::new(size.X.max(prior.X), size.Y.max(prior.Y));
        } else {
            self.trim = None;
        }
        self.resize_window(viewport)?;
        let c = &self.ui.c;
        let root = self.root.clone();
        if self.refresh_backdrop || tree.transparent != previous.transparent {
            if let Some(previous) = self.backdrop.take() {
                root.Children()?.Remove(&previous)?;
            }
            if !tree.transparent {
                let group = c.CreateContainerVisual()?;
                group.SetRelativeSizeAdjustment(Vector2::new(1., 1.))?;
                blur::apply(&self.ui.materials, c, self.window.0, &group)?;
                root.Children()?.InsertAtBottom(&group)?;
                self.backdrop = Some(group);
            }
            self.refresh_backdrop = false;
        }
        if self.layers.is_empty() {
            self.target.SetRoot(&root)?;
        }
        // A key that comes back during its exit keeps its layer and fades back in.
        let mut revived = std::collections::HashSet::new();
        let layers = &mut self.layers;
        self.departing.retain(|id, exit| {
            if next.contains_key(id) {
                if let Some(v) = exit.revive() {
                    layers.insert(*id, v);
                    revived.insert(*id);
                }
                return false;
            }
            !exit.finished()
        });
        let settling = self.settling.get_mut();
        settling.retain(|(id, _), _| next.contains_key(id));
        // A revived layer is mid-fade: its entrance continues from there.
        let soon = std::time::Instant::now() + std::time::Duration::from_secs(1);
        settling.extend(revived.iter().map(|id| ((*id, false), soon)));
        // Every keyed node whose parent stays runs an exit; its removed subtree rides along.
        let exit = |id: usize| {
            let m = animate.filter(|m| !m.instant)?;
            let n = old.get(&id)?;
            (id < crate::POSITION && n.parent.is_some_and(|p| next.contains_key(&p)))
                .then_some((m, n))
        };
        for (&id, v) in &self.layers {
            if !next.contains_key(&id) {
                let mut top = id;
                while let Some(p) = old
                    .get(&top)
                    .and_then(|n| n.parent)
                    .filter(|p| !next.contains_key(p))
                {
                    top = p;
                }
                let leave = exit(id).map(|(m, n)| (m, n, n.exit.unwrap_or(crate::Appear::EXIT)));
                if top != id && exit(top).is_some_and(|(_, n)| n.exit.is_none_or(|a| a.ms > 0.)) {
                    // Carried inside a departing ancestor.
                } else if let Some((m, n, a)) = leave.filter(|(_, _, a)| a.ms > 0.) {
                    // A label in a resizing parent holds until the clip has hidden it.
                    let hold = n.exit.is_none()
                        && matches!(n.paint, Paint::Text { .. })
                        && n.parent.and_then(|p| changed.get(&p)).is_some_and(
                            |(a, b): &(crate::Bounds, crate::Bounds)| a.size != b.size,
                        );
                    let exit = crate::effects::Exit::new(v, (!hold).then_some(a), m, self.scale)?;
                    self.departing.insert(id, exit);
                } else {
                    if let Ok(parent) = v.Parent() {
                        parent.Children()?.Remove(v)?;
                    }
                    // Releasing a retired layer disposes its subtree: hand back reparented survivors first.
                    v.Children()?.RemoveAll()?;
                }
                self.lighting.remove(&id);
                self.fills.remove(&id);
                self.geometry.remove(&id);
                self.glides.get_mut().remove(&id);
                self.rings.get_mut().remove(&id);
                self.clips.get_mut().remove(&id);
            }
        }
        self.labels.retain(|id, _| {
            *id < crate::POSITION
                && next
                    .get(id)
                    .is_some_and(|n| matches!(n.paint, Paint::Text { .. }))
        });
        self.layers.retain(|k, _| next.contains_key(k));
        let root_id = tree.id(0);
        self.mount(
            &tree,
            &mut MountPass::default(),
            &old,
            &next,
            animate,
            &revived,
        )?;
        // Mount must not overwrite the final component keyframes with vector
        // setters in this same compositor commit (it freezes the current sample).
        for id in dropped {
            self.flips.remove(&id);
        }
        if !old.contains_key(&root_id) || old[&root_id].parent.is_some() {
            attach(&root, &self.layers[&root_id], None)?;
        }
        if !self.hidden
            && (self.scale_before != self.scale
                || self.margin_dip != self.accessible_margin
                || !previous.same_accessibility(&tree))
        {
            self.accessible_margin = self.margin_dip;
            let hwnd = self.hwnd();
            crate::edit::elements(
                &self.accessibility,
                hwnd,
                &tree,
                self.scale,
                self.margin_dip as u32,
            )?;
        }
        self.tree = tree;
        self.scale_before = self.scale;
        Ok(changed)
    }
    fn mount(
        &mut self,
        node: &Node,
        pass: &mut MountPass,
        old: &HashMap<usize, Layout>,
        next: &HashMap<usize, Layout>,
        animate: Option<crate::Motion>,
        revived: &std::collections::HashSet<usize>,
    ) -> Result<()> {
        let id = node.id(pass.index);
        pass.index += 1;
        let c = &self.ui.c;
        let s = self.scale;
        let existing = self.layers.get(&id);
        let v = match existing {
            Some(v) => v.clone(),
            None => c.CreateContainerVisual()?,
        };
        let rect = next[&id].rect;
        let size = Vector2::new(rect.size[0], rect.size[1]);
        let prev = old.get(&id);
        if self.scale_before != s
            || (!self.flips.contains_key(&id) && prev.is_none_or(|n| n.rect.origin != rect.origin))
        {
            let [x, y] = rect.origin;
            v.SetOffset(Vector3::new(x, y, 0.))?;
        }
        if node.tint_ms == 0
            || existing.is_none()
            || self.scale_before != s
            || prev.is_none_or(|p| p.rect.size != rect.size)
        {
            v.SetSize(size)?;
        }
        if existing.is_none() {
            self.layers.insert(id, v.clone());
        }
        let retained = if let Some(previous) = prev
            && let (
                Paint::Rect {
                    argb: a,
                    radius: r,
                    border: b,
                },
                Paint::Rect {
                    argb: z,
                    radius: x,
                    border: y,
                },
            ) = (&previous.paint, &node.paint)
            && a != z
            && r == x
            && b == y
            && previous.tint_cap == node.tint_cap
            && same_material(previous.material, node.material)
            && let Some(brush) = self.fills.get(&id)
        {
            let fill = if node.material.is_some() {
                (*z & 0xffffff) | ((*z >> 24).min(node.tint_cap as _) << 24)
            } else {
                *z
            };
            if let Some(motion) = animate.filter(|m| !m.instant) {
                if node.tint_ms == 0 {
                    self.tint(id, fill, motion)?;
                } else {
                    pass.tint(c, brush, fill, node.tint_ms, motion)?;
                }
            } else {
                brush.StopAnimation(windows::core::h!("Color"))?;
                brush.SetColor(rgba(fill))?;
            }
            true
        } else {
            false
        };
        // A Rect's corner mask is rasterised at its pixel radius (clamped to the size).
        let corner = |(w, h): (u32, u32)| match node.paint {
            Paint::Rect { radius, .. } => Some(crate::liquid::Materials::rect_corner(
                Vector2::new(w as f32 * s, h as f32 * s),
                radius * s,
                s,
                node.material.map_or(node.continuous, |m| m.squircle),
            )),
            _ => None,
        };
        let remount = prev.is_none_or(|n| {
            (!retained && (n.paint != node.paint || n.inset != node.inset))
                || (corner(node.size()).is_some()
                    && (self.scale_before != s || corner(n.size()) != corner(node.size())))
                || n.progress.is_some() != node.progress.is_some()
                || n.continuous != node.continuous
                || (node.continuous && (n.size() != node.size() || self.scale_before != s))
                || n.tint_cap != node.tint_cap
                || !same_material(n.material, node.material)
                || (node.material.is_some()
                    && (self.lighting.get(&id).is_none_or(|light| {
                        light.refract
                            != node.material.map_or(crate::liquid::Lens::Off, |style| {
                                crate::liquid::live_lens(size, s, style, self.ui.materials.proof)
                            })
                    }) || self.scale_before != s
                        || (n.size() != node.size() && node.material.is_some_and(|m| m.squircle))))
        });
        if !remount
            && prev.is_some_and(|n| n.size() != node.size())
            && let Some(light) = self.lighting.get(&id)
        {
            light.resize(size)?;
        }
        if remount {
            self.lighting.remove(&id);
            self.fills.remove(&id);
            self.geometry.remove(&id);
            v.SetClip(None::<&CompositionClip>)?;
            v.Children()?.RemoveAll()?;
            match &node.paint {
                Paint::Empty => {}
                Paint::Rect {
                    argb,
                    radius,
                    border,
                } => {
                    // The geometry is the animated model (FLIP, fills, glides); masked
                    // sprites follow its size. No vector shape: DWM tessellates those.
                    let shape = c.CreateContainerVisual()?;
                    shape.SetSize(size)?;
                    let geo = c.CreateRoundedRectangleGeometry()?;
                    geo.SetSize(size)?;
                    geo.SetCornerRadius(Vector2::new(radius * s, radius * s))?;
                    let squircle = node.material.map_or(node.continuous, |m| m.squircle);
                    let (corner, continuous) =
                        crate::liquid::Materials::rect_corner(size, *radius * s, s, squircle);
                    let mut source = rgba(*argb);
                    if node.material.is_some() {
                        source.A = source.A.min(node.tint_cap as _)
                    }
                    let brush = c.CreateColorBrushWithColor(source)?;
                    // The vector stroke was clipped to the outline on squircles and plates.
                    let outer = !continuous && node.material.is_none();
                    let paint =
                        |color: &CompositionColorBrush, border: Option<bool>| -> Result<()> {
                            use windows::core::{HSTRING, h};
                            let grid = self
                                .ui
                                .materials
                                .rect_mask(self.ui, c, corner, continuous, border)?;
                            let masked = c.CreateMaskBrush()?;
                            masked.SetSource(color)?;
                            masked.SetMask(&grid)?;
                            let sprite = c.CreateSpriteVisual()?;
                            sprite.SetBrush(&masked)?;
                            let follow = |v: &CompositionObject, key: &HSTRING, expr: &HSTRING| {
                                let e = c.CreateExpressionAnimationWithExpression(expr)?;
                                e.SetReferenceParameter(h!("g"), &geo)?;
                                v.StartAnimation(key, &e)
                            };
                            follow(&sprite.cast()?, h!("Size"), h!("g.Size"))?;
                            if node.progress.is_some() {
                                // A fill narrower than its two caps squeezes them, as the vector
                                // shape clamped its radius (a lens, not a cut-off cap).
                                let caps = 2. * (corner + u32::from(border.is_some())) as f32;
                                let x = HSTRING::from(format!("Min(1, g.Size.X / {caps})"));
                                let y = HSTRING::from(format!("Min(1, g.Size.Y / {caps})"));
                                for (key, expr) in [
                                    (h!("LeftInsetScale"), &x),
                                    (h!("RightInsetScale"), &x),
                                    (h!("TopInsetScale"), &y),
                                    (h!("BottomInsetScale"), &y),
                                ] {
                                    follow(&grid.cast()?, key, expr)?;
                                }
                            }
                            shape.Children()?.InsertAtTop(&sprite)
                        };
                    paint(&brush, None)?;
                    self.fills.insert(id, brush);
                    if let Some(color) = border {
                        paint(&c.CreateColorBrushWithColor(rgba(*color))?, Some(outer))?;
                    }
                    // Mount the tint first. Materials place the blur behind it
                    // and their reflection above it, below all child content.
                    v.Children()?.InsertAtTop(&shape)?;
                    if let Some(style) = node.material {
                        self.lighting.insert(
                            id,
                            self.ui.materials.mount(
                                self.ui,
                                c,
                                self.window.0,
                                &v,
                                *radius * s,
                                s,
                                style,
                            )?,
                        );
                    }
                    // Clips cost DWM CPU every dirty frame: only when a child reaches a corner.
                    if (node.material.is_some() || continuous) && spills(node, corner as f32 / s) {
                        let outline = if continuous {
                            self.ui.materials.outline(
                                c,
                                size,
                                *radius * s,
                                s,
                                node.material.unwrap_or(crate::Material {
                                    squircle: true,
                                    ..Default::default()
                                }),
                            )?
                        } else {
                            None
                        };
                        v.SetClip(&match &outline {
                            Some(curve) => c.CreateGeometricClipWithGeometry(curve)?,
                            None => c.CreateGeometricClipWithGeometry(&geo)?,
                        })?;
                    }
                    self.geometry.insert(id, (geo, shape));
                }
                _ => {
                    if let Some(label) = self.labels.remove(&id)
                        && animate.is_some_and(|m| !m.instant)
                        && matches!(node.paint, Paint::Text { .. })
                    {
                        self.outgoing.insert(id, label);
                    }
                    self.redraw(&v, node)?;
                    if id < crate::POSITION && matches!(node.paint, Paint::Text { .. }) {
                        self.labels.insert(id, v.Children()?.First()?.Current()?);
                    }
                }
            }
        } else if self.scale_before != s || prev.is_none_or(|n| n.rect.size != rect.size) {
            if let Paint::Rect { radius, .. } = node.paint {
                let (geo, shape) = self.geometry.get(&id).ok_or(E_FAIL)?;
                shape.SetSize(size)?;
                if !self.flips.contains_key(&id) {
                    geo.SetSize(size)?;
                }
                geo.SetCornerRadius(Vector2::new(radius * s, radius * s))?;
            } else if !matches!(node.paint, Paint::Empty) {
                self.redraw(&v, node)?
            }
        }
        if let Some(style) = node.material
            && prev.is_some_and(|n| n.material.is_some_and(|m| m.active != style.active))
        {
            let motion = animate.unwrap_or(crate::Motion {
                preset: crate::Preset::Snappy,
                instant: true,
                fade: false,
                live: false,
                speed: 1.,
            });
            self.glow(id, if style.active { 1. } else { 0. }, motion)?;
        }
        // A glide owns its fill until it is retargeted, the track resizes or remounts.
        let size_kept = prev.is_some_and(|n| n.rect.size == rect.size) && self.scale_before == s;
        let gliding = match self.glides.get_mut().get(&id) {
            Some(Some(target)) => node.progress == Some(*target),
            Some(None) => node.progress.is_some(),
            None => false,
        } && !remount
            && size_kept;
        // Otherwise `fill_track` ends the glide (a constant, so it cannot win).
        if let Some(value) = node.progress.filter(|_| !gliding) {
            self.fill_track(id, value)?;
        } else if node.progress.is_none()
            && prev.is_some_and(|n| n.progress.is_some())
            && self.geometry.contains_key(&id)
        {
            // Only a node that stopped being a fill goes full; a kept glide must not.
            self.fill_track(id, 1.)?;
        }
        // A new keyed node under a parent that stays enters; a revived one always
        // settles back (from its presented value) even without animation.
        if prev.is_none() && id < crate::POSITION {
            let moving = animate.filter(|m| !m.instant);
            let parent_stays = next[&id].parent.is_some_and(|p| old.contains_key(&p));
            if revived.contains(&id) || (moving.is_some() && parent_stays) {
                let (a, m) = match moving {
                    Some(m) => (node.enter.unwrap_or(crate::Appear::ENTER), m),
                    None => (crate::Appear::NONE, STILL),
                };
                self.transition(id, a, false, m)?;
            }
        }
        // Keep the increasing run of surviving siblings. Insert only new,
        // reparented or reordered layers below their next stable sibling.
        let mut order = 0;
        let mut pending = Vec::new();
        for child in &node.children {
            let key = child.id(pass.index);
            self.mount(child, pass, old, next, animate, revived)?;
            if !remount
                && let Some(before) = old.get(&key)
                && before.parent == Some(id)
                && before.order > order
            {
                order = before.order;
                for moved in pending.drain(..) {
                    attach(&v, &self.layers[&moved], Some(&self.layers[&key]))?;
                }
            } else {
                pending.push(key)
            }
        }
        for moved in pending {
            attach(&v, &self.layers[&moved], None)?;
        }
        Ok(())
    }
    /// Immediate pointer feedback on the compositor without relayout or disk I/O.
    /// Keep it 1:1 while dragging; it takes the fill back from any glide.
    pub fn fill_track(&self, id: usize, value: f32) -> Result<()> {
        if !(0.0..=1.0).contains(&value) {
            return Err(E_INVALIDARG.into());
        }
        let (geo, shape) = self.geometry.get(&id).ok_or(E_INVALIDARG)?;
        let size = shape.Size()?;
        let width = (size.X * value).round();
        if self.glides.borrow_mut().remove(&id).is_some() {
            // A running glide would win over a plain base value.
            crate::motion::constant(&geo.cast()?, windows::core::h!("Size.X"), width)?;
        }
        geo.SetSize(Vector2::new(width, size.Y))
    }
    /// Glide a `filled` track to `value` from where it is now: slider click, wheel
    /// notch or key step (120 ms `Curve::Out`). Call it before re-rendering the
    /// same `filled(value)`; a re-render with that value leaves the glide running.
    pub fn fill_track_to(
        &self,
        id: usize,
        value: f32,
        ms: f32,
        curve: crate::Curve,
        motion: crate::Motion,
    ) -> Result<()> {
        if !(0.0..=1.0).contains(&value) || !(0. ..=600_000.).contains(&ms) {
            return Err(E_INVALIDARG.into());
        }
        let (geo, shape) = self.geometry.get(&id).ok_or(E_INVALIDARG)?;
        let width = (shape.Size()?.X * value).round();
        self.glides.borrow_mut().insert(id, Some(value));
        crate::effects::glide(
            &geo.cast()?,
            windows::core::h!("Size.X"),
            width,
            ms,
            curve,
            motion,
        )
    }
    /// A playing seek bar: from its presented width it catches up with `at` in
    /// 200 ms, then runs linearly at `per_second` (1 / track length) until the end,
    /// all on the compositor. Call it on every position sample; `per_second` 0 when
    /// paused. Re-renders keep the glide; `fill_track` (a drag) takes it back.
    pub fn fill_seek(
        &self,
        id: usize,
        at: f32,
        per_second: f32,
        motion: crate::Motion,
    ) -> Result<()> {
        use windows::core::h;
        if !(0.0..=1.0).contains(&at) || !per_second.is_finite() || per_second < 0. {
            return Err(E_INVALIDARG.into());
        }
        let (geo, shape) = self.geometry.get(&id).ok_or(E_INVALIDARG)?;
        let w = shape.Size()?.X;
        self.glides.borrow_mut().insert(id, None);
        let geo: CompositionObject = geo.cast()?;
        if motion.instant {
            return crate::motion::constant(&geo, h!("Size.X"), (w * at).round());
        }
        const LEAD: f32 = 0.2;
        let c = &self.ui.c;
        let a = c.CreateScalarKeyFrameAnimation()?;
        let first = (at + per_second * LEAD).min(1.);
        let catch_up = crate::Curve::Out.easing(c)?;
        let seconds = if per_second <= 0. || first >= 1. {
            a.InsertKeyFrameWithEasingFunction(1., w * first, &catch_up)?;
            LEAD
        } else {
            // shortcut: capped at 24 h; a longer stream simply stops gliding there.
            let total = (LEAD + (1. - first) / per_second).min(86_400.);
            a.InsertKeyFrameWithEasingFunction(LEAD / total, w * first, &catch_up)?;
            a.InsertKeyFrameWithEasingFunction(1., w, &c.CreateLinearEasingFunction()?)?;
            total
        };
        a.SetDuration(windows::Foundation::TimeSpan {
            Duration: (seconds as f64 * 1e7) as i64,
        })?;
        geo.StartAnimation(h!("Size.X"), &a)
    }
    /// Reflow the layer by translation and animate the rounded background and clip at a fixed radius.
    pub fn flip(
        &mut self,
        id: usize,
        (first, last): (crate::Bounds, crate::Bounds),
        motion: crate::Motion,
    ) -> Result<()> {
        if first.size == last.size
            && let Some(t) = self.flips.get_mut(&id)
        {
            return t.flip(first, last, motion);
        }
        let layer = self.layers.get(&id).ok_or(E_INVALIDARG)?;
        if let std::collections::hash_map::Entry::Vacant(e) = self.flips.entry(id) {
            e.insert(crate::Transform::owned(layer)?);
        }
        let transform = self.flips.get_mut(&id).ok_or(E_FAIL)?;
        if first.size != last.size
            && let Some((geo, shape)) = self.geometry.get(&id)
        {
            let wide = Vector2::new(
                first.size[0].max(last.size[0]),
                first.size[1].max(last.size[1]),
            );
            shape.SetSize(wide)?;
            layer.SetClip(&self.ui.c.CreateGeometricClipWithGeometry(geo)?)?;
            transform.resize(geo, first.size, last.size, motion)?;
        }
        transform.flip(first, last, motion)
    }
    /// Press feedback on the `Press` spring: `down` scales the layer to `depth`
    /// (0.96 rows, 0.94 tiles, 0.85 toggles) about its centre and holds while the
    /// button is held; release springs back from the presented scale and velocity.
    pub fn press(
        &mut self,
        id: usize,
        down: bool,
        depth: f32,
        motion: crate::Motion,
    ) -> Result<()> {
        let layer = self.layer(id)?.clone();
        let size = layer.Size()?;
        layer.SetCenterPoint(Vector3::new(size.X / 2., size.Y / 2., 0.))?;
        // Share the layer's FLIP transform so one owner drives its scale.
        if let std::collections::hash_map::Entry::Vacant(e) = self.flips.entry(id) {
            e.insert(crate::Transform::owned(&layer)?);
        }
        let t = self.flips.get_mut(&id).ok_or(E_FAIL)?;
        let motion = crate::Motion {
            preset: crate::Preset::Press,
            ..motion
        };
        t.press(if down { depth } else { 1. }, motion)
    }
    /// What the input engine does for target `id` when the surface itself does not
    /// press it (see `Input`): icon buttons, chips and rows press, regions do not.
    pub fn feedback(&self, id: usize) -> crate::Feedback {
        use crate::{Feedback, Role};
        // A surface transform on the node or inside it: the surface animates it.
        fn owned(host: &Host, n: &Node, i: &mut usize) -> bool {
            let id = n.id(*i);
            *i += 1;
            host.layers
                .get(&id)
                .is_some_and(crate::motion::surface_owned)
                | n.children.iter().fold(false, |a, c| owned(host, c, i) | a)
        }
        let Some((node, at)) =
            locate(&self.tree, id, &mut 0).filter(|_| self.layers.contains_key(&id))
        else {
            return Feedback::None;
        };
        let ((w, h), root) = (node.size(), self.tree.size().0);
        let role = node.accessible.as_ref().map(|(_, r)| *r);
        let control = matches!(role, Some(Role::Button | Role::MenuItem | Role::CheckBox));
        // Window drags, content panes, sliders and full-width backdrops are regions, not buttons.
        let region = at == 0
            || node.progress.is_some()
            || matches!(role, Some(Role::Slider | Role::List))
            || w > 480
            || if control {
                h > 160
            } else {
                // A full-width filled strip is a menu or list row; a clear one is a drag band.
                h > 64 || (w * 10 >= root * 9 && !matches!(node.paint, Paint::Rect { .. }))
            };
        // Regions check only their own layer: a hover on a full-screen backdrop stays cheap.
        let own = |id| {
            self.layers
                .get(&id)
                .is_some_and(crate::motion::surface_owned)
        };
        if region {
            return if own(id) {
                Feedback::Own
            } else {
                Feedback::None
            };
        }
        if owned(self, node, &mut { at }) {
            return Feedback::Own;
        }
        Feedback::Engine(if w.max(h) <= 48 { 0.94 } else { 0.97 })
    }
    /// The resting colour of a plain filled target (no glass plate), for hover tints.
    pub(crate) fn fill(&self, id: usize) -> Option<u32> {
        match locate(&self.tree, id, &mut 0)?.0 {
            Node {
                paint: Paint::Rect { argb, .. },
                material: None,
                ..
            } if self.fills.contains_key(&id) => Some(*argb),
            _ => None,
        }
    }
    /// Swap one leaf's paint at the same size. A Text or Image leaf repaints only its
    /// own sprite (no relayout, no window resize, no tree clone): use it for a number
    /// that counts up or a changing label. Other paints fall back to `set_tree`.
    pub fn replace(&mut self, id: usize, node: Node) -> Result<()> {
        crate::motion::touch(false);
        fn find<'n>(n: &'n mut Node, id: usize, index: &mut usize) -> Option<&'n mut Node> {
            let key = n.id(*index);
            *index += 1;
            if key == id {
                return Some(n);
            }
            n.children.iter_mut().find_map(|c| find(c, id, index))
        }
        let image = |p: &Paint| matches!(p, Paint::Text { .. } | Paint::Image { .. });
        if image(&node.paint) && node.children.is_empty() {
            let leaf = find(&mut self.tree, id, &mut 0).ok_or(E_INVALIDARG)?;
            if leaf.children.is_empty() && leaf.size() == node.size() && image(&leaf.paint) {
                leaf.paint = node.paint.clone();
                leaf.inset = node.inset;
                let v = self.layer(id)?.clone();
                self.redraw(&v, &node)?;
                if let Some(label) = self.labels.get_mut(&id) {
                    *label = v.Children()?.First()?.Current()?;
                }
                return Ok(());
            }
        }
        fn replace_leaf(n: &mut Node, id: usize, index: &mut usize, new: &Node) -> bool {
            let key = n.id(*index);
            *index += 1;
            if id == key
                && n.children.is_empty()
                && new.children.is_empty()
                && n.size() == new.size()
            {
                n.paint = new.paint.clone();
                n.inset = new.inset;
                return true;
            }
            n.children
                .iter_mut()
                .any(|child| replace_leaf(child, id, index, new))
        }
        let mut next = self.tree.clone();
        if !replace_leaf(&mut next, id, &mut 0, &node) {
            return Err(E_INVALIDARG.into());
        }
        self.set_tree(next)?;
        Ok(())
    }
    fn redraw(&self, v: &ContainerVisual, node: &Node) -> Result<()> {
        let c = &self.ui.c;
        let sprite = c.CreateSpriteVisual()?;
        sprite.SetSize(v.Size()?)?;
        let brush = c.CreateSurfaceBrushWithSurface(&self.ui.raster(node, self.scale)?)?;
        sprite.SetBrush(&brush)?;
        v.Children()?.RemoveAll()?;
        v.Children()?.InsertAtTop(&sprite)
    }
    pub fn glow(&self, id: usize, value: f32, motion: crate::Motion) -> Result<()> {
        if !(0.0..=1.).contains(&value) {
            return Err(E_INVALIDARG.into());
        }
        if let Some(light) = self.lighting.get(&id) {
            light.glow(value, motion)?;
        }
        Ok(())
    }
    pub fn tint(&self, id: usize, color: u32, motion: crate::Motion) -> Result<()> {
        self.tint_for(id, color, motion.fade_duration(), crate::Curve::Out, motion)
    }
    /// Crossfade a fill to `color` over exactly `ms` (scaled by speed) on `curve`:
    /// hover 100 ms in / 200 ms out `Curve::Out`, plan "Liquid" 450 ms `Curve::Standard`.
    /// Reduce motion keeps the 150 ms crossfade.
    pub fn tint_to(
        &self,
        id: usize,
        color: u32,
        ms: f32,
        curve: crate::Curve,
        motion: crate::Motion,
    ) -> Result<()> {
        if !(0. ..=10_000.).contains(&ms) {
            return Err(E_INVALIDARG.into());
        }
        let d = if motion.fade {
            motion.fade_duration()
        } else {
            crate::effects::time(ms, motion)
        };
        self.tint_for(id, color, d, curve, motion)
    }
    fn tint_for(
        &self,
        id: usize,
        color: u32,
        d: windows::Foundation::TimeSpan,
        curve: crate::Curve,
        motion: crate::Motion,
    ) -> Result<()> {
        use windows::core::h;
        crate::motion::touch(false);
        let brush = self.fills.get(&id).ok_or(E_INVALIDARG)?;
        if motion.instant || d.Duration < 10_000 {
            brush.StopAnimation(h!("Color"))?;
            return brush.SetColor(rgba(color));
        }
        let a = self.ui.c.CreateColorKeyFrameAnimation()?;
        a.InsertKeyFrameWithEasingFunction(1., rgba(color), &curve.easing(&self.ui.c)?)?;
        a.SetDuration(d)?;
        brush.StartAnimation(h!("Color"), &a)
    }
    /// Pop a layer from `from` scale to 1 on a named spring (plan icon: 0.6 on
    /// `Preset::Bouncy`), retargeting from the presented scale if it is moving.
    pub fn pop(
        &mut self,
        id: usize,
        from: f32,
        preset: crate::Preset,
        motion: crate::Motion,
    ) -> Result<()> {
        let layer = self.layer(id)?.clone();
        let size = layer.Size()?;
        layer.SetCenterPoint(Vector3::new(size.X / 2., size.Y / 2., 0.))?;
        if let std::collections::hash_map::Entry::Vacant(e) = self.flips.entry(id) {
            e.insert(crate::Transform::owned(&layer)?);
        }
        let t = self.flips.get_mut(&id).ok_or(E_FAIL)?;
        t.pop(from, crate::Motion { preset, ..motion })
    }
    pub fn layer(&self, id: usize) -> Result<&ContainerVisual> {
        self.layers.get(&id).ok_or(E_INVALIDARG.into())
    }
    pub fn pixels(&self) -> Result<Vec<u8>> {
        if !self.hidden {
            return Err(E_INVALIDARG.into());
        }
        let v = extent(&self.tree, self.scale);
        let surface = self.ui.raster(&self.tree, self.scale)?;
        let copy = || {
            d2d_locked(&self.ui.d2d.borrow(), || {
                readback(
                    &self.ui.device.borrow(),
                    &surface.cast()?,
                    Size {
                        Width: v.X,
                        Height: v.Y,
                    },
                )
            })
        };
        let pixels = copy()?;
        if pixels != copy()? {
            return Err(E_FAIL.into());
        }
        Ok(pixels)
    }
    pub fn hwnd(&self) -> HWND {
        self.window.0
    }
    pub fn adapter(&self) -> Result<IDXGIAdapter3> {
        // SAFETY: the device retains its DXGI adapter for this synchronous query.
        unsafe { self.device().cast::<IDXGIDevice>()?.GetAdapter()?.cast() }
    }
    pub(crate) fn wait_limit(&self, timeout: std::time::Duration) -> std::time::Duration {
        let timeout = crate::liquid::sample::guard_wait(timeout);
        let left = self.ui.hourly.borrow().remaining(std::time::Instant::now());
        if self.hidden || left.is_zero() {
            timeout
        } else {
            timeout.min(left)
        }
    }
    fn observe_hour(&self) {
        if self.hidden {
            return;
        }
        let now = std::time::Instant::now();
        self.ui.hourly.borrow_mut().poll(now, || self.adapter());
    }
    /// Only the isolated proof compositor has synthetic backdrops.
    pub(crate) fn proof_root(&self) -> Result<&ContainerVisual> {
        if !self.hidden || !self.ui.materials.proof {
            return Err(E_INVALIDARG.into());
        }
        Ok(&self.root)
    }
    pub fn device(&self) -> ID3D11Device {
        self.ui.device.borrow().clone()
    }
    pub fn scale(&self) -> f32 {
        self.scale
    }
    pub fn animate_close(&self) {
        CLOSING.with_borrow_mut(|m| m.insert(self.hwnd().0 as usize, false));
    }
    pub(crate) fn take_close(&self) -> bool {
        CLOSING.with_borrow_mut(|m| {
            m.get_mut(&(self.hwnd().0 as usize))
                .is_some_and(std::mem::take)
        })
    }
    pub fn visible(&self) -> bool {
        // SAFETY: host retains its window.
        unsafe { IsWindowVisible(self.window.0).as_bool() }
    }
}
fn color(argb: u32) -> D2D1_COLOR_F {
    let [a, r, g, b] = argb.to_be_bytes().map(|c| c as f32 / 255.);
    D2D1_COLOR_F { r, g, b, a }
}
fn paint(
    dc: &ID2D1DeviceContext,
    node: &Node,
    x: f32,
    y: f32,
    scale: f32,
    parent_height: Option<u32>,
) -> Result<()> {
    let x = x + node.x as f32;
    let y = y + node.y as f32;
    let snap = |x: f32| (x * scale).round() / scale;
    let x = if parent_height.is_some() && node.ink_offsets.is_some() {
        snap(x) + node.ink_offset(scale) / scale
    } else {
        x
    };
    let y = if node.ink_offsets.is_some() {
        snap(y)
    } else {
        y
    };
    let top = snap(y);
    let bottom = if let Some(h) = parent_height
        && matches!(node.paint,Paint::Rect{radius,..} if radius>=node.height as f32*0.5)
        && node.y * 2 + node.height == h
    {
        let base = y - node.y as f32;
        snap(base + h as f32) - (top - snap(base))
    } else {
        snap(y + node.height as f32)
    };
    let rect = D2D_RECT_F {
        left: snap(x),
        top,
        right: snap(x + node.width as f32 * node.progress.unwrap_or(1.)),
        bottom,
    };
    // SAFETY: draw within the BeginDraw lifetime. Immutable validated nodes own image bytes.
    unsafe {
        match &node.paint {
            Paint::Empty => {}
            Paint::Rect {
                argb,
                radius,
                border,
            } => {
                let shape = D2D1_ROUNDED_RECT {
                    rect,
                    radiusX: *radius,
                    radiusY: *radius,
                };
                let brush = dc.CreateSolidColorBrush(&color(*argb), None)?;
                if (node.continuous || node.material.is_some_and(|m| m.squircle))
                    && *radius < (node.width.min(node.height) as f32) * 0.35
                {
                    let path = crate::liquid::contour(
                        &dc.GetFactory()?,
                        Vector2::new(rect.left, rect.top),
                        Vector2::new(rect.right - rect.left, rect.bottom - rect.top),
                        radius * 1.25,
                    )?;
                    dc.FillGeometry(&path, &brush, None);
                    if let Some(stroke) = border {
                        brush.SetColor(&color(*stroke));
                        let (mut dpi, mut y) = (0., 0.);
                        dc.GetDpi(&mut dpi, &mut y);
                        dc.DrawGeometry(&path, &brush, 96. / dpi.max(1.), None);
                    }
                } else {
                    dc.FillRoundedRectangle(&shape, &brush);
                    if let Some(stroke) = border {
                        brush.SetColor(&color(*stroke));
                        let (mut dpi, mut y) = (0., 0.);
                        dc.GetDpi(&mut dpi, &mut y);
                        let px = 96. / dpi.max(1.);
                        let mut stroke = shape;
                        stroke.rect.left += px * 0.5;
                        stroke.rect.top += px * 0.5;
                        stroke.rect.right -= px * 0.5;
                        stroke.rect.bottom -= px * 0.5;
                        dc.DrawRoundedRectangle(&stroke, &brush, px, None)
                    }
                }
            }
            Paint::Text { layout, argb } => {
                let brush = dc.CreateSolidColorBrush(&color(*argb), None)?;
                dc.DrawTextLayout(
                    Vector2::new(x + node.inset as f32, y),
                    layout,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                )
            }
            Paint::Image {
                width,
                height,
                bgra,
            } => {
                let props = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                    ..Default::default()
                };
                let bitmap = dc.CreateBitmap(
                    D2D_SIZE_U {
                        width: *width,
                        height: *height,
                    },
                    Some(bgra.as_ptr().cast()),
                    width * 4,
                    &props,
                )?;
                dc.DrawBitmap(
                    &bitmap,
                    Some(&rect),
                    1.,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    None,
                    None,
                );
            }
        }
    }
    let clipped = node.children.iter().any(|child| child.height > node.height);
    if clipped {
        // SAFETY: balanced below, including on a failed child draw.
        unsafe { dc.PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_ALIASED) };
    }
    let result = node
        .children
        .iter()
        .try_for_each(|child| paint(dc, child, x, y, scale, Some(node.height)));
    if clipped {
        // SAFETY: same context and exactly one matching clip.
        unsafe { dc.PopAxisAlignedClip() };
    }
    result
}
impl Host<'_> {
    /// Show only click-through previews, then hide even if the observer is interrupted.
    pub fn preview(&mut self) -> Result<()> {
        let hwnd = self.window.0;
        // SAFETY: pump only the owning thread. Refuse interactive or activatable styles.
        unsafe {
            let required = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & required.0 != required.0 {
                return Err(E_INVALIDARG.into());
            }
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            if !self.visible() {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            let start = std::time::Instant::now();
            let mut ok = true;
            while start.elapsed().as_millis() < 1700 {
                let mut msg = MSG::default();
                if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                    self.sync_dpi()?;
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(5))
                }
                if !self.visible() || GetForegroundWindow() == hwnd {
                    ok = false;
                    break;
                }
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            if !ok || self.visible() {
                return Err(E_FAIL.into());
            }
            Ok(())
        }
    }
}

#[test]
fn physical_edges_and_hit_regions() -> Result<()> {
    let parent = Node::leaf(160, 32, Paint::Empty)?;
    let mut pill = Node::leaf(
        51,
        26,
        Paint::Rect {
            argb: 0,
            radius: 13.,
            border: None,
        },
    )?;
    pill.x = 3;
    pill.y = 3;
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        let r = snapped(&pill, scale, [0, 0], Some(&parent));
        assert_eq!(r.origin[1] * 2. + r.size[1], 32. * scale);
        assert_eq!(r.origin[0] + r.size[0], (54. * scale).round());
        let end = (54. * scale).round() as i32;
        assert!(inside([3, 3, 54, 29], scale, end - 1, 10));
        assert!(!inside([3, 3, 54, 29], scale, end, 10));
    }
    Ok(())
}
#[test]
fn retained_layout() -> Result<()> {
    use crate::*;
    let ui = Ui::new()?;
    let test = ui.symbol('\u{e701}', 14., 0xffffffff)?;
    assert!(test.size().0 > 0);
    assert!(test.paint == ui.symbol('\u{e701}', 14., 0xffffffff)?.paint);
    assert!(ui.offscreen(&test, 0).is_err());
    let shape = Node::leaf(
        40,
        24,
        Paint::Rect {
            argb: 0x30ffffff,
            radius: 12.,
            border: Some(0x44ffffff),
        },
    )?
    .material(Default::default())
    .keyed(3)
    .transparent();
    let mut hidden = ui.host(Kind::Bar, &shape, 100, false)?;
    let counts = ui.counters();
    let mut hovered = shape.clone();
    hovered.material.as_mut().expect("material").active = true;
    hidden.set_tree(hovered)?;
    assert_eq!(ui.counters(), counts);
    hidden.set_tree(shape.clone())?;
    assert!(hidden.show_inactive().is_err());
    hidden.regions(&[(5, [1, 1, 24, 22])])?;
    assert_eq!(hidden.region_hit(2, 2), Some(Some(5)));
    assert_eq!(hidden.region_hit(26, 2), Some(None));
    assert!(hidden.regions(&[(9, [0, 0, 90, 90])]).is_err());
    assert!(hidden.regions(&[(9, [u32::MAX, 1, 2, 3])]).is_err());
    REGIONS
        .with_borrow(|map| assert_eq!(map[&(hidden.hwnd().0 as usize)].1, [(5, [1, 1, 25, 23])]));
    assert_eq!(hidden.pixels()?, ui.offscreen(&shape, 100)?);
    drop(hidden);
    let track = Node::leaf(
        100,
        20,
        Paint::Rect {
            argb: u32::MAX,
            radius: 10.,
            border: None,
        },
    )?
    .keyed(8)
    .filled(0.25)?;
    let host = ui.host(Kind::Bar, &track, 200, false)?;
    let width = || host.geometry[&8].0.Size().map(|v| v.X);
    assert_eq!(width()?, 50.);
    host.fill_track(8, 0.605)?;
    assert_eq!(width()?, 121.);
    assert!(host.fill_track(8, f32::NAN).is_err());
    drop(host);
    // A microphone status row shifts the following accessory into an old tile's key.
    let mut reuse = ui.host(
        Kind::Panel,
        &Node::leaf(198, 32, track.paint.clone())?.keyed(8),
        200,
        false,
    )?;
    let meter = Node::leaf(26, 4, track.paint.clone())?
        .keyed(8)
        .filled(0.78)?;
    reuse.animate_tree(
        meter,
        Motion::resolve(Preset::Default, "layout", |_| None, true, false, false),
    )?;
    assert_eq!(reuse.geometry[&8].1.Size()?, Vector2::new(52., 8.));
    reuse.fill_track(8, 0.78)?;
    assert_eq!(reuse.geometry[&8].0.Size()?, Vector2::new(41., 8.));
    drop(reuse);
    let item = |w| {
        Node::leaf(
            w,
            20,
            Paint::Rect {
                argb: u32::MAX,
                border: None,
                radius: 4.,
            },
        )
        .map(|n| n.keyed(12))
    };
    let row = |items| Node::group(Flow::Row, 0, 2, Align::Start, items).map(|n| n.keyed(10));
    let mut h = ui.host(Kind::Panel, &row(vec![item(40)?])?, 100, false)?;
    let mut many = vec![Node::leaf(2, 2, Paint::Empty)?; 14];
    many.push(item(40)?);
    let layer = h.layer(12)?.clone();
    h.set_tree(row(many.clone())?)?;
    let transient = h.layer(crate::POSITION | 12)?.clone();
    h.set_tree(row(many)?)?;
    assert_eq!(transient, *h.layer(crate::POSITION | 12)?);
    assert_eq!(layer, *h.layer(12)?);
    h.set_tree(row(vec![item(40)?])?)?;
    let brush = h.fills[&12].clone();
    let new = row(vec![Node::leaf(10, 20, Paint::Empty)?.keyed(11), item(50)?])?;
    let changes = h.set_tree(new.clone())?;
    assert_eq!(changes[&12].1.origin, [12., 0.]);
    h.flip(
        12,
        changes[&12],
        Motion::resolve(Preset::Default, "test", |_| None, true, false, false),
    )?;
    assert!(h.set_tree(row(vec![item(20)?, item(30)?])?).is_err());
    assert!(h.flips.contains_key(&12));
    h.set_tree(new.clone())?;
    assert!(h.flips.contains_key(&12));
    h.set_tree(row(vec![item(32)?])?)?;
    assert!(h.flips.is_empty());
    h.animate_tree(
        new.clone(),
        Motion::resolve(Preset::Default, "test", |_| None, true, false, false),
    )?;
    assert!(h.flips.contains_key(&12));
    assert_eq!(brush, h.fills[&12]);
    // A new DPI re-rasterises the corner mask (new paint), on the same layer.
    h.scale = 2.;
    h.set_tree(new)?;
    assert!(h.flips.is_empty());
    assert_eq!(layer, *h.layer(12)?);
    assert_eq!(layer.Size()?.X, 100.);
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let wide = h.window_extent()?;
    let narrow = row(vec![item(30)?])?;
    h.animate_tree(narrow.clone(), motion)?;
    assert_eq!(h.window_extent()?, wide);
    assert!(h.trim.is_some());
    h.animate_tree(narrow.clone(), motion)?;
    assert!(h.trim.is_some());
    h.animate_tree(row(vec![item(70)?])?, motion)?;
    assert!(h.trim.is_none());
    assert_eq!(h.window_extent()?[0], 140);
    h.animate_tree(
        narrow,
        Motion {
            fade: true,
            ..motion
        },
    )?;
    assert!(h.trim.is_none());
    assert_eq!(h.window_extent()?[0], 60);
    h.set_tree(row(vec![item(30)?])?)?;
    assert!(h.layer(11).is_err());
    let text = ui
        .label("Outgoing", 12., 400, 120, false, 0xffffffff)?
        .keyed(55);
    let frame = |expanded: bool| -> Result<Node> {
        Node::leaf(120, 32, Paint::Empty)?
            .keyed(54)
            .with_children(if expanded {
                vec![(0, 0, text.clone())]
            } else {
                vec![]
            })
    };
    let mut collapse = ui.host(Kind::Bar, &frame(true)?, 100, false)?;
    let m = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    collapse.animate_tree(frame(false)?, m)?;
    assert!(collapse.departing.contains_key(&55));
    assert_eq!(collapse.layer(54)?.Children()?.Count()?, 1);
    collapse.animate_tree(frame(true)?, m)?;
    assert!(collapse.departing.is_empty());
    assert_eq!(collapse.layer(54)?.Children()?.Count()?, 1);
    let before = h.generation;
    ui.simulate_replacement()?;
    h.sync_dpi()?;
    assert_eq!(h.generation, before + 1);
    h.sync_dpi()?;
    assert_eq!(h.generation, before + 1);
    let mut edit_host = ui.host(Kind::Panel, &diagnostics::panel(&ui)?, 100, false)?;
    let collection = edit_host.layer(1005)?.Children()?;
    let original = collection.Count()?;
    for _ in 0..4 {
        let mut edit = TextBox::new(&mut edit_host, "Sample", [16, 48, 368, 32])?;
        edit.begin_motion(1005)?;
        assert_eq!(collection.Count()?, original + 1);
        drop(edit);
        assert_eq!(collection.Count()?, original);
    }
    Ok(())
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = self
            .graphics
            .RemoveRenderingDeviceReplaced(self.token.get());
    }
}

thread_local! {static DEACTIVATED:std::cell::Cell<HWND>=const{std::cell::Cell::new(HWND(std::ptr::null_mut()))};static FRONTED:std::cell::Cell<HWND>=const{std::cell::Cell::new(HWND(std::ptr::null_mut()))};}

/// The front window as an app switch: a foreground event only counts when another
/// app's window really took the front. Explorer fires foreground events without
/// moving it (its taskbar XAML island after every switch) and our own menu taking
/// focus fires one too; both closed every bar menu the moment it opened.
#[derive(Default)]
pub struct Front(isize);
impl Front {
    pub fn switched(&mut self) -> bool {
        let mut pid = 0;
        // SAFETY: borrowed foreground handle, writable pid.
        let fg = unsafe {
            let fg = GetForegroundWindow();
            GetWindowThreadProcessId(fg, Some(&mut pid));
            fg
        };
        front_switched(&mut self.0, fg.0 as isize, pid, std::process::id())
    }
}
fn front_switched(last: &mut isize, fg: isize, pid: u32, me: u32) -> bool {
    let before = std::mem::replace(last, fg);
    pid != 0 && pid != me && fg != before
}
#[test]
fn only_a_real_app_switch_counts() {
    let mut last = 0;
    assert!(front_switched(&mut last, 10, 7, 1)); // first app
    assert!(!front_switched(&mut last, 10, 7, 1)); // Explorer's event, front unchanged
    assert!(!front_switched(&mut last, 20, 1, 1)); // our menu took focus
    assert!(front_switched(&mut last, 10, 7, 1)); // a click back in the app
    assert!(!front_switched(&mut last, 0, 0, 1)); // nobody has the front
}

/// A focus loan belongs to one menu. Never take focus back from a different app.
pub struct MenuFocus {
    menu: HWND,
    prior: HWND,
    thread: u32,
}
impl MenuFocus {
    pub fn lost(&self) -> bool {
        DEACTIVATED.get() == self.menu
    }
    pub fn active(&self) -> bool {
        // SAFETY: compare borrowed handles on this host's UI thread.
        unsafe {
            GetForegroundWindow() == self.menu
                && windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == self.menu
        }
    }
}
impl Drop for MenuFocus {
    fn drop(&mut self) {
        // Closed before its queued activation ran: it must not take focus any more.
        if ACTIVATING.get() == self.menu {
            ACTIVATING.set(HWND::default());
        }
        // SAFETY: preserve a newer foreground choice. Only restore a valid
        // window still belonging to the original UI thread.
        unsafe {
            if GetForegroundWindow() == self.menu
                && self.thread != 0
                && GetWindowThreadProcessId(self.prior, None) == self.thread
            {
                let _ = SetForegroundWindow(self.prior);
            }
        }
    }
}
impl Host<'_> {
    pub fn show_menu(&self) -> Result<MenuFocus> {
        use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
        let menu = self.hwnd();
        // SAFETY: only our own interactive tool window is eligible.
        unsafe {
            let flags = GetWindowLongW(menu, GWL_EXSTYLE) as u32;
            if self.hidden || flags & WS_EX_NOACTIVATE.0 != 0 || flags & WS_EX_TOOLWINDOW.0 == 0 {
                return Err(E_INVALIDARG.into());
            }
            if glass_sys::desktop::game_holds_screen() {
                // A refused open is a normal dismissal, not a shell error.
                DEACTIVATED.set(menu);
                return Ok(MenuFocus {
                    menu,
                    prior: HWND::default(),
                    thread: 0,
                });
            }
            if !self.visible() || self.parked.get() {
                self.prepare_lens();
            }
            self.unpark()?;
            let prior = GetForegroundWindow();
            let thread = GetWindowThreadProcessId(prior, None);
            DEACTIVATED.set(HWND::default());
            FRONTED.set(HWND::default());
            SetWindowPos(
                menu,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )?;
            // A window's first activation costs 6-18 ms on this thread (Windows' focus and
            // text-input setup), so it runs from the queue right after the compositor has
            // committed this open: the menu shows at once and takes focus a moment later.
            ACTIVATING.set(menu);
            if PostMessageW(Some(menu), ACTIVATE_LATER, WPARAM(0), LPARAM(0)).is_err() {
                ACTIVATING.set(HWND::default());
                take_front(menu);
                if GetForegroundWindow() == menu {
                    let _ = SetFocus(Some(menu));
                }
            }
            Ok(MenuFocus {
                menu,
                prior,
                thread,
            })
        }
    }
}

#[test]
fn reparented_unkeyed_text_survives() -> Result<()> {
    use crate::*;
    let ui = Ui::new()?;
    let m = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    // Same position id for the text; its old parent retires and a new one adopts it.
    let tree = |parent: usize, s: &str| -> Result<Node> {
        let text = ui.label(s, 10., 600, 200, false, 0xffffffff)?;
        let tag = Node::leaf(
            80,
            16,
            Paint::Rect {
                argb: 0x14000000,
                radius: 8.,
                border: None,
            },
        )?
        .with_children(vec![(6, 2, text)])?
        .keyed(parent);
        Node::leaf(200, 40, Paint::Empty)?
            .keyed(1)
            .with_children(vec![(10, 10, tag)])
    };
    let mut h = ui.host(Kind::Panel, &tree(10, "Coming soon")?, 100, false)?;
    h.animate_tree(tree(11, "Coming soon")?, m)?;
    h.animate_tree(tree(12, "Other")?, m)?;
    h.layer(crate::POSITION | 2)?.Offset()?;
    Ok(())
}

/// Three UI threads draw, read back, replace and drop on the one shared
/// device at once. Hidden offscreen surfaces only; no window is shown.
#[test]
#[ignore = "GPU: concurrent UI threads on the shared device"]
fn shared_device_concurrent_threads() {
    let workers: Vec<_> = (0..3u32)
        .map(|t| {
            std::thread::spawn(move || -> std::result::Result<u32, String> {
                let run = || -> Result<u32> {
                    let mut checks = 0;
                    // Thread 2 keeps one UI and forces device replacements;
                    // threads 0 and 1 join and leave the shared pair every cycle.
                    let long = if t == 2 { Some(Ui::new()?) } else { None };
                    for cycle in 0..50u32 {
                        let fresh = if long.is_none() {
                            Some(Ui::new()?)
                        } else {
                            None
                        };
                        let ui = long.as_ref().or(fresh.as_ref()).ok_or(E_FAIL)?;
                        for n in 0..4u32 {
                            let rgb = ((t * 70 + 40) << 16) | ((cycle * 5) << 8) | (n * 50 + 20);
                            let node = Node::leaf(
                                48,
                                32,
                                Paint::Rect {
                                    argb: 0xff00_0000 | rgb,
                                    radius: 0.,
                                    border: None,
                                },
                            )?;
                            let host = ui.host(Kind::Panel, &node, 100, false)?;
                            if t == 2 && cycle % 10 == 9 && n == 2 {
                                ui.simulate_replacement()?;
                            }
                            let px = ui.offscreen(&node, 100)?;
                            let i = (16 * 48 + 24) * 4;
                            let got = u32::from_le_bytes([px[i], px[i + 1], px[i + 2], 0]);
                            if got != rgb {
                                return Err(E_FAIL.into());
                            }
                            checks += 1;
                            drop(host);
                        }
                        ui.trim_idle();
                    }
                    Ok(checks)
                };
                run().map_err(|e| format!("thread {t}: {e}"))
            })
        })
        .collect();
    for w in workers {
        assert_eq!(w.join().expect("thread"), Ok(200));
    }
    assert!(
        SHARED.lock().expect("lock").is_none(),
        "device released after the last UI"
    );
}

/// Reserved room, one-step move + trim, and fixed-width labels that `replace` in place.
#[test]
fn shared_text_layout_keeps_independent_ink() -> Result<()> {
    let ui = Ui::new_proof()?;
    let label = |ink| ui.label("Repeat all", 13., 500, 120, false, ink);
    let dark = label(0xff101010)?;
    for shade in 0..=255 {
        let n = label(0xff000000 | (shade * 0x010101))?;
        assert_eq!(n.size(), dark.size());
    }
    let light = label(0xffffffff)?;
    assert_eq!(ui.labels.borrow().len(), 1);
    assert!(size_of::<LabelLayout>() < size_of::<Node>());
    assert_ne!(ui.offscreen(&dark, 200)?, ui.offscreen(&light, 200)?);
    // Geometry and typography must still get their own layout.
    ui.label("Repeat all", 13., 500, 48, false, 0xffffffff)?;
    ui.label("Repeat all", 13., 600, 120, false, 0xffffffff)?;
    assert_eq!(ui.labels.borrow().len(), 3);
    Ok(())
}

#[test]
fn unmounted_trim_releases_layouts_and_can_redraw() -> Result<()> {
    let ui = Ui::new_proof()?;
    let render = || {
        let node = ui.label("Search", 14., 500, 120, false, 0xff102030)?;
        ui.offscreen(&node, 200)
    };
    let pixels = render()?;
    ui.trim_idle();
    assert!(!ui.labels.borrow().is_empty());
    assert!(!ui.formats.borrow().is_empty());
    let live = ui.label("Search", 14., 500, 120, false, 0xff102030)?;
    ui.trim_closed_panel();
    assert!(ui.labels.borrow().is_empty() && ui.formats.borrow().is_empty());
    assert_eq!(ui.offscreen(&live, 200)?, pixels);
    assert_eq!(render()?, pixels);
    ui.trim_unmounted();
    assert!(ui.labels.borrow().is_empty());
    assert!(ui.formats.borrow().is_empty());
    assert_eq!(render()?, pixels);
    Ok(())
}

#[test]
fn reserve_move_and_fixed_labels() -> Result<()> {
    use crate::{Align, Kind};
    let ui = Ui::new_proof()?;
    let page = |h: u32| -> Result<Node> {
        Node::leaf(100, h, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(0, 0, Node::leaf(100, h, Paint::Empty)?.keyed(2))])
    };
    let mut host = ui.host(Kind::Popup, &page(50)?, 100, false)?;
    let m = crate::Motion {
        preset: crate::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    host.reserve([100, 200])?;
    assert_eq!(host.window_extent()?, [100, 200]);
    // A page change inside the room never resizes the window, nor defers a trim.
    host.animate_tree(page(80)?, m)?;
    host.animate_tree(page(40)?, m)?;
    assert!(host.trim.is_none());
    assert_eq!(host.window_extent()?, [100, 200]);
    host.set_tree(page(250)?)?;
    assert_eq!(host.window_extent()?, [100, 250]);
    host.reserve([0, 0])?;
    host.set_tree_at(page(60)?, [300, 400])?;
    let mut r = RECT::default();
    // SAFETY: the test host owns its window and the output rectangle.
    unsafe { GetWindowRect(host.hwnd(), &mut r)? };
    assert_eq!(
        [r.left, r.top, r.right - r.left, r.bottom - r.top],
        [300, 400, 100, 60]
    );
    host.clip_root(false)?;
    assert!(host.root.Clip().is_err());
    host.clip_root(true)?;
    assert!(host.root.Clip().is_ok());
    // "9%" and "10%" share one width, so the swap repaints only the sprite.
    let label = |t: &str| {
        ui.label(t, 13., 600, 200, true, u32::MAX)?
            .fixed_width(40, Align::End)
            .map(|n| n.keyed(3))
    };
    let (nine, ten) = (label("9%")?, label("10%")?);
    assert!(nine.size() == ten.size() && nine.inset > ten.inset);
    assert!(
        ui.label("100000%", 13., 600, 200, true, u32::MAX)?
            .fixed_width(10, Align::Start)
            .is_err()
    );
    let tree = Node::leaf(100, 60, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![(10, 10, nine)])?;
    host.set_tree(tree)?;
    host.replace(3, ten)?;
    assert_eq!(host.tree.children()[0].inset, label("10%")?.inset);
    // Only the card takes clicks: a window region, so other processes get the rest.
    use windows::Win32::Graphics::Gdi::{GDI_REGION_TYPE, GetWindowRgnBox};
    let region = |h: &Host| {
        let mut b = RECT::default();
        // SAFETY: the test host owns its window and the output rectangle.
        let kind = unsafe { GetWindowRgnBox(h.hwnd(), &mut b) };
        (kind, [b.left, b.top, b.right, b.bottom])
    };
    host.hit_area(&[[10, 20, 30, 30], [10, 40, 50, 10]])?;
    assert_eq!(region(&host).1, [10, 20, 60, 50]);
    host.hit_area(&[])?;
    assert_eq!(region(&host).0, GDI_REGION_TYPE(0));
    Ok(())
}

/// A renamed accessible element ("Volume 45%" -> "50%") keeps its window and is renamed
/// in place, so the re-render stays cheap (it was 22 ms of window churn on ModePicker Home).
#[test]
fn accessible_rename_keeps_windows() -> Result<()> {
    use crate::{Kind, Role};
    let ui = Ui::new_proof()?;
    let tree = |v: u32| -> Result<Node> {
        let rows = (0..60u32)
            .map(|i| {
                let name = format!("Row {i} {}", if i == 5 { v } else { 0 });
                let row = Node::leaf(100, 10, Paint::Empty)?.keyed(10 + i as usize);
                Ok((0, i * 10, row.accessible(&name, Role::Button)))
            })
            .collect::<Result<Vec<_>>>()?;
        Node::leaf(100, 600, Paint::Empty)?
            .keyed(1)
            .with_children(rows)
    };
    let mut host = ui.host(Kind::Popup, &tree(45)?, 0, false)?;
    let windows = |h: &Host| -> Result<Vec<HWND>> {
        crate::edit::flush(h.hwnd())?;
        Ok(h.accessibility.borrow().iter().map(|e| e.0).collect())
    };
    let before = windows(&host)?;
    assert_eq!(before.len(), 60);
    let t0 = std::time::Instant::now();
    host.set_tree(tree(50)?)?;
    let took = t0.elapsed();
    assert_eq!(windows(&host)?, before);
    assert_eq!(host.accessibility.borrow()[5].name(), "Row 5 50");
    // A shorter page hides the surplus windows; going back shows the same ones again.
    let short = Node::leaf(100, 600, Paint::Empty)?
        .keyed(1)
        .with_children(vec![(
            0,
            0,
            Node::leaf(100, 10, Paint::Empty)?
                .keyed(10)
                .accessible("Only", Role::Button),
        )])?;
    host.set_tree(short)?;
    assert_eq!(windows(&host)?, before);
    host.set_tree(tree(45)?)?;
    assert_eq!(windows(&host)?, before);
    let budget = if cfg!(debug_assertions) { 20 } else { 2 };
    assert!(took < std::time::Duration::from_millis(budget), "{took:?}");
    Ok(())
}
/// The node with `id` and its preorder index (positional ids count every node).
fn locate<'n>(n: &'n Node, id: usize, i: &mut usize) -> Option<(&'n Node, usize)> {
    let at = *i;
    *i += 1;
    if n.id(at) == id {
        return Some((n, at));
    }
    n.children.iter().find_map(|c| locate(c, id, i))
}

// Exercise the production Host paths against a different PID. An in-process
// foreground window is deliberately exempt from game_holds_screen.
#[test]
#[ignore = "interactive desktop: temporary borderless foreground window"]
fn borderless_popup_focus() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use crate::*;
    use std::os::windows::process::CommandExt;
    use std::time::{Duration, Instant};
    const CHILD: &str = "GLASS_FOCUS_PROBE_CHILD";
    if std::env::var_os(CHILD).is_some() {
        // SAFETY: our own standard static control; process exit releases it
        // even if the parent test fails. No other HWND is modified.
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let w = GetSystemMetrics(SM_CXSCREEN);
            let h = GetSystemMetrics(SM_CYSCREEN);
            assert_eq!((w, h), (2880, 1800));
            let game = CreateWindowExW(
                WS_EX_APPWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                w,
                h,
                None,
                None,
                None,
                None,
            )?;
            let _ = SetForegroundWindow(game);
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(3) && IsWindow(Some(game)).as_bool() {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if IsWindow(Some(game)).as_bool() {
                DestroyWindow(game)?;
            }
        }
        return Ok(());
    }
    assert!(!glass_sys::desktop::game_holds_screen());
    let ui = Ui::new()?;
    let shape = ui.symbol('\u{e701}', 14., 0xffffffff)?;
    let mut hosts = Vec::new();
    for _ in 0..4 {
        hosts.push(ui.host(Kind::Bar, &shape, 0, false)?);
    }
    let menu = ui.host(Kind::Popup, &shape, 0, false)?;
    let mut child = std::process::Command::new(std::env::current_exe()?)
        .args(["borderless_popup_focus", "--ignored", "--test-threads=1"])
        .env(CHILD, "1")
        .creation_flags(0x08000000)
        .spawn()?;
    let check = (|| -> Result<()> {
        let start = Instant::now();
        let game = loop {
            let mut pid = 0;
            // SAFETY: query only the foreground window's process.
            let fg = unsafe {
                let fg = GetForegroundWindow();
                GetWindowThreadProcessId(fg, Some(&mut pid));
                fg
            };
            if pid == child.id() && glass_sys::desktop::game_holds_screen() {
                break fg;
            }
            assert!(
                start.elapsed() < Duration::from_secs(4),
                "borderless foreground unavailable"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        // SAFETY: foreground observation only.
        let front = || unsafe { GetForegroundWindow() };
        for (host, kind) in hosts.iter().zip(["banner", "charger", "card", "news"]) {
            host.show_inactive()?;
            assert!(!host.visible() && front() == game, "{kind}");
        }
        let focus = menu.show_menu()?;
        assert!(focus.lost() && !menu.visible() && front() == game);
        // An activation posted before the game took over must be cancelled too.
        ACTIVATING.set(menu.hwnd());
        // SAFETY: synchronous private message to our own test host.
        unsafe {
            SendMessageW(
                menu.hwnd(),
                ACTIVATE_LATER,
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            );
        }
        assert_eq!(front(), game);
        Ok(())
    })();
    assert!(child.wait()?.success());
    check?;
    Ok(())
}

#[test]
fn pulse_tint_reuses_one_template_and_respects_instant() -> Result<()> {
    let ui = Ui::new_proof()?;
    let c = &ui.c;
    let brush = c.CreateColorBrushWithColor(rgba(0xff000000))?;
    let mut pass = MountPass::default();
    let mut motion = crate::Motion::resolve(
        crate::Preset::Default,
        "layout",
        |_| None,
        false,
        false,
        false,
    );
    motion.instant = false;
    motion.fade = false;
    pass.tint(c, &brush, 0xff224466, 450, motion)?;
    let template = pass.tint.clone().ok_or(E_FAIL)?;
    for i in 1..224 {
        pass.tint(c, &brush, 0xff224466 + i, 450, motion)?;
        assert_eq!(pass.tint.as_ref(), Some(&template));
    }
    motion.fade = true;
    pass.tint(c, &brush, 0xff335577, 450, motion)?;
    assert_eq!(template.0.Duration()?, motion.fade_duration());
    motion.instant = true;
    pass.tint(c, &brush, 0xff123456, 450, motion)?;
    assert_eq!(brush.Color()?, rgba(0xff123456));
    assert!(pass.tint(c, &brush, 0xff000000, 10_001, motion).is_err());
    Ok(())
}
