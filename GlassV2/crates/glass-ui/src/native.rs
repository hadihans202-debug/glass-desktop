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
/// Which font a label is set in.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face {
    Words,
    Symbol,
    Mono,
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
    formats: RefCell<HashMap<(u32, i32, Face), IDWriteTextFormat>>,
    write: IDWriteFactory,
    pub(crate) graphics: CompositionGraphicsDevice,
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
    /// Where the parent of the nodes now mounting lies in the window, in px.
    origin: Vector2,
    /// The nodes now mounting sit in a material plate with nothing opaque between.
    under: bool,
    /// The plates (true) and opaque fills (false) painted so far beside or below them.
    covers: Vec<([f32; 4], bool)>,
    tint: Option<ColorKeyFrameAnimation>,
}
impl MountPass {
    /// Glass, not an opaque fill, is what lies right under `at`.
    fn on_glass(&self, at: Vector2) -> bool {
        self.covers
            .iter()
            .rev()
            .find(|([x, y, w, h], _)| (*x..x + w).contains(&at.X) && (*y..y + h).contains(&at.Y))
            .map_or(self.under, |(_, glass)| *glass)
    }
    /// An opaque fill of this window lies somewhere under `at`. Glass between does not uncover
    /// it: Windows' backdrop shows what is behind the whole window.
    fn on_solid(&self, at: Vector2) -> bool {
        self.covers.iter().any(|&([x, y, w, h], glass)| {
            !glass && (x..x + w).contains(&at.X) && (y..y + h).contains(&at.Y)
        })
    }
    fn tint(
        &mut self,
        c: &Compositor,
        brush: &CompositionColorBrush,
        [from, fill]: [u32; 2],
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
            self.tint = Some(colour_animation(c)?);
        }
        let a = self.tint.as_ref().ok_or(E_FAIL)?;
        colour_frames(c, a, from, fill, crate::Curve::Standard)?;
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
    pub(crate) labels: HashMap<usize, Visual>,
    /// The colour each fill was last tinted to (`tint_ends`).
    tinted: std::cell::RefCell<HashMap<usize, Tinted>>,
    /// Text layers baked with a halo: over a material plate, no opaque fill between.
    halos: std::collections::HashSet<usize>,
    pub(crate) departing: HashMap<usize, crate::effects::Exit>,
    // When each layer's transition (false) or arrival (true) lands, for retargeting.
    pub(crate) settling: RefCell<HashMap<(usize, bool), std::time::Instant>>,
    // How long each layer that arrived with the latest update waits for the old content.
    pub(crate) holds: HashMap<usize, f32>,
    // The opacity each layer was last sent to (`seed`, `ease`, `transition`); 1 when unsaid.
    pub(crate) rests: RefCell<HashMap<usize, f32>>,
    // Layers still in their entrance's delay, with its end: nobody has seen them yet.
    pub(crate) waits: RefCell<HashMap<usize, std::time::Instant>>,
    // The layer `leave` took out and the words in it that left first, to bring back.
    pub(crate) words: RefCell<(usize, Vec<usize>)>,
    // An app window lies behind (`backing`): the Dock reads the screen as a pop-up does.
    over: std::cell::Cell<bool>,
    // The live offset (px) of each scrolling content layer, while its `Scroll` exists.
    pub(crate) scrolls: RefCell<HashMap<usize, std::sync::Weak<std::sync::atomic::AtomicU32>>>,
    // Where the rows were last seen (all offsets summed), and since when they rest there unplaced.
    rows_seen: std::cell::Cell<(f32, Option<std::time::Instant>)>,
    // The root clip's rounded rectangle and the spring that follows a new panel size.
    clip_geo: RefCell<Option<CompositionRoundedRectangleGeometry>>,
    clip_flight: RefCell<Option<crate::Transform>>,
    // Last window size, margin and clip radius applied, so equal layouts skip SetWindowPos.
    window_key: std::cell::Cell<Option<(Vector2, i32, f32)>>,
    pub(crate) lighting: HashMap<usize, crate::liquid::Lighting>,
    fills: HashMap<usize, CompositionColorBrush>,
    flips: HashMap<usize, crate::Transform>,
    // `tilt` and `turn` state. Unlike `flips` it outlives repaints and DPI changes:
    // a lean must stay known for as long as its layer can still be drawn.
    pub(crate) leans: HashMap<usize, crate::Transform>,
    pub(crate) geometry: HashMap<usize, (CompositionRoundedRectangleGeometry, ContainerVisual)>,
    // Fills a glide owns: Some(target) from `fill_track_to`, None from `fill_seek`.
    glides: RefCell<HashMap<usize, Option<f32>>>,
    pub(crate) rings: RefCell<HashMap<usize, RingParts>>,
    pub(crate) clips: RefCell<HashMap<usize, InsetClip>>,
    // The mask picture `sweep` slides over a text leaf, and what it was drawn for.
    pub(crate) ramp: RefCell<Option<([u32; 3], u64, CompositionDrawingSurface)>>,
    // Smallest window content (DIP): page changes inside it never resize the window.
    reserve: [u32; 2],
    unclipped: bool,
    // Physical panel origin for the next window resize (`set_tree_at`).
    moving: std::cell::Cell<Option<[i32; 2]>>,
    root: ContainerVisual,
    backdrop: Option<ContainerVisual>,
    refresh_backdrop: bool,
    /// Every plate mounts again at the next layout (another theme or power source).
    remount: bool,
    /// A desktop widget (`desktop`): it lies on the wallpaper, whatever its surface.
    on_desktop: std::cell::Cell<bool>,
    accessible_margin: u16,
    theme: u64,
    pub(crate) generation: u64,
    margin: i32,
    margin_dip: u16,
    radius: f32,
    scale_before: f32,
    /// The last mount failed part-way (see `update_from`).
    broken: bool,
    scale: f32,
    hidden: bool,
    pub(crate) ui: &'a Ui,
}
// Only hosts with an exit transition opt in. Keep the HWND visible until its
// input loop consumes the close, including a synchronous Alt+F4 dispatch.
thread_local! {static CLOSING:std::cell::RefCell<HashMap<usize,bool>>=std::cell::RefCell::new(HashMap::new());}
impl Drop for Host<'_> {
    fn drop(&mut self) {
        glass_sys::calm::unboost();
        CLOSING.with_borrow_mut(|m| m.remove(&(self.hwnd().0 as usize)));
        crate::liquid::sample::mark_popup(self.hwnd(), false);
        if self.catches_empty() {
            CATCH.set(HWND::default());
        }
        if KEEPS_FRONT.get() == self.hwnd() {
            KEEPS_FRONT.set(HWND::default());
        }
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
        self.tinted.get_mut().clear();
        self.flips.clear();
        self.leans.clear();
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
        // Start the privacy check while the graphics device is built, on a thread that said it
        // draws a big panel. No pixel read happens until a guarded panel reveal.
        if crate::liquid::keeps_still(glass_sys::tint::drawing()) {
            crate::liquid::sample::warm();
        }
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
        self.text(text, size, weight, max, digits, argb, Face::Words)
    }
    /// `label` in the fixed-width font, for code and plain files. Not kept in the label
    /// cache: a scrolled file would push out the window's own words.
    pub fn mono(&self, text: &str, size: f32, max: u32, argb: u32) -> Result<Node> {
        self.text(text, size, 400, max, false, argb, Face::Mono)
    }
    pub fn symbol(&self, glyph: char, size: f32, argb: u32) -> Result<Node> {
        self.text(
            &glyph.to_string(),
            size,
            400,
            128,
            false,
            argb,
            Face::Symbol,
        )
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
        face: Face,
    ) -> Result<Node> {
        if !size.is_finite() || size <= 0. || max == 0 || max > 8192 || !(1..=999).contains(&weight)
        {
            return Err(E_INVALIDARG.into());
        }
        let symbol = face == Face::Symbol;
        // Small words one step heavier: thin strokes are the first to go over a busy picture.
        let weight = if !symbol && size < 15. && weight == 400 {
            500
        } else {
            weight
        };
        let mut formats = self.formats.borrow_mut();
        let key = (size.to_bits(), weight, face);
        let label = LabelKey {
            text: text.into(),
            size: key.0,
            weight,
            max,
            digits,
            symbol,
        };
        if face != Face::Mono
            && let Some(cached) = self.labels.borrow().get(&label)
        {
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
                } else if face == Face::Mono {
                    w!("Cascadia Mono")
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
                    } else if face == Face::Mono {
                        w!("Consolas")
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
            if face != Face::Mono && text.len() <= 512 {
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
        // A panel being built: not slowed down by Windows (nothing over a game).
        glass_sys::calm::boost();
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
            // An elevated process (ModePicker) would otherwise never hear a drag.
            let _ = ChangeWindowMessageFilterEx(
                window.0,
                glass_sys::tint::message(),
                MSGFLT_ALLOW,
                None,
            );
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
            tinted: Default::default(),
            halos: Default::default(),
            departing: HashMap::new(),
            settling: Default::default(),
            holds: HashMap::new(),
            rests: Default::default(),
            waits: Default::default(),
            words: Default::default(),
            over: Default::default(),
            scrolls: Default::default(),
            rows_seen: Default::default(),
            clip_geo: Default::default(),
            clip_flight: Default::default(),
            window_key: Default::default(),
            lighting: HashMap::new(),
            fills: HashMap::new(),
            flips: HashMap::new(),
            leans: HashMap::new(),
            geometry: HashMap::new(),
            glides: Default::default(),
            rings: Default::default(),
            clips: Default::default(),
            ramp: Default::default(),
            reserve: [0, 0],
            unclipped: false,
            moving: Default::default(),
            root: self.c.CreateContainerVisual()?,
            backdrop: None,
            refresh_backdrop: true,
            remount: false,
            on_desktop: Default::default(),
            accessible_margin: 0,
            theme: preferences_epoch(),
            generation: self.generation.get(),
            margin: 0,
            margin_dip: 0,
            radius: 12.,
            scale_before: 0.,
            broken: false,
            ui: self,
        };
        // An overlay (a tooltip, a toast) comes and goes too: unmarked, a menu that opened over
        // the Dock's name pill took it into its picture and read again once it had hidden.
        if glass_sys::tint::drawing() == Some(glass_sys::tint::Surface::Menus)
            || matches!(kind, Kind::Overlay)
        {
            crate::liquid::sample::mark_popup(host.hwnd(), true);
        }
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
    pub(crate) fn materials(&self) -> &crate::liquid::Materials {
        &self.materials
    }
    pub(crate) fn proof_materials(&self) -> bool {
        self.materials.proof
    }
    pub(crate) fn raster(&self, node: &Node, scale: f32) -> Result<CompositionDrawingSurface> {
        self.raster_halo(node, scale, None)
    }
    /// [`Self::raster`], with text ringed in `halo` (rgb) on a surface `halo_pad` larger.
    fn raster_halo(
        &self,
        node: &Node,
        scale: f32,
        halo: Option<u32>,
    ) -> Result<CompositionDrawingSurface> {
        let v = extent(node, scale);
        let pad = halo.map_or(0., |_| halo_pad(scale));
        let size = Size {
            Width: v.X + 2. * pad,
            Height: v.Y + 2. * pad,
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
                (offset.x as f32 + pad) / scale - node.x as f32,
                (offset.y as f32 + pad) / scale - node.y as f32,
                scale,
                None,
                halo,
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
/// The frosted root sheet: only a tree with no glass plate of its own wants it (under a
/// clear plate it is a white sheet behind the text), and never a `transparent` root.
fn sheet(tree: &Node) -> bool {
    fn glass(n: &Node) -> bool {
        n.material.is_some() || n.children.iter().any(glass)
    }
    !tree.transparent && !glass(tree)
}
/// The halo's colour for this ink, opposite in luminance (`None`: invisible ink).
fn halo_of(argb: u32) -> Option<u32> {
    let [a, r, g, b] = argb.to_be_bytes();
    let linear = |v: u8| {
        let v = f32::from(v) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let y = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    (a > 0).then_some(if y > 0.18 { 0 } else { 0xffffff })
}
fn same_material(a: Option<crate::Material>, b: Option<crate::Material>) -> bool {
    let style = |v: crate::Material| crate::Material { active: false, ..v };
    a.map(style) == b.map(style)
}
/// The corner of the circular clip a resizing node gets (`flip`). On a squircle it has to lie
/// outside the drawn outline, or it cuts the fill and bare backdrop shows beside the shadow: a
/// circle of 0.54 of the superellipse's radius does.
fn clip_radius(corner: u32, continuous: bool, circular: f32) -> f32 {
    if continuous {
        corner as f32 * 0.54
    } else {
        circular
    }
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
/// A colour fade that mixes red, green and blue. Windows' own choice goes round the hues: white
/// back to a dark blue showed pink, then purple.
pub(crate) fn colour_animation(c: &Compositor) -> Result<ColorKeyFrameAnimation> {
    let a = c.CreateColorKeyFrameAnimation()?;
    a.SetInterpolationColorSpace(CompositionColorSpace::Rgb)?;
    Ok(a)
}
/// `from` to `to` at `p` of the way, each end's colour weighted by its alpha, as the eye mixes two
/// fills. Windows mixes the straight channels: an opaque white fading to a faint ink went through
/// a grey darker than either (row icons at the end of a hover).
fn mix(from: u32, to: u32, p: f32) -> u32 {
    let (a, b) = (from.to_be_bytes(), to.to_be_bytes());
    let [x, y] = [f32::from(a[0]) * (1. - p), f32::from(b[0]) * p];
    let alpha = x + y;
    let channel = |i: usize| {
        let v = if alpha > 0. {
            (f32::from(a[i]) * x + f32::from(b[i]) * y) / alpha
        } else {
            f32::from(b[i])
        };
        v.round() as u8
    };
    u32::from_be_bytes([alpha.round() as u8, channel(1), channel(2), channel(3)])
}
#[test]
fn a_fade_weighs_each_colour_by_its_alpha() {
    // A white disc fading to a faint ink: white all the way, only thinner.
    let half = mix(0xffff_ffff, 0x1c0e_1a32, 0.5).to_be_bytes();
    assert_eq!(half[0], 142);
    assert!(half[1] > 220, "{half:?}");
    assert_eq!(
        (mix(0x80ff_0000, 0, 0.), mix(0x80ff_0000, 0x00ff_0000, 1.)),
        (0x80ff_0000, 0x00ff_0000)
    );
}
/// A fill's last fade, so the next one starts from what is on screen.
#[derive(Clone, Copy)]
pub(crate) struct Tinted {
    from: u32,
    to: u32,
    at: std::time::Instant,
    ms: f32,
    curve: crate::Curve,
}
impl Tinted {
    fn new(from: u32, to: u32, d: windows::Foundation::TimeSpan, curve: crate::Curve) -> Self {
        Self {
            from,
            to,
            at: std::time::Instant::now(),
            ms: d.Duration as f32 / 10_000.,
            curve,
        }
    }
    fn now(&self) -> u32 {
        let t = self.at.elapsed().as_secs_f32() * 1000. / self.ms.max(1.);
        mix(self.from, self.to, self.curve.at(t))
    }
}
/// Key `a` from `from` to `to` along `curve`, mixed by `mix`. The curve is in the keys, so the
/// frames between run straight.
pub(crate) fn colour_frames(
    c: &Compositor,
    a: &ColorKeyFrameAnimation,
    from: u32,
    to: u32,
    curve: crate::Curve,
) -> Result<()> {
    let straight = c.CreateLinearEasingFunction()?;
    // Close keys: between two of them Windows mixes straight again, over too short a step to see.
    for i in 0..=32 {
        let t = i as f32 / 32.;
        let colour = rgba(mix(from, to, curve.at(t)));
        a.InsertKeyFrameWithEasingFunction(t, colour, &straight)?;
    }
    Ok(())
}
/// A fade between colours runs over their straight channels, so a clear end that is black (or
/// any other colour) flashes it half way: hovers showed dark grey, then white. A clear end
/// therefore takes the other end's colour. Returns what to set on the brush first (only one
/// still resting as mounted, never a moving one) and where the fade goes.
pub(crate) fn tint_ends(from: u32, painted: bool, to: u32) -> (Option<u32>, u32) {
    if to >> 24 == 0 {
        (None, from & 0x00ff_ffff)
    } else {
        (
            (!painted && from >> 24 == 0).then_some(to & 0x00ff_ffff),
            to,
        )
    }
}
#[test]
fn a_fade_to_or_from_clear_keeps_one_colour() {
    assert_eq!(
        tint_ends(0, false, 0x80ff_ffff),
        (Some(0x00ff_ffff), 0x80ff_ffff)
    );
    assert_eq!(tint_ends(0x80ff_ffff, true, 0), (None, 0x00ff_ffff));
    // Hovered again while fading out: nothing is set, the fade turns round where it is.
    assert_eq!(
        tint_ends(0x00ff_ffff, true, 0x80ff_ffff),
        (None, 0x80ff_ffff)
    );
    assert_eq!(
        tint_ends(0x4010_2030, false, 0x80ff_ffff),
        (None, 0x80ff_ffff)
    );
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
/// Moves when the Windows theme or power state does, or one of the two appearance switches.
pub fn preferences_epoch() -> u64 {
    THEME.get() + (u64::from(glass_sys::tint::switches()) << 32)
}
/// A material plate's brush: the colour at full alpha, its strength is the sprite's opacity
/// (`liquid::Tune`); with "Reduce transparency" nearly opaque (V1: 245/255).
fn plate_fill(argb: u32) -> u32 {
    let a = argb >> 24;
    let a = if a == 0 {
        0
    } else if glass_sys::tint::solid() {
        a.max(245)
    } else {
        255
    };
    (argb & 0xffffff) | (a << 24)
}
/// The Dock pumps its own window messages before pacing each active frame.
pub fn display_generation() -> u64 {
    DISPLAY_GENERATION.get()
}
/// The front window is one of Glass's own (any process).
fn glass_front(hwnd: HWND) -> bool {
    let mut name = [0; 16];
    // SAFETY: reads the class of a borrowed handle into a stack buffer.
    let n = unsafe { GetClassNameW(hwnd, &mut name) };
    String::from_utf16_lossy(&name[..n.max(0) as usize]) == "GlassV2.Host"
}
/// An empty spot normally passes the click on. The bar keeps it while a Glass menu is in
/// front (`catch_empty`), so that the click can close the menu.
fn keeps_empty(hwnd: HWND, catcher: HWND, glass_in_front: bool) -> bool {
    hwnd == catcher && glass_in_front
}
/// The press that took a menu's focus landed on the window that opens it.
fn pressed_on_opener(down: bool, under: HWND, catcher: HWND) -> bool {
    down && !catcher.is_invalid() && under == catcher
}
/// The buttons and the window under the pointer, as they are now.
fn click_on_opener() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    let mut at = POINT::default();
    // SAFETY: reads the buttons, the pointer and a borrowed window handle.
    unsafe {
        let down =
            GetAsyncKeyState(VK_LBUTTON.0.into()) < 0 || GetAsyncKeyState(VK_RBUTTON.0.into()) < 0;
        down && GetCursorPos(&mut at).is_ok()
            && pressed_on_opener(down, WindowFromPoint(at), CATCH.get())
    }
}
/// How long a sliding layer takes to get out of the way, in ms at speed 1 (`effects::time`
/// scales the delay it becomes).
fn travel(m: crate::Motion) -> f32 {
    if m.fade {
        0.
    } else {
        m.preset.params().0 * 450.
    }
}
thread_local! {static CATCH:std::cell::Cell<HWND>=const{std::cell::Cell::new(HWND(std::ptr::null_mut()))};}
thread_local! {static KEEPS_FRONT:std::cell::Cell<HWND>=const{std::cell::Cell::new(HWND(std::ptr::null_mut()))};}
/// Marks our own "you are inactive" (`dismiss`): meant, whatever the buttons say.
const DISMISSED: isize = 1;
fn dismiss(hwnd: HWND) {
    if glass_front(hwnd) {
        // "You are inactive": its `MenuFocus::lost` turns true and it closes itself.
        // SAFETY: a posted message with no pointers, to a window of our own class.
        let _ = unsafe {
            PostMessageW(
                Some(hwnd),
                WM_ACTIVATE,
                WPARAM(WA_INACTIVE as usize),
                LPARAM(DISMISSED),
            )
        };
    }
}
/// Close the Glass menu or panel in front, of any process, as a click elsewhere would.
pub fn dismiss_front_menu() {
    // SAFETY: reads a borrowed foreground handle.
    dismiss(unsafe { GetForegroundWindow() });
}
thread_local! {static DISPLAY_GENERATION:std::cell::Cell<u64>=const{std::cell::Cell::new(0)};}
thread_local! {static THEME:std::cell::Cell<u64>=const{std::cell::Cell::new(0)};}
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: called synchronously by Windows on the window thread. Use only the numeric DPI.
    unsafe {
        // Registered messages start at 0xC000: a failed registration (0) never matches.
        if msg >= 0xc000 && msg == glass_sys::tint::message() {
            // A slider dragged in another Glass process: only a clamped look value.
            glass_sys::tint::set_liquid(w.0.min(100) as u8);
            return LRESULT(0);
        }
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
                if target(hwnd, x, y) == Some(None)
                    && !keeps_empty(hwnd, CATCH.get(), glass_front(GetForegroundWindow()))
                {
                    return LRESULT(HTTRANSPARENT as isize);
                }
                return LRESULT(HTCLIENT as isize);
            }
        }
        // The click is still delivered; only the front stays where it is (`keep_front`).
        if msg == WM_MOUSEACTIVATE && KEEPS_FRONT.get() == hwnd {
            return LRESULT(MA_NOACTIVATE as isize);
        }
        if msg == WM_ACTIVATE {
            if w.0 & 0xffff != WA_INACTIVE as usize {
                if GetForegroundWindow() == hwnd {
                    FRONTED.set(hwnd)
                }
            } else if FRONTED.get() == hwnd {
                // A press on the window that opens this menu: that window closes or
                // swaps it, so the menu keeps the front instead of closing and then
                // opening again on the release.
                if l.0 != DISMISSED && click_on_opener() {
                    ACTIVATING.set(hwnd);
                    let _ = PostMessageW(Some(hwnd), ACTIVATE_LATER, WPARAM(0), LPARAM(0));
                    return DefWindowProcW(hwnd, msg, w, l);
                }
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
            // The bar and the Dock (no-activate, clickable) are never closed: a stray WM_CLOSE
            // from another program hid them with nothing to show them again.
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if ex & WS_EX_NOACTIVATE.0 == 0 || ex & WS_EX_TRANSPARENT.0 != 0 {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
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
#[cfg(test)]
thread_local!(static FAIL_MOUNT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) });
#[cfg(test)]
thread_local!(static FORCE_GAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
thread_local!(static OVER_GAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
/// Lets this UI thread's windows show over a game, or closes that gate again. Two callers:
/// Force Quit opened by the owner's own shortcut (in its own process), and the bar while the
/// Windows key shows it. Nothing else may use it.
pub fn allow_over_game(on: bool) {
    OVER_GAME.set(on);
}
thread_local!(static INSIST: std::cell::Cell<HWND> = const { std::cell::Cell::new(HWND(std::ptr::null_mut())) });
/// The third try of `take_front`, only for a window that asked (`insist_front`), only while it
/// is not in front and no game is about.
fn may_nudge(in_front: bool, over_game: bool, game: bool) -> bool {
    !in_front && !over_game && !game
}
/// The shared game gate of every show path. Tests force it on their own thread.
fn game_holds_screen() -> bool {
    if OVER_GAME.get() {
        return false;
    }
    #[cfg(test)]
    if FORCE_GAME.get() {
        return true;
    }
    glass_sys::desktop::game_holds_screen()
}
/// A menu opened by a click on the no-activate bar. A shell started by Task Scheduler has
/// no foreground right of its own (a terminal-started preview inherits its terminal's),
/// so Windows refuses a plain SetForegroundWindow: then borrow the front app's input
/// queue for the switch, as V1's activatable bar effectively did.
fn take_front(menu: HWND) {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    // A queued activation can outlive the click that requested it.
    if game_holds_screen() {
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
            && !game_holds_screen()
            // Joining a frozen app's input queue would freeze this window with it.
            && answers(GetForegroundWindow())
            && may_join(glass_sys::desktop::over_game(), glass_sys::desktop::start_front())
            && AttachThreadInput(me, front, true).as_bool()
        {
            let _ = BringWindowToTop(menu);
            let _ = SetForegroundWindow(menu);
            let _ = AttachThreadInput(me, front, false);
        }
        if INSIST.get() == menu
            && may_nudge(
                GetForegroundWindow() == menu,
                OVER_GAME.get(),
                game_holds_screen(),
            )
        {
            nudge(menu);
        }
        if GetForegroundWindow() == menu {
            FRONTED.set(menu)
        }
    }
}
/// Windows gives the foreground to the process that sent the last input: one mouse event that
/// neither moves nor clicks, then one more try.
fn nudge(menu: HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, SendInput};
    // A test never sends input to the desktop, nor writes a log.
    if cfg!(test) {
        return;
    }
    let still = INPUT {
        r#type: INPUT_MOUSE,
        ..Default::default()
    };
    // SAFETY: one zeroed mouse input of the right size; `menu` is this thread's own window.
    unsafe {
        SendInput(&[still], size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(menu);
        if GetForegroundWindow() == menu {
            return;
        }
    }
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("v2-errors.txt")
    {
        // The program's name only, never a window title.
        let _ = writeln!(
            file,
            "{} no keyboard: {} holds the front",
            glass_sys::error_log::stamp(),
            glass_sys::mission::front_exe().unwrap_or_default()
        );
    }
}
/// The Menus animation settings, read now (a menu is opening).
fn menu_motion() -> crate::Motion {
    let text = glass_sys::settings_text();
    crate::Motion::current(crate::Preset::Snappy, "menus", |key| {
        crate::input::setting(&text, key)
    })
}
/// While the bar shows over a game, the only input queue a menu may borrow is Start's or
/// Search's, never the game's.
fn may_join(over_game: bool, start_front: bool) -> bool {
    !over_game || start_front
}
/// A round trip through the window's thread. IsHungAppWindow alone misses a freeze of less
/// than 5 seconds.
fn answers(window: HWND) -> bool {
    // SAFETY: a borrowed handle; WM_NULL carries nothing and does nothing.
    unsafe {
        SendMessageTimeoutW(
            window,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            200,
            None,
        )
        .0 != 0
    }
}
#[test]
fn a_window_that_just_froze_does_not_answer() {
    use std::sync::mpsc::channel;
    let (made, window) = channel();
    let (release, frozen) = channel::<()>();
    let thread = std::thread::spawn(move || {
        // SAFETY: a never-shown window of this thread, which then stops pumping.
        unsafe {
            let w = CreateWindowExW(
                Default::default(),
                windows::core::w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .expect("window");
            made.send(w.0 as usize).expect("send");
            let _ = frozen.recv();
            let _ = DestroyWindow(w);
        }
    });
    let w = HWND(window.recv().expect("window") as _);
    let answered = answers(w);
    release.send(()).expect("release");
    thread.join().expect("thread");
    // Windows calls a window hung only after 5 seconds of silence.
    assert!(!answered);
}
const ACTIVATE_LATER: u32 = WM_APP + 0x47;
// Scrolled rows are placed for screen readers once still this long.
const ROWS_REST: std::time::Duration = std::time::Duration::from_millis(150);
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

/// `hwnd` stands over the desktop with nothing in between but what `passes`. `above`: the
/// windows over the desktop, nearest first.
fn seated(
    mut above: impl Iterator<Item = HWND>,
    hwnd: HWND,
    passes: impl Fn(HWND) -> bool,
) -> bool {
    above.find(|&h| h == hwnd || !passes(h)) == Some(hwnd)
}
#[test]
fn a_seated_widget_is_left_where_it_is() {
    let [first, second, app] = [1, 2, 3].map(|n| HWND(std::ptr::without_provenance_mut(n)));
    let ours = |h| h != app;
    // The one above a sibling: not restacked, so the two never swap on each look.
    assert!(seated([first, second, app].into_iter(), second, ours));
    assert!(seated([first, second].into_iter(), first, ours));
    assert!(
        !seated([first, app, second].into_iter(), second, ours),
        "an app under it"
    );
    assert!(
        !seated([first].into_iter(), second, ours),
        "not there at all"
    );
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
    /// Opt in (the bar): take presses on empty space. They arrive as
    /// `Event::Press(usize::MAX)` with no capture and no `Activate`.
    /// One host per thread; call it again on a rebuilt host.
    pub fn catch_empty(&self) {
        CATCH.set(self.hwnd());
    }
    pub(crate) fn catches_empty(&self) -> bool {
        CATCH.get() == self.hwnd()
    }
    /// A no-activate card of a window that holds the front: a click on it must not take the
    /// front from that window (inside one thread `WS_EX_NOACTIVATE` does not stop that).
    /// One card per thread.
    pub fn keep_front(&self) {
        KEEPS_FRONT.set(self.hwnd());
    }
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
    pub fn capture_excluded(&self) -> Result<bool> {
        let mut affinity = 0;
        // SAFETY: query our own visible host and a stack-owned integer.
        unsafe {
            GetWindowDisplayAffinity(self.hwnd(), &mut affinity)?;
        }
        Ok(affinity == WDA_EXCLUDEFROMCAPTURE.0)
    }
    /// Marks a host that is on its way out, so what opens over it cuts its glass from what
    /// lies behind both; `false` once it is parked.
    ///
    /// Also for an overlay that is not a pop-up (a full-screen dimming sheet): every overlay
    /// carries the mark from the start, so take it off with `false` right after making one.
    pub fn out_of_reads(&self, on: bool) {
        crate::liquid::sample::mark_popup(self.hwnd(), on);
    }
    /// The picture in the keyed box `id`, `size` pixels, redrawn in place by
    /// [`crate::LiveImage::draw`]. It fills the box. Ask again after a new tree remounts the
    /// box or the graphics device is replaced.
    pub fn live_image(&self, id: usize, size: [u32; 2]) -> Result<crate::LiveImage> {
        let [w, h] = size;
        if !(2..=4096).contains(&w) || !(2..=4096).contains(&h) {
            return Err(E_INVALIDARG.into());
        }
        let layer = self.layer(id)?;
        let surface = self.ui.graphics.CreateDrawingSurface(
            Size {
                Width: w as f32,
                Height: h as f32,
            },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        let brush = self.ui.c.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::Fill)?;
        let sprite = self.ui.c.CreateSpriteVisual()?;
        sprite.SetRelativeSizeAdjustment(Vector2::new(1., 1.))?;
        sprite.SetBrush(&brush)?;
        layer.Children()?.RemoveAll()?;
        layer.Children()?.InsertAtTop(&sprite)?;
        Ok(crate::LiveImage::new(surface, [w as i32, h as i32]))
    }
    /// Stand directly over another app's window, never over everything (rain on a window):
    /// out of the topmost group, without focus, at `origin` (where the content's top left
    /// goes, physical px). This also shows the host; never `show` it. Over a game it stays
    /// hidden. Call it again when the windows are restacked.
    pub fn above(&self, target: HWND, origin: [i32; 2]) -> Result<()> {
        if self.hidden {
            return Err(E_INVALIDARG.into());
        }
        if game_holds_screen() {
            return Ok(());
        }
        self.unpark()?;
        self.stack_over(target, origin, SWP_SHOWWINDOW)
    }
    /// The placing of `above`; tests pass no show flag, so nothing appears.
    fn stack_over(&self, target: HWND, origin: [i32; 2], show: SET_WINDOW_POS_FLAGS) -> Result<()> {
        let hwnd = self.hwnd();
        // SAFETY: only our own no-activate tool window is moved; `target` is a Z anchor.
        unsafe {
            let flags = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if flags & WS_EX_NOACTIVATE.0 == 0
                || flags & WS_EX_TOOLWINDOW.0 == 0
                || target == hwnd
                || !IsWindow(Some(target)).as_bool()
            {
                return Err(E_INVALIDARG.into());
            }
            let [x, y] = origin.map(|v| v.saturating_sub(self.margin));
            let topmost = |w: HWND| GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
            let still = SWP_NOACTIVATE | SWP_NOSIZE;
            // Insert after the window just in front of the target. None, or a topmost one:
            // the target leads the ordinary windows, so leave the topmost group for its top.
            let front = GetWindow(target, GW_HWNDPREV).ok();
            match front {
                Some(front) if front == hwnd => {
                    SetWindowPos(hwnd, None, x, y, 0, 0, still | show | SWP_NOZORDER)
                }
                Some(front) if !topmost(front) => {
                    SetWindowPos(hwnd, Some(front), x, y, 0, 0, still | show)
                }
                _ => {
                    SetWindowPos(
                        hwnd,
                        Some(HWND_NOTOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    )?;
                    SetWindowPos(hwnd, Some(HWND_TOP), x, y, 0, 0, still | show)
                }
            }
        }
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
        if !self.on_desktop.replace(true) {
            crate::liquid::sample::mark_popup(self.hwnd(), false);
        }
        // SAFETY: only the owned host is modified. Explorer handles are Z-order anchors.
        unsafe {
            let hwnd = self.hwnd();
            if !self.desktop_host_alive() {
                return Ok(());
            }
            if self.hidden || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0 == 0 {
                return Err(E_INVALIDARG.into());
            }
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
            // In place already, above a sibling or not: moving it would only trade places with
            // the others, one reorder each on every look.
            let above = std::iter::successors(GetWindow(desktop, GW_HWNDPREV).ok(), |&h| {
                GetWindow(h, GW_HWNDPREV).ok()
            });
            let ours = |h: HWND| {
                !topmost(h)
                    && GetWindowThreadProcessId(h, None)
                        == windows::Win32::System::Threading::GetCurrentThreadId()
            };
            let anchor = if seated(above.take(512), hwnd, |h| {
                !IsWindowVisible(h).as_bool() || ours(h)
            }) {
                Some(hwnd)
            } else {
                anchor
            };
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
        // A parked window counts as visible, so uncloaking it skips show_inactive's gate.
        if on && game_holds_screen() {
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
            self.drop_lens();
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
        glass_sys::calm::unboost();
        self.drop_lens();
        self.words_back();
        if ACTIVATING.get() == self.hwnd() {
            ACTIVATING.set(HWND::default());
        }
        if self.hidden {
            return;
        }
        if !self.visible() {
            // A pre-warm that was never shown: show it once behind the cloak, so DWM sets
            // up the window now and the first open is an uncloak (Apps 18 ms -> ~5 ms).
            if self.parked.get() || game_holds_screen() {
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
    /// What lies behind changes (a drag): the pictures at the rims fade into live glass, or
    /// just go on a hidden host.
    pub fn clear_lens(&self) {
        if !crate::liquid::sample::on_screen(self.hwnd()) {
            return self.drop_lens();
        }
        for light in self.lighting.values() {
            light.fade_picture();
        }
    }
    /// The window is about to go: nothing of the screen stays behind on it.
    /// `layer` starts to fade out (`on`) or comes in: the plates inside it keep their pictures
    /// until it is gone, so the blur leaves with the words.
    pub(crate) fn leaving(&self, layer: &ContainerVisual, on: bool) {
        for light in self.lighting.values() {
            light.leaving(layer, on);
        }
    }
    pub(crate) fn drop_lens(&self) {
        for light in self.lighting.values() {
            light.clear_sample();
        }
    }
    /// Proof pictures only: this hidden host's big-panel plate takes its still sample from
    /// `wall` (packed BGRA of `size` pixels under the content), never from the screen. A live
    /// surface takes none, as on the desktop.
    pub fn proof_lens(&self, wall: &[u8], size: [u32; 2]) -> Result<()> {
        if !self.hidden || !self.ui.materials.proof {
            return Err(E_INVALIDARG.into());
        }
        crate::liquid::sample::proof_lens(
            self.ui,
            self.hwnd(),
            &self.tree,
            &self.lighting,
            self.scale,
            self.margin,
            (wall, size),
        )
    }
    /// Tests: `prepare_lens` without its hidden/proof gate (`capture` is faked there).
    #[cfg(test)]
    pub(crate) fn sample_now(&self) -> Result<()> {
        crate::liquid::sample::prepare(
            self.ui,
            self.hwnd(),
            &self.tree,
            &self.lighting,
            self.scale,
            self.margin,
            self.over.get(),
        )
    }
    /// Tests: what a theme or power change does to every plate.
    #[cfg(test)]
    pub(crate) fn remount_plates(&mut self) -> Result<()> {
        self.remount = true;
        self.set_tree(self.tree.clone()).map(drop)
    }
    pub fn prepare_lens(&self) {
        if self.hidden
            || self.on_desktop.get()
            || self.ui.materials.proof
            || !glass_sys::tint::lens_sample()
        {
            return;
        }
        let _ = crate::liquid::sample::prepare(
            self.ui,
            self.hwnd(),
            &self.tree,
            &self.lighting,
            self.scale,
            self.margin,
            self.over.get(),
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
            if game_holds_screen() {
                return Ok(());
            }
            glass_sys::calm::boost();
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
            )?;
        }
        self.settle_lens();
        Ok(())
    }
    /// A picture whose plate moved or changed size fades; on a hidden host it just goes.
    fn settle_lens(&self) {
        crate::liquid::sample::drop_moved(
            self.ui,
            self.hwnd(),
            &self.tree,
            &self.lighting,
            self.scale,
            self.margin,
        );
    }
    /// For a surface that is always up (menu bar, Dock, desktop widget): `clear` says that no
    /// app window lies behind it ([`crate::backing_step`]), so its rim bends the wallpaper there.
    /// Call it at a layout, a cover change and a wallpaper change; the same answer again costs a
    /// compare. False: the wallpaper is still being read, call again at the next wake (one comes).
    /// Over a window the Dock reads the screen instead, as a pop-up does.
    pub fn backing(&self, clear: bool) -> Result<bool> {
        self.over.set(!clear);
        crate::liquid::wall::back(
            self.ui,
            self.hwnd(),
            &self.tree,
            &self.lighting,
            (self.scale, self.margin),
            clear,
            self.on_desktop.get(),
        )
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
        // A new rectangle starts a new spring from the size the panel had.
        self.clip_flight.take();
        self.clip_geo
            .replace((!self.unclipped).then(|| geo.clone()));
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
            // The window shrank round a plate that stayed: its picture is still true.
            self.settle_lens();
        }
        let generation = self.ui.recover(false)?;
        self.observe_hour();
        let replaced = self.generation != generation;
        if replaced {
            // Every surface, corner masks included, went with the old device: an unknown
            // scale mounts and draws the whole tree again, and keeps doing so until one works.
            self.scale_before = 0.;
            self.labels.clear();
        }
        if replaced || self.theme != preferences_epoch() {
            self.refresh_backdrop = true;
            self.theme = preferences_epoch();
            if replaced || !self.lighting.is_empty() || !self.tree.transparent {
                if replaced {
                    self.lighting.clear();
                }
                self.remount = true;
                self.set_tree(self.tree.clone())?;
            }
            self.generation = generation;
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
        let before = self.room(extent(&self.tree, self.scale));
        let grown = !self.layers.is_empty() && self.scale_before == self.scale;
        let changes = self.update(tree, Some(motion))?;
        let deferred = self.root.Size()? != self.room(extent(&self.tree, self.scale));
        if !deferred || retarget {
            self.trim = None;
        }
        // The panel's edge moves with its content: the clip springs from the old size to the
        // new one, so nothing is left outside a panel that already shrank.
        let after = self.room(extent(&self.tree, self.scale));
        let resize = (grown && before != after && !motion.instant && !motion.fade)
            .then(|| self.clip_geo.borrow().clone())
            .flatten();
        let resize_clip = |host: &mut Self| -> Result<()> {
            let Some(geo) = &resize else { return Ok(()) };
            let mut flight = host.clip_flight.borrow_mut();
            if flight.is_none() {
                *flight = Some(crate::Transform::owned(&host.root)?);
            }
            let flight = flight.as_mut().ok_or(E_FAIL)?;
            flight.resize(geo, [before.X, before.Y], [after.X, after.Y], motion)
        };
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
            let result = resize_clip(self).and_then(|()| {
                changes
                    .into_iter()
                    .try_for_each(|(key, change)| self.flip(key, change, motion))
            });
            batch.End()?;
            self.trim = Some(PendingTrim {
                batch,
                token: token?,
                done,
            });
            result
        } else {
            resize_clip(self)?;
            changes
                .into_iter()
                .try_for_each(|(key, change)| self.flip(key, change, motion))
        }
    }
    fn update(
        &mut self,
        mut tree: Node,
        animate: Option<crate::Motion>,
    ) -> Result<HashMap<usize, (crate::Bounds, crate::Bounds)>> {
        crate::motion::touch(false);
        // A surface that only re-presents (a switch moved) remounts its plates here.
        if self.theme != preferences_epoch() {
            self.theme = preferences_epoch();
            self.remount = true;
            self.refresh_backdrop = true;
        }
        tree.stamp();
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
            index_tree(previous, self.scale_before, None, [0, 0], &mut old)?;
            // A failed update may have dropped a layer of the tree it restored: that node is new.
            old.retain(|id, _| self.layers.contains_key(id));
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
        // Sent out already (`transition`, `ease`) and not there yet: how long that still takes.
        let under_way: HashMap<usize, std::time::Duration> = {
            let now = std::time::Instant::now();
            let rests = self.rests.borrow();
            (self.settling.borrow().iter())
                .filter(|((id, shift), end)| {
                    !shift && **end > now && !next.contains_key(id) && rests.get(id) == Some(&0.)
                })
                .map(|((id, _), end)| (*id, *end - now))
                .collect()
        };
        let moving = animate.filter(|m| !m.instant && !old.is_empty());
        let plan = moving.map_or_else(Default::default, |m| {
            let scrolls = self.scrolls.borrow();
            let scrolled = |id| {
                scrolls.get(&id).and_then(|y| y.upgrade()).map_or(0., |y| {
                    f32::from_bits(y.load(std::sync::atomic::Ordering::Relaxed)) / self.scale
                })
            };
            let rests = self.rests.borrow();
            let (waits, now) = (self.waits.borrow(), std::time::Instant::now());
            // One still on its way out is seen until it lands.
            let unseen = |id| {
                (rests.get(&id) == Some(&0.) && !under_way.contains_key(&id))
                    || waits.get(&id).is_some_and(|end| *end > now)
            };
            crate::handoff::plan(previous, &tree, travel(m), &scrolled, &unseen)
        });
        // A flight that carried a layer out of sight still holds it there: land it in its new
        // place now, because a layer that arrives in place gets no flight of its own.
        for id in &plan.enter {
            if let (Some(flight), Some(node)) = (self.flips.get_mut(id), next.get(id)) {
                flight.target(node.rect.origin, [1., 1.], stop)?;
            }
        }
        self.holds = plan.hold;
        let mut changed = HashMap::new();
        // Other words (at another width) are not the old label moved: they swap in place.
        let mut swapped = Vec::new();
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
                // Out of sight a moment ago: it arrives where it belongs.
                if plan.enter.contains(&id) {
                    a = b;
                }
                if matches!(prev.node.paint, Paint::Text { .. })
                    && matches!(node.node.paint, Paint::Text { .. })
                    && prev.node.paint != node.node.paint
                    && a.size != b.size
                {
                    swapped.push((id, [a.origin[0] - b.origin[0], a.origin[1] - b.origin[1]]));
                    if let Some(flight) = self.flips.get_mut(&id) {
                        flight.target(b.origin, [1., 1.], stop)?;
                    }
                    a = b;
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
        if self.refresh_backdrop || sheet(&tree) != self.backdrop.is_some() {
            if let Some(previous) = self.backdrop.take() {
                root.Children()?.Remove(&previous)?;
            }
            if sheet(&tree) {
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
                    // A second exit over one that runs would show the layer again.
                    let exit = if let Some(&left) = under_way.get(&id) {
                        crate::effects::Exit::after(v, left)?
                    } else {
                        // A label in a resizing parent holds until the clip has hidden it.
                        // Not when something arrives over it: that would be text over text.
                        let hold = n.exit.is_none()
                            && !plan.crowded.contains(&id)
                            && matches!(n.paint, Paint::Text { .. })
                            && n.parent.and_then(|p| changed.get(&p)).is_some_and(
                                |(a, b): &(crate::Bounds, crate::Bounds)| a.size != b.size,
                            );
                        let a = (!hold).then_some(a);
                        crate::effects::Exit::new(v, a, n.exit_pivot, m, self.scale)?
                    };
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
                self.tinted.get_mut().remove(&id);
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
        self.halos.retain(|k| next.contains_key(k));
        self.scrolls.get_mut().retain(|k, _| next.contains_key(k));
        let root_id = tree.id(0);
        let mounted = self.mount(
            &tree,
            &mut MountPass::default(),
            &old,
            &next,
            animate,
            &revived,
        );
        // A mount that stopped half-way may have cleared layers whose paint did not change:
        // the next one repaints them all.
        self.broken = mounted.is_err();
        mounted?;
        self.remount = false;
        if let Some(m) = moving {
            for (id, [x, y]) in swapped {
                // The old words fade out where they stood, the new fade in where they are.
                if let Some(old) = self.outgoing.get(&id).cloned() {
                    old.SetOffset(Vector3::new(x, y, 0.))?;
                    self.reveal(id, false, m)?;
                    // Kept for a caller's own reveal (roll, after layout): without it that one
                    // drops the old words in one frame.
                    self.outgoing.insert(id, old);
                }
            }
            for &id in &plan.enter {
                let rise = crate::Appear {
                    ms: 220.,
                    offset: [0., 8.],
                    scale: 1.,
                    ..crate::Appear::ENTER
                };
                self.transition(id, rise, false, m)?;
            }
            for &id in &plan.leave {
                self.fade_away(id, m)?;
            }
        }
        // Mount must not overwrite the final component keyframes with vector
        // setters in this same compositor commit (it freezes the current sample).
        for id in dropped {
            self.flips.remove(&id);
        }
        self.leans
            .retain(|id, _| self.layers.contains_key(id) || self.departing.contains_key(id));
        if !old.contains_key(&root_id) || old[&root_id].parent.is_some() {
            attach(&root, &self.layers[&root_id], None)?;
        }
        if !self.hidden
            && (self.scale_before != self.scale
                || self.margin_dip != self.accessible_margin
                || !previous.same_accessibility(&tree))
        {
            self.accessible_margin = self.margin_dip;
            self.accessible_windows(&tree)?;
        }
        self.tree = tree;
        self.scale_before = self.scale;
        self.settle_lens();
        Ok(changed)
    }
    /// The accessible child windows of `tree`, where scrolling shows their rows now.
    fn accessible_windows(&self, tree: &Node) -> Result<()> {
        let scrolls = self.scrolls.borrow();
        let scrolled = |id| {
            let live = scrolls.get(&id)?.upgrade()?;
            Some(f32::from_bits(
                live.load(std::sync::atomic::Ordering::Relaxed),
            ))
        };
        let margin = self.margin_dip as u32;
        crate::edit::elements(
            &self.accessibility,
            self.hwnd(),
            tree,
            self.scale,
            margin,
            &scrolled,
        )
    }
    /// Places them again once scrolled rows have rested 150 ms (a move costs ~0.4 ms per
    /// child window). Every pump calls it, so every `Scroll::attach` list is followed.
    pub(crate) fn follow_rows(&self) {
        if self.hidden {
            return;
        }
        let y: f32 = (self.scrolls.borrow().values())
            .filter_map(std::sync::Weak::upgrade)
            .map(|v| f32::from_bits(v.load(std::sync::atomic::Ordering::Relaxed)))
            .sum();
        let (was, since) = self.rows_seen.get();
        if y != was {
            self.rows_seen.set((y, Some(std::time::Instant::now())));
        } else if since.is_some_and(|t| t.elapsed() >= ROWS_REST) {
            self.rows_seen.set((y, None));
            let _ = self.accessible_windows(&self.tree);
        }
    }
    /// A layer sliding out of sight: gone in 100 ms, whole again once nobody can see it.
    fn fade_away(&self, id: usize, motion: crate::Motion) -> Result<()> {
        let v = self.layer(id)?;
        let fade = v.Compositor()?.CreateScalarKeyFrameAnimation()?;
        fade.InsertKeyFrame(0.2, 0.)?;
        fade.InsertKeyFrame(0.99, 0.)?;
        fade.InsertKeyFrame(1., 1.)?;
        fade.SetDuration(crate::effects::time(500., motion))?;
        v.StartAnimation(windows::core::h!("Opacity"), &fade)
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
        let rect = next[&id].rect;
        let size = Vector2::new(rect.size[0], rect.size[1]);
        let at = Vector2::new(
            pass.origin.X + rect.origin[0],
            pass.origin.Y + rect.origin[1],
        );
        let middle = Vector2::new(at.X + size.X / 2., at.Y + size.Y / 2.);
        let halo = pass.on_glass(middle)
            && matches!(node.paint, Paint::Text { .. })
            && !glass_sys::tint::solid()
            && (self.ui.materials.proof || self.ui.materials.effects());
        let halo_changed = if halo {
            self.halos.insert(id)
        } else {
            self.halos.remove(&id)
        };
        let c = &self.ui.c;
        let s = self.scale;
        let existing = self.layers.get(&id);
        let v = match existing {
            Some(v) => v.clone(),
            None => c.CreateContainerVisual()?,
        };
        let prev = old.get(&id);
        // A node still in `flips` has its new offset as constant keyframes, at any scale.
        if !self.flips.contains_key(&id)
            && (self.scale_before != s || prev.is_none_or(|n| n.rect.origin != rect.origin))
        {
            let [x, y] = rect.origin;
            v.SetOffset(Vector3::new(x, y, 0.))?;
        }
        // A plate in flight takes its size from its geometry (`flip`): setting it again
        // would snap the material to the end.
        let resized = self.scale_before != s || prev.is_none_or(|p| p.rect.size != rect.size);
        let following = self.flips.contains_key(&id) && self.lighting.contains_key(&id);
        if existing.is_none() || resized || (node.tint_ms == 0 && !following) {
            v.SetSize(size)?;
        }
        if existing.is_none() {
            self.layers.insert(id, v.clone());
            self.rests.get_mut().remove(&id);
            self.waits.get_mut().remove(&id);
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
            && same_material(previous.material, node.material)
            && let Some(brush) = self.fills.get(&id)
        {
            let plate = |argb| {
                if node.material.is_some() {
                    plate_fill(argb)
                } else {
                    argb
                }
            };
            if let Some(motion) = animate.filter(|m| !m.instant) {
                // The same rule as a hover (`tint_ends`): a rebuild that changes a fill fades it
                // too. (The old tree is out of `self.tree` here, so `tint_for` cannot look.)
                if node.tint_ms == 0 {
                    // (`tint_for` finds the old colour: the last fade's, else this tree's.)
                    if !self.tinted.borrow().contains_key(&id) {
                        let still = Tinted::new(*a, *a, Default::default(), crate::Curve::Out);
                        self.tinted.borrow_mut().insert(id, still);
                    }
                    self.tint(id, *z, motion)?;
                } else {
                    let last = self.tinted.borrow().get(&id).copied();
                    let shown = last.map_or(*a, |t| t.to);
                    let (start, to) = tint_ends(shown, last.is_some(), *z);
                    let from = start.unwrap_or_else(|| last.map_or(*a, |t| t.now()));
                    let d = if motion.fade {
                        motion.fade_duration()
                    } else {
                        crate::effects::time(f32::from(node.tint_ms), motion)
                    };
                    let faded = Tinted::new(from, to, d, crate::Curve::Standard);
                    self.tinted.borrow_mut().insert(id, faded);
                    pass.tint(c, brush, [plate(from), plate(to)], node.tint_ms, motion)?;
                }
            } else {
                // Lands at once: the next fade starts from the tree's colour again.
                self.tinted.borrow_mut().remove(&id);
                brush.StopAnimation(windows::core::h!("Color"))?;
                brush.SetColor(rgba(plate(*z)))?;
            }
            if let Some(light) = self.lighting.get(&id) {
                light.set_colour(*z, node.ink())?;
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
        let remount = self.broken
            || prev.is_none_or(|n| {
                (!retained && (n.paint != node.paint || n.inset != node.inset))
                    || (corner(node.size()).is_some()
                        && (self.scale_before != s || corner(n.size()) != corner(node.size())))
                    || (matches!(node.paint, Paint::Shadow { .. }) && self.scale_before != s)
                    || n.progress.is_some() != node.progress.is_some()
                    || n.continuous != node.continuous
                    || (node.continuous && (n.size() != node.size() || self.scale_before != s))
                    || !same_material(n.material, node.material)
                    || (node.material.is_some()
                        && (self.remount
                            || self.lighting.get(&id).is_none_or(|light| {
                                light.refract
                                    != node.material.map_or(crate::liquid::Lens::Off, |style| {
                                        crate::liquid::live_lens(size, s, style)
                                    })
                            })
                            || self.scale_before != s
                            || (n.size() != node.size()
                                && node.material.is_some_and(|m| m.squircle))))
            });
        if !remount
            && prev.is_some_and(|n| n.fill != node.fill)
            && let Some(light) = self.lighting.get(&id)
        {
            light.set_fill(node.fill)?;
        }
        if !remount
            && prev.is_some_and(|n| n.size() != node.size())
            && let Some(light) = self.lighting.get(&id)
        {
            light.resize(size)?;
        }
        let mut leaving = Vec::new();
        if remount {
            let kept = (self.lighting.remove(&id)).and_then(|light| light.release_picture());
            // A plate mounted again in other colours fades to them: the fill from what is on
            // screen now, the border from the one it had.
            let had = self.fills.remove(&id);
            let recolour = if had.is_some()
                && let Some(motion) = animate.filter(|m| !m.instant)
                && let Some(previous) = prev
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
                && r == x
                && (a != z || b != y)
            {
                let shown = self.tinted.get_mut().get(&id).map_or(*a, Tinted::now);
                Some((shown, *b, motion))
            } else {
                None
            };
            self.tinted.get_mut().remove(&id);
            // On its way to a new size, the plate keeps its geometry: the layer's size (blur,
            // rim, shadow) is bound to that one, and the flight goes on in it. A new one left
            // the rim standing at the width of that moment.
            let flying = (self.geometry.remove(&id))
                .map(|(geo, _)| geo)
                .filter(|_| self.flips.contains_key(&id) && node.progress.is_none());
            // What is still fading out of this plate goes on fading over its new content.
            for exit in self.departing.values() {
                if let Some(layer) = exit.held()
                    && layer.Parent().is_ok_and(|p| p == v)
                {
                    leaving.push(layer);
                }
            }
            if flying.is_none()
                && let Some(flight) = self.flips.get_mut(&id)
            {
                flight.forget_size();
            }
            v.SetClip(None::<&CompositionClip>)?;
            v.Children()?.RemoveAll()?;
            #[cfg(test)]
            if FAIL_MOUNT.get() == Some(id) {
                FAIL_MOUNT.set(None);
                return Err(E_FAIL.into());
            }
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
                    let moves = flying.is_some();
                    let geo = match flying {
                        Some(geo) => geo,
                        None => {
                            let geo = c.CreateRoundedRectangleGeometry()?;
                            geo.SetSize(size)?;
                            geo
                        }
                    };
                    let squircle = node.material.map_or(node.continuous, |m| m.squircle);
                    let (corner, continuous) =
                        crate::liquid::Materials::rect_corner(size, *radius * s, s, squircle);
                    let r = clip_radius(corner, continuous, radius * s);
                    geo.SetCornerRadius(Vector2::new(r, r))?;
                    let source = rgba(if node.material.is_some() {
                        plate_fill(*argb)
                    } else {
                        *argb
                    });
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
                    let fill: Visual = shape.Children()?.First()?.Current()?;
                    if let Some((shown, _, motion)) = recolour {
                        let (start, to) = tint_ends(shown, false, *argb);
                        let from = start.unwrap_or(shown);
                        let plate = |argb| {
                            if node.material.is_some() {
                                plate_fill(argb)
                            } else {
                                argb
                            }
                        };
                        pass.tint(c, &brush, [plate(from), plate(to)], 150, motion)?;
                        let d = if motion.fade {
                            motion.fade_duration()
                        } else {
                            crate::effects::time(150., motion)
                        };
                        let faded = Tinted::new(from, to, d, crate::Curve::Standard);
                        self.tinted.get_mut().insert(id, faded);
                    }
                    self.fills.insert(id, brush);
                    if let Some(color) = border {
                        let edge = c.CreateColorBrushWithColor(rgba(*color))?;
                        paint(&edge, Some(outer))?;
                        if let Some((_, Some(was), motion)) = recolour
                            && was != *color
                        {
                            pass.tint(c, &edge, [was, *color], 150, motion)?;
                        }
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
                                Some((fill, node.fill, *argb)),
                                pass.on_glass(middle),
                            )?,
                        );
                        if let Some(light) = self.lighting.get(&id) {
                            if node.fill == crate::liquid::Fill::Song {
                                light.set_ink(node.ink())?;
                            }
                            if let Some(kept) = kept {
                                light.adopt(kept)?;
                            }
                        }
                    }
                    // Clips cost DWM CPU every dirty frame: only when a child reaches a corner.
                    if moves {
                        // (As `flip` clips it.)
                        v.SetClip(&c.CreateGeometricClipWithGeometry(&geo)?)?;
                    } else if (node.material.is_some() || node.continuous)
                        && spills(node, corner as f32 / s)
                    {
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
                Paint::Shadow { radius } => {
                    let shape = c.CreateContainerVisual()?;
                    shape.SetSize(size)?;
                    // The animated model, as a Rect's: `flip` resizes it with the plate.
                    let geo = c.CreateRoundedRectangleGeometry()?;
                    geo.SetSize(size)?;
                    let reach = (crate::SHADOW_REACH as f32 * s).round();
                    let drop = (crate::SHADOW_DROP as f32 * s).round() as u32;
                    let plate = Vector2::new(size.X - 2. * reach, size.Y - 2. * reach);
                    let (corner, continuous) = crate::liquid::Materials::rect_corner(
                        plate,
                        *radius * s,
                        s,
                        node.continuous,
                    );
                    let masked = c.CreateMaskBrush()?;
                    masked.SetSource(&c.CreateColorBrushWithColor(rgba(0x3000_0000))?)?;
                    masked.SetMask(&self.ui.materials.shadow_mask(
                        self.ui,
                        c,
                        corner,
                        continuous,
                        (reach as u32, drop),
                    )?)?;
                    let sprite = c.CreateSpriteVisual()?;
                    sprite.SetBrush(&masked)?;
                    let follow =
                        c.CreateExpressionAnimationWithExpression(windows::core::h!("g.Size"))?;
                    follow.SetReferenceParameter(windows::core::h!("g"), &geo)?;
                    sprite.StartAnimation(windows::core::h!("Size"), &follow)?;
                    shape.Children()?.InsertAtTop(&sprite)?;
                    v.Children()?.InsertAtTop(&shape)?;
                    self.geometry.insert(id, (geo, shape));
                }
                _ => {
                    if let Some(label) = self.labels.remove(&id)
                        && animate.is_some_and(|m| !m.instant)
                        && matches!(node.paint, Paint::Text { .. })
                    {
                        self.outgoing.insert(id, label);
                    }
                    self.redraw(&v, node, halo)?;
                    if id < crate::POSITION && matches!(node.paint, Paint::Text { .. }) {
                        self.labels.insert(id, v.Children()?.First()?.Current()?);
                    }
                }
            }
        } else if self.scale_before != s || prev.is_none_or(|n| n.rect.size != rect.size) {
            if let Paint::Rect { radius, .. } | Paint::Shadow { radius } = node.paint {
                let (geo, shape) = self.geometry.get(&id).ok_or(E_FAIL)?;
                shape.SetSize(size)?;
                if !self.flips.contains_key(&id) {
                    geo.SetSize(size)?;
                }
                let squircle = node.material.map_or(node.continuous, |m| m.squircle);
                let (corner, continuous) =
                    crate::liquid::Materials::rect_corner(size, radius * s, s, squircle);
                let r = clip_radius(corner, continuous, radius * s);
                geo.SetCornerRadius(Vector2::new(r, r))?;
            } else if !matches!(node.paint, Paint::Empty) {
                self.redraw(&v, node, halo)?
            }
        }
        if !self.ui.materials.proof
            && let Some(light) = self.lighting.get(&id)
        {
            light.cover(pass.on_solid(middle));
        }
        // The plate or fill above it changed: the same words need (or lose) their halo.
        if !remount && halo_changed && matches!(node.paint, Paint::Text { .. }) {
            self.redraw(&v, node, halo)?;
            if let Some(label) = self.labels.get_mut(&id) {
                *label = v.Children()?.First()?.Current()?;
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
        let cover = if node.material.is_some() {
            Some(true)
        } else {
            matches!(node.paint, Paint::Rect { argb, .. } if argb >> 24 >= 0xc0).then_some(false)
        };
        // Scrolled content is laid out past its viewport: all of it sits on what that sits on.
        let scrolls =
            (node.children.iter()).any(|n| n.width > node.width || n.height > node.height);
        let scope = cover.or_else(|| scrolls.then(|| pass.on_glass(middle)));
        let outside = scope.map(|under| {
            let covers = std::mem::take(&mut pass.covers);
            (std::mem::replace(&mut pass.under, under), covers)
        });
        let origin = std::mem::replace(&mut pass.origin, at);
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
        for layer in leaving {
            attach(&v, &layer, None)?;
        }
        pass.origin = origin;
        if let Some(outside) = outside {
            (pass.under, pass.covers) = outside;
        }
        if let Some(glass) = cover {
            pass.covers.push(([at.X, at.Y, size.X, size.Y], glass));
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
            // The blur, rim and shadow follow the layer's size, so they shrink and grow
            // with the tint instead of swapping at once.
            // shortcut: the live lens bands still take the new size at once; bind them
            // too if their edge is ever seen to jump.
            if self.lighting.contains_key(&id) && !motion.instant && !motion.fade {
                let follow = layer
                    .Compositor()?
                    .CreateExpressionAnimationWithExpression(windows::core::h!("g.Size"))?;
                follow.SetReferenceParameter(windows::core::h!("g"), geo)?;
                layer.StartAnimation(windows::core::h!("Size"), &follow)?;
            }
        }
        transform.flip(first, last, motion)
    }
    /// `arrive` for a layer let go at `from`: a FLIP still carrying it home ends there first,
    /// so the arrival starts under the hand and not that far from it.
    pub fn land(&mut self, id: usize, from: [f32; 2], motion: crate::Motion) -> Result<()> {
        if let Some(flight) = self.flips.get_mut(&id) {
            flight.land()?;
        }
        self.settling.borrow_mut().remove(&(id, true));
        self.arrive(id, from, motion)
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
    /// The engine's hover tint, for a surface that redraws on `Event::Hover` (which keeps
    /// [`crate::Input`] from tinting): 100 ms in, 200 ms back to rest, kept by a later redraw
    /// of the same colour. False when `id` has no plain fill to tint.
    pub fn hover(&self, id: usize, on: bool, motion: crate::Motion) -> Result<bool> {
        let Some(argb) = self.fill(id) else {
            return Ok(false);
        };
        let (to, ms) = if on {
            (crate::input::lift(argb), 100.)
        } else {
            (argb, 200.)
        };
        self.tint_to(id, to, ms, crate::Curve::Out, motion)?;
        Ok(true)
    }
    /// "Glass catches the light": an opening panel's plates start a little bright and settle.
    /// Nothing with motion off, Reduce motion or transparency, on battery or over a game.
    /// Returns how many plates were lit.
    fn catch_light(&self, motion: crate::Motion) -> usize {
        if !motion.live || glass_sys::tint::solid() || glass_sys::desktop::over_game() {
            return 0;
        }
        self.lighting
            .values()
            .filter(|light| light.catch_light(motion).unwrap_or(false))
            .count()
    }
    /// A click at `at` (DIP in the panel): a soft light spreads from there through every
    /// glass plate that holds the point. `Input` calls it on each press; nothing with the
    /// switch or animations off, with "Reduce transparency" or over a game. Returns how many
    /// plates were lit.
    pub fn press_light(&self, at: [f32; 2]) -> Result<usize> {
        let motion = crate::input::feel();
        if motion.instant
            || !crate::liquid::press_light_on()
            || glass_sys::tint::solid()
            || game_holds_screen()
            || glass_sys::desktop::over_game()
        {
            return Ok(0);
        }
        self.light_at(&self.tree, &mut 0, [0., 0.], at, motion)
    }
    fn light_at(
        &self,
        node: &Node,
        index: &mut usize,
        [x, y]: [f32; 2],
        at: [f32; 2],
        motion: crate::Motion,
    ) -> Result<usize> {
        let id = node.id(*index);
        *index += 1;
        let (dx, dy) = node.origin();
        let (x, mut y) = (x + dx as f32, y + dy as f32);
        // A scrolled list is where its scroller shows it, not where layout put it.
        if let Some(live) = self.scrolls.borrow().get(&id).and_then(|v| v.upgrade()) {
            y -= f32::from_bits(live.load(std::sync::atomic::Ordering::Relaxed)) / self.scale;
        }
        let (w, h) = node.size();
        let inside = (x..x + w as f32).contains(&at[0]) && (y..y + h as f32).contains(&at[1]);
        let mut lit = 0;
        if inside && let Some(light) = self.lighting.get(&id) {
            let local = [(at[0] - x) * self.scale, (at[1] - y) * self.scale];
            lit += usize::from(light.press_at(self.ui, local, motion)?);
        }
        for child in node.children() {
            lit += self.light_at(child, index, [x, y], at, motion)?;
        }
        Ok(lit)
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
                self.redraw(&v, &node, self.halos.contains(&id))?;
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
    fn redraw(&self, v: &ContainerVisual, node: &Node, halo: bool) -> Result<()> {
        let c = &self.ui.c;
        let sprite = c.CreateSpriteVisual()?;
        let halo = match node.paint {
            Paint::Text { argb, .. } if halo => halo_of(argb),
            _ => None,
        };
        let size = v.Size()?;
        let surface = if halo.is_some() {
            // The surface is 4 DIP (`halo_pad`) larger all round. Anchored, not offset: label reveals
            // animate `Offset` from zero.
            let pad = halo_pad(self.scale);
            let e = extent(node, self.scale);
            let full = Vector2::new(e.X + 2. * pad, e.Y + 2. * pad);
            sprite.SetSize(full)?;
            sprite.SetAnchorPoint(Vector2::new(pad / full.X, pad / full.Y))?;
            self.ui.raster_halo(node, self.scale, halo)?
        } else {
            sprite.SetSize(size)?;
            self.ui.raster(node, self.scale)?
        };
        let brush = c.CreateSurfaceBrushWithSurface(&surface)?;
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
        let last = self.tinted.borrow().get(&id).copied();
        let painted = last.is_some();
        let tree = || match locate(&self.tree, id, &mut 0)?.0.paint {
            Paint::Rect { argb, .. } => Some(argb),
            _ => None,
        };
        let shown = last.map(|t| t.to).or_else(tree).unwrap_or(color);
        let (start, color) = tint_ends(shown, painted, color);
        if let Some(start) = start {
            brush.SetColor(rgba(start))?;
        }
        // From what is on screen now: a fade turned round half way starts there.
        let from = start.unwrap_or_else(|| last.map_or(shown, |t| t.now()));
        self.tinted
            .borrow_mut()
            .insert(id, Tinted::new(from, color, d, curve));
        // A plate's brush follows the same rule on a hover or selection.
        let plate = |argb| {
            if self.lighting.contains_key(&id) {
                plate_fill(argb)
            } else {
                argb
            }
        };
        let (from, color) = (plate(from), plate(color));
        if motion.instant || d.Duration < 10_000 {
            brush.StopAnimation(h!("Color"))?;
            return brush.SetColor(rgba(color));
        }
        let a = colour_animation(&self.ui.c)?;
        colour_frames(&self.ui.c, &a, from, color, curve)?;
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
    /// A fill's colour is on its way.
    #[cfg(test)]
    pub(crate) fn fill_moving(&self, id: usize) -> Result<bool> {
        let brush = self.fills.get(&id).ok_or(E_INVALIDARG)?;
        Ok(brush
            .TryGetAnimationController(windows::core::h!("Color"))
            .is_ok())
    }
    /// Every mounted node's layer.
    pub(crate) fn layers(&self) -> impl Iterator<Item = &ContainerVisual> {
        self.layers.values()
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
    /// The graphics device is gone and waits for a pump to repair it. The signal stays on until
    /// then: a loop that goes back to sleep without pumping would spin.
    pub fn device_lost(&self) -> bool {
        // SAFETY: the event this host's `Ui` owns, read without waiting.
        unsafe {
            windows::Win32::System::Threading::WaitForSingleObject(self.ui.removed_event(), 0).0
                == 0
        }
    }
    pub fn hwnd(&self) -> HWND {
        self.window.0
    }
    /// This thread's next activation of this window (`show_menu`) tries harder for the
    /// keyboard. For Mission Control, which the owner opens himself; no menu that opens by
    /// itself may ask.
    pub fn insist_front(&self) {
        INSIST.set(self.hwnd());
    }
    pub fn adapter(&self) -> Result<IDXGIAdapter3> {
        // SAFETY: the device retains its DXGI adapter for this synchronous query.
        unsafe { self.device().cast::<IDXGIDevice>()?.GetAdapter()?.cast() }
    }
    pub(crate) fn wait_limit(&self, timeout: std::time::Duration) -> std::time::Duration {
        let left = self.ui.hourly.borrow().remaining(std::time::Instant::now());
        if self.hidden {
            return timeout;
        }
        // One wake to place rows that came to rest; a spent deadline adds none.
        let rest = (self.rows_seen.get().1).map(|t| ROWS_REST.saturating_sub(t.elapsed()));
        [Some(left), rest]
            .into_iter()
            .flatten()
            .filter(|d| !d.is_zero())
            .fold(timeout, std::time::Duration::min)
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
    /// This window's own close request, as Windows would send it (tests of the animated close).
    pub fn request_close(&self) {
        // SAFETY: a synchronous message to this live host's own window on its thread.
        unsafe {
            SendMessageW(self.hwnd(), WM_CLOSE, None, None);
        }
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
    /// Visible and not parked behind the cloak.
    pub fn shown(&self) -> bool {
        self.visible() && !self.parked.get()
    }
}
/// Room round a halo's text surface: 4 DIP in whole pixels.
fn halo_pad(scale: f32) -> f32 {
    (4. * scale).ceil()
}
/// The text shadow: rings of copies, (DIP out, alpha of one copy).
const HALO: [(f32, u32); 3] = [(1., 0x2c), (2., 0x1c), (3.5, 0x0e)];
/// The least alpha of the text shadow right beside a stroke, at every glass value: what a
/// contrast check of words on glass may count on.
pub fn halo_shade() -> u8 {
    0x8a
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
    halo: Option<u32>,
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
            // shortcut: the raster path (proof pictures, `pixels`) leaves the shadow out.
            Paint::Empty | Paint::Shadow { .. } => {}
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
                // A soft shadow: rings of faint copies that overlap beside a stroke
                // (`halo_shade`) and thin out over 3.5 DIP, so no outline shows. One blur of a
                // thin glyph would keep only a quarter of that. The same at every glass value.
                if let Some(rgb) = halo {
                    for (out, alpha) in HALO {
                        let brush = dc.CreateSolidColorBrush(&color(alpha << 24 | rgb), None)?;
                        for i in 0..8 {
                            let a = i as f32 * std::f32::consts::FRAC_PI_4;
                            dc.DrawTextLayout(
                                Vector2::new(
                                    x + node.inset as f32 + out * a.cos(),
                                    y + out * a.sin(),
                                ),
                                layout,
                                &brush,
                                D2D1_DRAW_TEXT_OPTIONS_NONE,
                            );
                        }
                    }
                }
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
        .try_for_each(|child| paint(dc, child, x, y, scale, Some(node.height), halo));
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
    let transient = h.layer(Node::placed(10, 10))?.clone();
    h.set_tree(row(many)?)?;
    assert_eq!(transient, *h.layer(Node::placed(10, 10))?);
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

#[test]
fn the_bar_keeps_an_empty_click_only_with_a_glass_menu_in_front() {
    let at = |n: usize| HWND(std::ptr::without_provenance_mut(n));
    assert!(keeps_empty(at(1), at(1), true));
    assert!(!keeps_empty(at(1), at(1), false), "as today");
    assert!(!keeps_empty(at(2), at(1), true), "not the bar");
}

#[test]
fn a_dismissed_menu_loses_focus_like_a_click_elsewhere() -> Result<()> {
    let ui = Ui::new_proof()?;
    let tree = crate::Node::leaf(40, 40, Paint::Empty)?;
    let host = ui.host(Kind::Bar, &tree, 100, false)?;
    assert!(glass_front(host.hwnd()));
    assert!(!glass_front(HWND::default()));
    // As after `show_menu` put it in front.
    FRONTED.set(host.hwnd());
    let menu = MenuFocus {
        menu: host.hwnd(),
        prior: HWND::default(),
        thread: 0,
    };
    dismiss(host.hwnd());
    let mut msg = MSG::default();
    // SAFETY: this test thread's own queue.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
    let lost = menu.lost();
    FRONTED.set(HWND::default());
    DEACTIVATED.set(HWND::default());
    assert!(lost);
    Ok(())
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
    /// Hands the keyboard back while the window stays up (a capture picker needs Esc, B148).
    /// Nothing happens unless that window is in front.
    pub fn give_back(&self) {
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
impl Drop for MenuFocus {
    fn drop(&mut self) {
        self.give_back();
    }
}
impl Host<'_> {
    /// A card shown on hover never takes the keyboard. Pinned by a click it may, in the same
    /// window: this only lets it, nothing is activated here.
    pub fn take_keys(&self) {
        let card = self.hwnd();
        // SAFETY: a style bit of our own window.
        unsafe {
            let style = GetWindowLongW(card, GWL_EXSTYLE);
            SetWindowLongW(card, GWL_EXSTYLE, style & !(WS_EX_NOACTIVATE.0 as i32));
        }
    }
    pub fn show_menu(&self) -> Result<MenuFocus> {
        use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
        let menu = self.hwnd();
        // SAFETY: only our own interactive tool window is eligible.
        unsafe {
            let flags = GetWindowLongW(menu, GWL_EXSTYLE) as u32;
            if self.hidden || flags & WS_EX_NOACTIVATE.0 != 0 || flags & WS_EX_TOOLWINDOW.0 == 0 {
                return Err(E_INVALIDARG.into());
            }
            if game_holds_screen() {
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
                self.catch_light(menu_motion());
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
    h.layer(Node::placed(12, 0))?.Offset()?;
    Ok(())
}

/// A label stays where it is when something else is added to its tree (a menu's hover fill),
/// and other words of another width swap in place: neither ever flies across the surface.
#[test]
fn a_redrawn_label_never_travels() -> Result<()> {
    let ui = Ui::new_proof()?;
    let m = crate::Motion::resolve(
        crate::Preset::Default,
        "test",
        |_| None,
        false,
        false,
        false,
    );
    let ink = |w| {
        let paint = Paint::Rect {
            argb: u32::MAX,
            border: None,
            radius: 0.,
        };
        Node::leaf(w, 10, paint)
    };
    let sheet = |lit: bool| -> Result<Node> {
        let mut parts = vec![];
        if lit {
            parts.push((4, 4, ink(194)?.keyed(3)));
        }
        for i in 0..2 {
            let row = Node::leaf(194, 36, Paint::Empty)?
                .keyed(10 + i)
                .with_children(vec![(12, 8, ink(60)?), (174, 8, ink(9)?)])?;
            parts.push((4, 4 + i as u32 * 36, row));
        }
        Node::leaf(202, 80, Paint::Empty)?
            .keyed(1)
            .with_children(parts)
    };
    let mut h = ui.host(Kind::Panel, &sheet(false)?, 100, false)?;
    let label = h.layer(Node::placed(10, 0))?.clone();
    assert!(h.set_tree(sheet(true)?)?.is_empty(), "nothing moved");
    assert_eq!(label, *h.layer(Node::placed(10, 0))?);
    // A centred name that is replaced by a longer one.
    let name = |text: &str| -> Result<Node> {
        let label = ui.label(text, 12., 600, 200, false, u32::MAX)?.keyed(2);
        let x = (200 - label.size().0) / 2;
        Node::leaf(200, 20, Paint::Empty)?
            .keyed(1)
            .with_children(vec![(x, 0, label)])
    };
    h.set_tree(name("shell")?)?;
    h.animate_tree(name("Windows PowerShell")?, m)?;
    assert!(!h.flips.contains_key(&2), "it must not slide");
    let at = h.layer(2)?.Offset()?.X;
    assert_eq!(at, h.tree.children()[0].origin().0 as f32 * h.scale);
    // The caller's own reveal keeps the old words fading under the new ones.
    h.reveal(2, true, m)?;
    assert_eq!(h.layer(2)?.Children()?.Count()?, 2);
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

#[cfg(test)]
fn still() -> crate::Motion {
    let mut m = crate::Motion::resolve(
        crate::Preset::Default,
        "layout",
        |_| None,
        false,
        false,
        false,
    );
    m.instant = true;
    m
}
#[test]
fn reduce_transparency_mounts_a_solid_plate() -> Result<()> {
    use glass_sys::tint;
    let ui = Ui::new_proof()?;
    let plate = |argb| {
        let paint = Paint::Rect {
            argb,
            radius: 8.,
            border: None,
        };
        Ok::<_, windows::core::Error>(
            Node::leaf(64, 64, paint)?
                .keyed(1)
                .material(Default::default()),
        )
    };
    let mut host = ui.host(crate::Kind::Bar, &plate(0x40ffffff)?, 100, false)?;
    let look = |host: &Host| -> Result<(u8, bool)> {
        Ok((host.fills[&1].Color()?.A, host.lighting[&1].frosts()))
    };
    let glass = look(&host)?;
    assert_eq!(
        glass,
        (255, true),
        "the sprite, not the brush, thins the fill"
    );
    let epoch = preferences_epoch();
    tint::force_switches(Some(tint::SOLID));
    assert_ne!(preferences_epoch(), epoch, "open windows hear of it");
    // The very same tree: only the switch moved.
    host.set_tree(plate(0x40ffffff)?)?;
    let solid = look(&host)?;
    assert!(solid.0 >= 245 && !solid.1, "{solid:?}");
    host.set_tree(plate(0x40000000)?)?;
    assert!(look(&host)?.0 >= 245, "a recolour stays solid");
    host.tint_to(1, 0x20ffffff, 0., crate::Curve::Linear, still())?;
    assert!(look(&host)?.0 >= 245, "a hover stays solid");
    tint::force_switches(None);
    host.set_tree(plate(0x40ffffff)?)?;
    assert_eq!(look(&host)?, glass);
    Ok(())
}

#[test]
fn plain_fills_survive_a_device_replacement() -> Result<()> {
    use crate::{Input, diagnostics::Observer};
    let ui = Ui::new_proof()?;
    let fill = Node::leaf(
        64,
        64,
        Paint::Rect {
            argb: u32::MAX,
            radius: 8.,
            border: None,
        },
    )?
    .keyed(2);
    let tree = Node::leaf(64, 64, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![(0, 0, fill)])?;
    let mut host = ui.host(crate::Kind::Popup, &tree, 100, false)?;
    let centre = |host: &Host| -> Result<u8> {
        let mut observer = Observer::proof(host)?;
        let start = std::time::Instant::now();
        let mut alpha = 0;
        while alpha < 240 && start.elapsed() < std::time::Duration::from_secs(2) {
            Input::pump(&mut [])?;
            Input::wait(host, std::time::Duration::from_millis(5))?;
            observer.inspect_fixture(None, |w, h, px| {
                alpha = px[((h / 2 * w + w / 2) * 4 + 3) as usize];
            })?;
        }
        Ok(alpha)
    };
    assert!(centre(&host)? >= 240, "drawn before");
    ui.simulate_replacement()?;
    host.sync_dpi()?;
    assert!(centre(&host)? >= 240, "drawn after the new device");
    Ok(())
}

#[test]
fn a_failed_update_does_not_lose_a_removed_layer() -> Result<()> {
    let ui = Ui::new_proof()?;
    let item = |key| {
        Node::leaf(
            20,
            20,
            Paint::Rect {
                argb: u32::MAX,
                radius: 4.,
                border: None,
            },
        )
        .map(|n| n.keyed(key))
    };
    let page = |second: Node| {
        Node::leaf(64, 64, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(0, 0, item(2)?), (30, 0, second)])
    };
    let good = page(item(3)?)?;
    let mut host = ui.host(crate::Kind::Popup, &good, 100, false)?;
    // Key 3 leaves, then a sibling too large for any surface fails the mount.
    let mut bad = page(Node::leaf(20, 20, Paint::Empty)?.keyed(4))?;
    let huge = &mut bad.children[1];
    huge.width = 100_000;
    huge.height = 100_000;
    huge.paint = Paint::Image {
        width: 1,
        height: 1,
        bgra: vec![0; 4].into(),
    };
    assert!(host.set_tree(bad).is_err());
    host.set_tree(good)?;
    assert_eq!(host.layer(3)?.Parent()?, *host.layer(1)?);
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
/// The accessible child windows stand where scrolling shows their rows.
#[test]
fn accessible_places_follow_a_scroll() -> Result<()> {
    use crate::{Input, Kind, Role};
    use std::time::{Duration, Instant};
    let ui = Ui::new_proof()?;
    let tree = |v: u32| -> Result<Node> {
        let rows = (0..30u32)
            .map(|i| {
                let name = format!("Row {i} {}", if i == 5 { v } else { 0 });
                let row = Node::leaf(100, 20, Paint::Empty)?.keyed(10 + i as usize);
                Ok((0, i * 20, row.accessible(&name, Role::Button)))
            })
            .collect::<Result<Vec<_>>>()?;
        let content = Node::leaf(100, 600, Paint::Empty)?
            .keyed(3)
            .with_children(rows)?;
        let viewport = content.viewport(100)?.keyed(2);
        let header = Node::leaf(100, 20, Paint::Empty)?
            .keyed(4)
            .accessible("Header", Role::Button);
        Node::leaf(100, 130, Paint::Empty)?
            .keyed(1)
            .with_children(vec![(0, 0, header), (0, 30, viewport)])
    };
    // 500 ms of pumping: the position arrives, rests 150 ms and the places are queued.
    // A bare `Scroll::attach`, as Settings has: the pump alone follows it.
    let scroll = |host: &mut Host, list: &mut crate::Scroll, y: f32| -> Result<()> {
        let mut input = Input::default();
        list.drag_to(y)?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            Input::pump(&mut [(&mut input, &mut *host, &[])])?;
            Input::wait(host, Duration::from_millis(5))?;
        }
        Ok(())
    };
    let rects = |h: &Host| -> Result<Vec<RECT>> {
        crate::edit::flush(h.hwnd())?;
        (h.accessibility.borrow().iter())
            .map(|e| {
                let mut r = RECT::default();
                // SAFETY: reads the rectangle of our own child window.
                unsafe { GetWindowRect(e.0, &mut r)? };
                Ok(r)
            })
            .collect()
    };
    let mut host = ui.host(Kind::Popup, &tree(0)?, 0, false)?;
    let before = rects(&host)?;
    let mut list = crate::Scroll::attach(&host, 2, 3)?;
    scroll(&mut host, &mut list, 60.)?;
    let after = rects(&host)?;
    // 0 is the header, then row i at 1 + i.
    assert_eq!(after[0], before[0], "the header moved");
    assert_eq!(after[5].top, before[5].top - 60, "row 4: {after:?}");
    assert_eq!(after[1].bottom, after[1].top, "row 0 is scrolled out");
    let view = (30. * host.scale()).round() as i32 + before[0].top;
    for r in &after[1..] {
        assert!(r.bottom == r.top || r.top >= view, "over the header: {r:?}");
    }
    host.set_tree(tree(1)?)?;
    assert_eq!(rects(&host)?, after, "a rename put the places back");
    scroll(&mut host, &mut list, 0.)?;
    // The header and the five rows in sight (those below are cut off from now on).
    assert_eq!(rects(&host)?[..6], before[..6], "scrolled back to the top");
    drop(list);
    let mut hidden = ui.host(Kind::Popup, &tree(0)?, 100, false)?;
    let mut list = crate::Scroll::attach(&hidden, 2, 3)?;
    scroll(&mut hidden, &mut list, 60.)?;
    assert!(
        rects(&hidden)?.is_empty(),
        "a hidden host got child windows"
    );
    Ok(())
}
/// The node with `id` and its preorder index (positional ids count every node).
pub(crate) fn locate<'n>(n: &'n Node, id: usize, i: &mut usize) -> Option<(&'n Node, usize)> {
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
    pass.tint(c, &brush, [0, 0xff224466], 450, motion)?;
    let template = pass.tint.clone().ok_or(E_FAIL)?;
    for i in 1..224 {
        pass.tint(c, &brush, [0, 0xff224466 + i], 450, motion)?;
        assert_eq!(pass.tint.as_ref(), Some(&template));
    }
    motion.fade = true;
    pass.tint(c, &brush, [0, 0xff335577], 450, motion)?;
    assert_eq!(template.Duration()?, motion.fade_duration());
    motion.instant = true;
    pass.tint(c, &brush, [0, 0xff123456], 450, motion)?;
    assert_eq!(brush.Color()?, rgba(0xff123456));
    assert!(
        pass.tint(c, &brush, [0, 0xff000000], 10_001, motion)
            .is_err()
    );
    Ok(())
}

/// The shared parts of round 5: `above`, `mono`, `LiveImage`, the press light, `carry`,
/// `roll` and `film`. Hidden hosts only.
#[cfg(test)]
mod shared_parts {
    use super::*;
    use crate::diagnostics::Observer;
    use crate::effects::Axis;
    use crate::{Curve, Input, Kind, Material};
    use std::time::{Duration, Instant};

    fn rect(w: u32, h: u32, argb: u32) -> Result<Node> {
        let paint = Paint::Rect {
            argb,
            radius: 0.,
            border: None,
        };
        Node::leaf(w, h, paint)
    }
    /// The newest composed frame of a hidden proof host: its width and pixels.
    fn composed(host: &Host, observer: &mut Observer) -> Result<(u32, Vec<u8>)> {
        let path = std::env::temp_dir().join("glass-ui-shared-parts.png");
        let mut out = None;
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(200) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(3))?;
            observer.inspect_bar(&path, |w, _, px| out = Some((w, px.to_vec())))?;
        }
        out.ok_or(E_FAIL.into())
    }
    fn alpha((w, px): &(u32, Vec<u8>), x: u32, y: u32) -> u8 {
        px[((y * w + x) * 4 + 3) as usize]
    }

    #[test]
    fn a_host_stands_directly_above_a_window_without_topmost() -> Result<()> {
        let ui = Ui::new_proof()?;
        let target = offscreen_host(&ui, Kind::Popup, false)?;
        let strip = offscreen_host(&ui, Kind::Overlay, false)?;
        let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        // SAFETY: the test's own hidden window.
        unsafe { SetWindowPos(target.hwnd(), Some(HWND_NOTOPMOST), 0, 0, 0, 0, still)? };
        for _ in 0..2 {
            strip.stack_over(target.hwnd(), [-16_000, -16_000], SET_WINDOW_POS_FLAGS(0))?;
            // SAFETY: queries of the test's own hidden windows.
            unsafe {
                assert_eq!(GetWindow(target.hwnd(), GW_HWNDPREV)?, strip.hwnd());
                let ex = GetWindowLongW(strip.hwnd(), GWL_EXSTYLE) as u32;
                assert_eq!(ex & WS_EX_TOPMOST.0, 0);
                assert!(!IsWindowVisible(strip.hwnd()).as_bool());
            }
        }
        let own = strip.hwnd();
        assert!(
            strip
                .stack_over(own, [0, 0], SET_WINDOW_POS_FLAGS(0))
                .is_err()
        );
        // (Never call `above` on a host that can show: it would.)
        let hidden = ui.host(Kind::Overlay, &rect(8, 8, u32::MAX)?, 100, false)?;
        assert!(hidden.hidden && !hidden.visible());
        assert!(
            hidden.above(target.hwnd(), [0, 0]).is_err(),
            "a hidden host"
        );
        // Every overlay is born a pop-up to the screen reads; a dimming sheet takes that off.
        // SAFETY: a window property of the test's own window.
        let marked =
            || unsafe { !GetPropW(strip.hwnd(), windows::core::w!("GlassV2.Popup")).is_invalid() };
        assert!(marked());
        strip.out_of_reads(false);
        assert!(!marked());
        Ok(())
    }

    #[test]
    fn mono_tall_and_carry() -> Result<()> {
        let ui = Ui::new_proof()?;
        let narrow = ui.mono("iiii", 14., 400, u32::MAX)?;
        assert_eq!(narrow.size(), ui.mono("MMMM", 14., 400, u32::MAX)?.size());
        let words = ui.label("iiii", 14., 400, 400, false, u32::MAX)?;
        assert_ne!(narrow.size().0, words.size().0, "another font");

        // A long list: taller than a picture may be, inside a viewport.
        assert!(Node::leaf(400, 40_000, Paint::Empty).is_err());
        assert!(Node::tall(400, 40_001).is_err());
        let list = Node::tall(400, 40_000)?
            .with_children(vec![(0, 39_000, rect(20, 20, u32::MAX)?.keyed(3))])?
            .keyed(2)
            .viewport(300)?;
        let host = ui.host(Kind::Bar, &list, 100, false)?;
        assert!(host.layer(2).is_ok() && host.layer(3).is_ok());

        host.carry(3, [12., -7.])?;
        let mut at = Vector3::default();
        let props = host.layer(3)?.Properties()?;
        props.TryGetVector3(windows::core::h!("Shift"), &mut at)?;
        assert_eq!([at.X, at.Y], [12., -7.]);
        assert!(host.carry(3, [f32::NAN, 0.]).is_err());
        // Minutes long, and at once.
        host.roll(3, Axis::Y, -500., 600., Curve::Linear, 30)?;
        host.roll(3, Axis::Y, 0., 0., Curve::Linear, 60)?;
        assert!(host.roll(3, Axis::Y, 0., 4000., Curve::Linear, 30).is_err());
        assert!(host.roll(3, Axis::X, 0., 1., Curve::Linear, 25).is_err());
        Ok(())
    }

    #[test]
    fn a_live_picture_is_drawn_over_in_place() -> Result<()> {
        let ui = Ui::new_proof()?;
        let tree = Node::leaf(100, 60, Paint::Empty)?
            .transparent()
            .with_children(vec![(10, 10, Node::leaf(40, 40, Paint::Empty)?.keyed(1))])?;
        let host = ui.host(Kind::Bar, &tree, 100, false)?;
        let mut observer = Observer::proof(&host)?;
        let image = host.live_image(1, [8, 8])?;
        image.draw(&[255; 256])?;
        assert!(alpha(&composed(&host, &mut observer)?, 30, 30) > 250);
        image.draw(&[0; 256])?;
        assert_eq!(alpha(&composed(&host, &mut observer)?, 30, 30), 0);
        assert!(image.draw(&[0; 255]).is_err());
        assert!(host.live_image(1, [1, 8]).is_err());
        Ok(())
    }

    #[test]
    fn a_press_lights_the_plates_under_it() -> Result<()> {
        let ui = Ui::new_proof()?;
        glass_sys::tint::force_liquid(Some(100));
        let tile = rect(80, 40, 0x30ff_ffff)?
            .keyed(2)
            .material(Material::default());
        let panel = rect(300, 200, 0x6017_2648)?
            .keyed(1)
            .material(Material::default())
            .with_children(vec![(20, 20, tile)])?;
        let host = ui.host(Kind::Bar, &panel, 100, false)?;
        let calm = crate::Motion {
            preset: crate::Preset::Default,
            fade: false,
            live: true,
            instant: false,
            speed: 1.,
        };
        let light = |at, m| host.light_at(&host.tree, &mut 0, [0., 0.], at, m);
        assert_eq!(light([200., 150.], calm)?, 1, "the panel");
        assert_eq!(light([40., 30.], calm)?, 2, "a tile on the panel");
        assert_eq!(light([400., 30.], calm)?, 0, "outside");
        let off = crate::Motion {
            instant: true,
            ..calm
        };
        assert_eq!(light([40., 30.], off)?, 0, "no animations, no light");
        let made = host.layer(1)?.Children()?.Count()?;
        for _ in 0..20 {
            light([40., 30.], calm)?;
        }
        assert_eq!(
            host.layer(1)?.Children()?.Count()?,
            made,
            "no pile of layers"
        );
        glass_sys::tint::force_liquid(None);
        Ok(())
    }

    #[test]
    fn drops_show_the_picture_of_their_real_gap() -> Result<()> {
        let ui = Ui::new_proof()?;
        // Three pictures of 20 DIP side by side, told apart by their alpha.
        let strip = Node::leaf(60, 40, Paint::Empty)?.with_children(vec![
            (0, 0, rect(20, 40, 0x40ff_ffff)?),
            (20, 0, rect(20, 40, 0x80ff_ffff)?),
            (40, 0, rect(20, 40, 0xffff_ffff)?),
        ])?;
        let tree = Node::leaf(300, 40, Paint::Empty)?
            .transparent()
            .with_children(vec![
                (0, 0, rect(100, 40, 0xff00_0000)?.keyed(1)),
                // (Nearly clear: it slides under the pixel that is read.)
                (120, 0, rect(30, 40, 0x0100_0000)?.keyed(2)),
                (100, 0, strip.horizontal_viewport(20)?.keyed(3)),
            ])?;
        let host = ui.host(Kind::Bar, &tree, 100, false)?;
        let mut observer = Observer::proof(&host)?;
        assert!(host.film(3, 1, 2, 1, [0., 40.], 60.).is_err());
        host.film(3, 1, 2, 3, [0., 40.], 60.)?;
        // Gap 20 DIP, then touching, then apart, then past its reach: the last picture.
        for (shift, want) in [(0., 0x80), (-20., 0x40), (20., 0xff), (90., 0xff)] {
            host.carry(2, [shift, 0.])?;
            let frame = composed(&host, &mut observer)?;
            assert!(
                alpha(&frame, 110, 20).abs_diff(want) <= 2,
                "shift {shift}: {}",
                alpha(&frame, 110, 20)
            );
            assert_eq!(alpha(&frame, 180, 20), 0, "nothing outside the clip");
        }
        // A shrinking drop: the scale shrinks its shift too. Half size and 20 to the left is a
        // real gap of 17.5 DIP (the middle picture), not 7.5 (the touching one).
        let drop = host.layer(2)?;
        drop.SetCenterPoint(Vector3::new(15., 20., 0.))?;
        drop.SetScale(Vector3::new(0.5, 0.5, 1.))?;
        host.carry(2, [-20., 0.])?;
        let frame = composed(&host, &mut observer)?;
        assert!(
            alpha(&frame, 110, 20).abs_diff(0x80) <= 2,
            "shrunk: {}",
            alpha(&frame, 110, 20)
        );
        // No drop, nothing drawn.
        host.layer(2)?.SetOpacity(0.)?;
        assert_eq!(alpha(&composed(&host, &mut observer)?, 110, 20), 0);
        Ok(())
    }

    /// The order `film` relies on, by pixels: Windows shifts a layer first and scales it then.
    #[test]
    fn a_shift_is_scaled_with_its_layer() -> Result<()> {
        let ui = Ui::new_proof()?;
        let tree = Node::leaf(100, 40, Paint::Empty)?
            .transparent()
            .with_children(vec![(40, 0, rect(40, 40, 0xffff_ffff)?.keyed(1))])?;
        let host = ui.host(Kind::Bar, &tree, 100, false)?;
        let mut observer = Observer::proof(&host)?;
        let layer = host.layer(1)?;
        layer.SetCenterPoint(Vector3::new(20., 20., 0.))?;
        layer.SetScale(Vector3::new(0.5, 0.5, 1.))?;
        host.carry(1, [-20., 0.])?;
        let frame = composed(&host, &mut observer)?;
        let first = (0..100).find(|&x| alpha(&frame, x, 20) > 128);
        // Shift then scale: 40 + 10 - 10. (Scale then shift would be 30.)
        assert!(first.is_some_and(|x| x.abs_diff(40) <= 1), "{first:?}");
        Ok(())
    }
}

/// Never on screen, so a broken gate cannot put a window in front of anyone.
#[cfg(test)]
fn offscreen_host<'a>(ui: &'a Ui, kind: Kind, preview: bool) -> Result<Host<'a>> {
    // Percent 0 (interactive) or preview: a "hidden" host returns before the gate.
    let shape = ui.symbol('\u{e701}', 14., 0xffffffff)?;
    let host = ui.host(kind, &shape, if preview { 100 } else { 0 }, preview)?;
    assert!(!host.hidden && !host.visible());
    // SAFETY: moves our own hidden window.
    unsafe {
        SetWindowPos(
            host.hwnd(),
            None,
            -16000,
            -16000,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )?;
    }
    Ok(host)
}

#[test]
fn every_host_show_path_refuses_in_a_game() -> Result<()> {
    let ui = Ui::new()?;
    let bar = offscreen_host(&ui, Kind::Bar, true)?;
    let menu = offscreen_host(&ui, Kind::Popup, false)?;
    FORCE_GAME.set(true);

    bar.show_inactive()?;
    assert!(!bar.visible(), "show_inactive");
    bar.park();
    assert!(!bar.visible() && !bar.parked.get(), "park pre-warm");
    DEACTIVATED.set(HWND::default());
    let focus = menu.show_menu()?;
    assert!(focus.lost() && !menu.visible(), "show_menu");
    DEACTIVATED.set(HWND::default());
    take_front(menu.hwnd());
    assert!(
        DEACTIVATED.get() == menu.hwnd() && FRONTED.get() != menu.hwnd() && !menu.visible(),
        "take_front"
    );
    Ok(())
}

#[test]
fn an_opted_in_thread_may_show_over_a_game() -> Result<()> {
    let ui = Ui::new()?;
    let bar = offscreen_host(&ui, Kind::Bar, true)?;
    FORCE_GAME.set(true);
    allow_over_game(true);
    bar.show_inactive()?;
    assert!(bar.visible(), "show_inactive after the opt-in");
    // The opt-in is this thread's only.
    std::thread::spawn(|| {
        FORCE_GAME.set(true);
        assert!(game_holds_screen());
    })
    .join()
    .map_err(|_| windows::Win32::Foundation::E_FAIL)?;
    Ok(())
}

#[test]
fn the_over_game_switch_turns_off_again() -> Result<()> {
    let ui = Ui::new()?;
    let bar = offscreen_host(&ui, Kind::Bar, true)?;
    FORCE_GAME.set(true);
    allow_over_game(true);
    allow_over_game(false);
    bar.show_inactive()?;
    assert!(!bar.visible(), "the gate is closed again");
    Ok(())
}

#[test]
fn the_nudge_is_only_for_a_lost_front_with_no_game() {
    for bits in 0..8 {
        let (front, over, game) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        assert_eq!(may_nudge(front, over, game), bits == 0, "{bits}");
    }
}

#[test]
fn a_games_input_queue_is_never_joined() {
    assert!(may_join(false, false), "the desktop is as before");
    assert!(may_join(true, true), "Start in front over a game");
    assert!(!may_join(true, false), "the game is in front");
    let code = include_str!("native.rs");
    assert!(code.contains(concat!(
        "may_join(glass_sys::desktop::over_game(), ",
        "glass_sys::desktop::start_front())"
    )));
}

#[test]
fn host_hover_lifts_a_fill_and_a_redraw_keeps_it() -> Result<()> {
    use crate::*;
    let ui = Ui::new()?;
    let tree = Node::leaf(
        40,
        40,
        Paint::Rect {
            argb: 0,
            radius: 6.,
            border: None,
        },
    )?
    .keyed(2);
    let mut host = ui.host(Kind::Bar, &tree, 100, false)?;
    let m = Motion::resolve(Preset::Default, "buttons", |_| None, true, false, true);
    let color = |h: &Host| h.fills[&2].Color();
    assert!(host.hover(2, true, m)?);
    let lit = color(&host)?;
    assert!(lit.A > 0, "no tint");
    host.set_tree(tree.clone())?;
    assert_eq!(color(&host)?, lit, "a redraw dropped the tint");
    assert!(host.hover(2, false, m)?);
    assert_eq!(color(&host)?.A, 0);
    assert!(!host.hover(99, true, m)?, "nothing to tint");
    Ok(())
}

#[test]
fn a_failed_mount_is_repainted_by_the_next_one() -> Result<()> {
    use crate::*;
    let ui = Ui::new()?;
    let shape = Node::leaf(
        40,
        24,
        Paint::Rect {
            argb: u32::MAX,
            radius: 6.,
            border: None,
        },
    )?
    .keyed(12);
    let mut host = ui.host(Kind::Bar, &shape, 100, false)?;
    let painted = |h: &Host| h.layer(12)?.Children()?.Count();
    let before = painted(&host)?;
    assert!(before > 0);
    FAIL_MOUNT.set(Some(12));
    assert!(host.set_tree(shape.clone().filled(0.5)?).is_err());
    assert_eq!(painted(&host)?, 0, "the failure was not mid-repaint");
    host.set_tree(shape)?;
    assert_eq!(painted(&host)?, before, "the surface stayed blank");
    assert!(host.fills.contains_key(&12));
    Ok(())
}

#[test]
fn an_opening_panel_catches_the_light_once_and_only_when_motion_is_on() -> Result<()> {
    use crate::*;
    let ui = Ui::new_proof()?;
    let plate = Node::leaf(
        200,
        120,
        Paint::Rect {
            argb: 0x30ffffff,
            radius: 12.,
            border: None,
        },
    )?
    .material(Default::default())
    .keyed(3)
    .transparent();
    let host = ui.host(Kind::Popup, &plate, 100, false)?;
    let m = |windows, battery, game| {
        Motion::resolve(Preset::Snappy, "menus", |_| None, windows, battery, game)
    };
    let rest = |h: &Host| h.lighting[&3].key_intensity();
    let before = rest(&host);
    assert_eq!(host.catch_light(m(true, false, false)), 1);
    host.ui.c.RequestCommitAsync()?;
    std::thread::sleep(std::time::Duration::from_millis(400));
    Input::wait(&host, std::time::Duration::ZERO)?;
    assert_eq!(host.catch_light(m(true, false, false)), 1);
    assert_eq!(
        rest(&host),
        before,
        "each open started from a brighter rest"
    );
    assert_eq!(host.catch_light(m(false, false, false)), 0, "reduce motion");
    assert_eq!(host.catch_light(m(true, true, false)), 0, "on battery");
    assert_eq!(host.catch_light(m(true, false, true)), 0, "in a game");
    glass_sys::desktop::set_over_game(true);
    let peeked = host.catch_light(m(true, false, false));
    glass_sys::desktop::set_over_game(false);
    assert_eq!(peeked, 0, "the bar peeked over a game");
    // Its one call site is the menu's open.
    let code = include_str!("native.rs");
    assert!(code.contains(concat!("self.catch_", "light(menu_motion())")));
    Ok(())
}

#[test]
fn a_parked_panel_stays_cloaked_in_a_game() -> Result<()> {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let ui = Ui::new()?;
    let panel = offscreen_host(&ui, Kind::Bar, true)?;
    let cloaked = || {
        let mut v = 0u32;
        // SAFETY: four bytes of state from our own window.
        unsafe { DwmGetWindowAttribute(panel.hwnd(), DWMWA_CLOAKED, (&raw mut v).cast(), 4) }
            .map(|()| v != 0)
    };
    panel.park();
    assert!(panel.visible() && cloaked()?, "parked");
    FORCE_GAME.set(true);
    panel.panel_visible(true, 192.)?;
    assert!(cloaked()?, "panel_visible uncloaked over a game");
    Ok(())
}

#[test]
fn a_hidden_host_never_shows_its_text_field() -> Result<()> {
    let ui = Ui::new()?;
    let mut host = offscreen_host(&ui, Kind::Bar, true)?;
    let field = crate::TextBox::new(&mut host, "Field", [0, 0, 92, 20])?;
    field.show();
    // SAFETY: our own edit control and its backing window.
    let shown = unsafe { IsWindowVisible(GetParent(field.hwnd())?).as_bool() };
    assert!(!shown, "the topmost backing showed over a hidden host");
    Ok(())
}

#[test]
fn a_long_value_is_read_whole() -> Result<()> {
    let ui = Ui::new()?;
    let mut host = offscreen_host(&ui, Kind::Bar, true)?;
    let field = crate::TextBox::new(&mut host, "Field", [0, 0, 92, 20])?;
    let long: Vec<u16> = "a".repeat(1000).encode_utf16().chain([0]).collect();
    // SAFETY: our own edit control and a NUL-terminated buffer.
    unsafe { SetWindowTextW(field.hwnd(), windows::core::PCWSTR(long.as_ptr()))? };
    assert_eq!(field.text().len(), 1000);
    Ok(())
}

/// Alt+F4 inside a box reaches its backing window. Destroyed, the box would read as empty.
#[test]
fn closing_a_text_field_asks_its_window_instead() -> Result<()> {
    let ui = Ui::new()?;
    let mut host = offscreen_host(&ui, Kind::Bar, true)?;
    let owner = host.hwnd();
    let field = crate::TextBox::new(&mut host, "Field", [0, 0, 92, 20])?;
    let edit = field.hwnd();
    // SAFETY: messages to and from this test's own hidden windows.
    unsafe {
        SendMessageW(GetParent(edit)?, WM_CLOSE, None, None);
        assert!(IsWindow(Some(edit)).as_bool(), "the box was destroyed");
        let mut msg = MSG::default();
        assert!(
            PeekMessageW(&mut msg, Some(owner), WM_CLOSE, WM_CLOSE, PM_REMOVE).as_bool(),
            "the window was not asked"
        );
    }
    Ok(())
}

/// The scale change must land a node that is mid-move, not just an unscaled reflow.
#[test]
fn a_scale_change_mid_move_lands_the_destination() -> Result<()> {
    use crate::{Input, Motion, Preset, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = Ui::new_proof()?;
    let page = |top, height| -> Result<Node> {
        let card = Node::leaf(
            300,
            height,
            Paint::Rect {
                argb: u32::MAX,
                radius: 16.,
                border: None,
            },
        )?
        .keyed(2);
        Node::leaf(320, 760, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(10, top, card)])
    };
    let sample = |host: &Host, ms| -> Result<Option<(usize, usize)>> {
        let mut observer = Observer::proof(host)?;
        let mut last = None;
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            std::thread::sleep(Duration::from_millis(5));
            observer.inspect_fixture(None, |w, _, px| {
                let mut rows = px
                    .chunks_exact(w as usize * 4)
                    .enumerate()
                    .filter(|(_, r)| r[w as usize * 2 + 3] > 200)
                    .map(|(y, _)| y);
                last = rows.next().map(|a| (a, rows.next_back().unwrap_or(a)));
            })?;
        }
        Ok(last)
    };
    // The destination of the move itself, and a different one.
    for (top, height) in [(220, 320), (10, 740)] {
        let mut host = ui.host(Kind::Popup, &page(0, 760)?, 200, false)?;
        sample(&host, 220)?;
        host.animate_tree(
            page(220, 320)?,
            Motion {
                preset: Preset::Gentle,
                fade: false,
                live: true,
                instant: false,
                speed: 1.,
            },
        )?;
        let mid = sample(&host, 95)?;
        host.scale = 1.5;
        host.set_tree(page(top, height)?)?;
        let end = sample(&host, 550)?;
        let want = (top as usize * 3 / 2, (top + height) as usize * 3 / 2 - 1);
        assert!(
            end.is_some_and(|(a, b)| a.abs_diff(want.0) <= 1 && b.abs_diff(want.1) <= 1),
            "want {want:?}, bounds {mid:?} -> {end:?}"
        );
    }
    Ok(())
}

#[test]
fn a_press_on_the_opener_is_not_a_click_elsewhere() {
    let h = |v: usize| HWND(std::ptr::without_provenance_mut(v));
    assert!(pressed_on_opener(true, h(1), h(1)));
    assert!(!pressed_on_opener(true, h(2), h(1)), "another window");
    assert!(
        !pressed_on_opener(false, h(1), h(1)),
        "Alt+Tab over the bar"
    );
    assert!(!pressed_on_opener(true, h(0), h(0)), "no opener");
    assert!(include_str!("native.rs").contains(concat!("!= DISMISSED && click_on_", "opener()")));
}
#[test]
fn glass_stays_in_screenshots() -> Result<()> {
    let ui = Ui::new()?;
    let host = offscreen_host(&ui, Kind::Popup, false)?;
    assert!(!host.capture_excluded()?);
    Ok(())
}
#[test]
fn a_replaced_page_makes_the_new_one_wait() -> Result<()> {
    let ui = Ui::new()?;
    let page = |key| -> Result<Node> {
        Node::leaf(100, 100, Paint::Empty)?
            .keyed(1)
            .with_children(vec![(0, 0, Node::leaf(100, 40, Paint::Empty)?.keyed(key))])
    };
    let mut host = ui.host(Kind::Bar, &page(2)?, 100, false)?;
    let motion = crate::Motion {
        preset: crate::Preset::Default,
        live: true,
        fade: false,
        instant: false,
        speed: 1.,
    };
    host.animate_tree(page(3)?, motion)?;
    assert_eq!(host.holds.get(&3), Some(&90.));
    host.set_tree(page(3)?)?;
    assert!(host.holds.is_empty());
    Ok(())
}
/// A line still in its entrance's delay was never seen, so what replaces it does not wait.
#[test]
fn a_page_replaced_before_it_showed_makes_nothing_wait() -> Result<()> {
    let ui = Ui::new()?;
    let motion = crate::Motion {
        preset: crate::Preset::Default,
        live: true,
        fade: false,
        instant: false,
        speed: 1.,
    };
    let held = |delay: f32| -> Result<Option<f32>> {
        let page = |key| -> Result<Node> {
            let mut line = Node::leaf(100, 40, Paint::Empty)?.keyed(key);
            if key == 2 {
                line = line.leaving(crate::Appear::NONE);
            }
            if key == 3 {
                line = line.entering(crate::Appear {
                    delay,
                    ms: 120.,
                    ..crate::Appear::ENTER
                });
            }
            Node::leaf(100, 100, Paint::Empty)?
                .keyed(1)
                .with_children(vec![(0, 0, line)])
        };
        let mut host = ui.host(Kind::Bar, &page(2)?, 100, false)?;
        host.animate_tree(page(3)?, motion)?;
        host.animate_tree(page(4)?, motion)?;
        Ok(host.holds.get(&4).copied())
    };
    assert_eq!(held(180.)?, None);
    assert_eq!(held(0.)?, Some(90.));
    Ok(())
}

/// A round continuous plate clips what reaches its curve, and a landing ends the flight home.
#[test]
fn a_round_plate_clips_and_a_landing_ends_the_flight() -> Result<()> {
    let ui = Ui::new()?;
    let tree = |x: u32| -> Result<Node> {
        let fill = |w, h, radius| {
            let paint = Paint::Rect {
                argb: u32::MAX,
                radius,
                border: None,
            };
            Node::leaf(w, h, paint)
        };
        let tube = fill(44, 120, 22.)?
            .continuous(true)
            .keyed(2)
            .with_children(vec![(0, 60, fill(44, 60, 0.)?)])?;
        Node::leaf(200, 140, Paint::Empty)?
            .keyed(1)
            .with_children(vec![(x, 10, tube)])
    };
    let mut host = ui.host(Kind::Bar, &tree(10)?, 100, false)?;
    assert!(host.layer(2)?.Clip().is_ok(), "no round clip");
    let motion = crate::Motion {
        preset: crate::Preset::Default,
        live: true,
        fade: false,
        instant: false,
        speed: 1.,
    };
    host.animate_tree(tree(60)?, motion)?;
    assert_eq!(host.flips[&2].aim(), [60., 10.]);
    host.land(2, [5., 5.], motion)?;
    assert_eq!(host.flips[&2].aim(), [0., 0.]);
    Ok(())
}

#[test]
fn a_row_waits_for_the_one_leaving_at_every_animation_speed() {
    let at = |speed| {
        let m = crate::Motion {
            speed,
            ..crate::Motion::resolve(
                crate::Preset::Default,
                "layout",
                |_| None,
                true,
                false,
                false,
            )
        };
        // What `appear` makes of the delay: `effects::time` divides by the speed once.
        crate::effects::time(travel(m), m).Duration
    };
    let [slow, normal, fast] = [0.5, 1., 2.].map(at);
    assert!((slow - 2 * normal).abs() < 100, "{slow} {normal}");
    assert!((2 * fast - normal).abs() < 100, "{fast} {normal}");
}

/// The one clear-glass rules a mounted host keeps (the value's own table: `liquid::look`).
#[cfg(test)]
mod clear_glass {
    use super::*;
    use crate::{Kind, Material};

    fn rect(w: u32, h: u32, argb: u32) -> Result<Node> {
        let paint = Paint::Rect {
            argb,
            radius: 12.,
            border: None,
        };
        Node::leaf(w, h, paint)
    }

    #[test]
    fn only_a_tree_without_glass_gets_the_frosted_root_sheet() -> Result<()> {
        let ui = Ui::new_proof()?;
        let plate = |argb| Ok::<_, windows::core::Error>(rect(200, 80, argb)?.keyed(2));
        let plain = plate(0xff202020)?;
        let root_glass = plate(0x40172648)?.material(Material::default());
        let inner_glass = Node::leaf(240, 100, Paint::Empty)?
            .keyed(1)
            .with_children(vec![(
                10,
                10,
                plate(0x40172648)?.material(Material::default()),
            )])?;
        let mut host = ui.host(Kind::Bar, &plain, 100, false)?;
        assert!(
            host.backdrop.is_some(),
            "no plate: the sheet is the backdrop"
        );
        for tree in [root_glass, inner_glass] {
            host.set_tree(tree)?;
            assert!(host.backdrop.is_none(), "a white sheet under clear glass");
        }
        host.set_tree(plain)?;
        assert!(host.backdrop.is_some());
        Ok(())
    }

    #[test]
    fn text_on_glass_is_baked_with_a_halo() -> Result<()> {
        let ui = Ui::new_proof()?;
        let glyph =
            |id| Ok::<_, windows::core::Error>(ui.symbol('\u{e768}', 16., 0xffffffff)?.keyed(id));
        let tree = |chosen: u32| -> Result<Node> {
            let tile = rect(80, 40, chosen)?
                .keyed(5)
                .with_children(vec![(4, 4, glyph(6)?)])?;
            let plate = rect(200, 80, 0x40172648)?
                .keyed(2)
                .material(Material::default())
                .with_children(vec![(8, 8, glyph(3)?), (100, 20, tile)])?;
            Node::leaf(240, 140, Paint::Empty)?
                .keyed(1)
                .transparent()
                .with_children(vec![(0, 0, plate), (8, 100, glyph(4)?)])
        };
        let mut host = ui.host(Kind::Bar, &tree(0x30ffffff)?, 200, false)?;
        // Extra width of the text sprite over its layer: 4 DIP each side at 200%.
        let extra = |host: &Host, id| -> Result<f32> {
            let layer = host.layer(id)?;
            Ok(layer.Children()?.First()?.Current()?.Size()?.X - layer.Size()?.X)
        };
        assert_eq!(extra(&host, 3)?, 16., "on the plate");
        assert_eq!(extra(&host, 6)?, 16., "a faint tile is still glass");
        assert_eq!(extra(&host, 4)?, 0., "not on a plate");
        host.set_tree(tree(0xff0a84ff)?)?;
        assert_eq!(
            extra(&host, 6)?,
            0.,
            "an opaque fill needs none, same words"
        );
        host.set_tree(tree(0x30ffffff)?)?;
        assert_eq!(extra(&host, 6)?, 16.);
        host.replace(3, glyph(3)?)?;
        assert_eq!(extra(&host, 3)?, 16., "a repaint in place keeps it");
        Ok(())
    }

    /// Most surfaces draw the plate as a leaf and their words beside it, above it.
    #[test]
    fn words_beside_their_plate_get_the_halo_too() -> Result<()> {
        let ui = Ui::new_proof()?;
        let glyph =
            |id| Ok::<_, windows::core::Error>(ui.symbol('\u{e768}', 16., 0xffffffff)?.keyed(id));
        let row = |id, w, h, x, y, glyphs| {
            Node::leaf(w, h, Paint::Empty)?
                .keyed(id)
                .with_children(vec![(x, y, glyphs)])
        };
        let rows = Node::leaf(100, 400, Paint::Empty)?
            .keyed(12)
            .with_children(vec![(4, 4, glyph(6)?), (4, 360, glyph(7)?)])?;
        let plate = |opaque| {
            let plate = rect(200, 80, 0x40172648)?.keyed(2);
            Ok::<_, windows::core::Error>(if opaque {
                plate
            } else {
                plate.material(Material::default())
            })
        };
        let tree = |plain| {
            Node::leaf(240, 200, Paint::Empty)?
                .keyed(1)
                .transparent()
                .with_children(vec![
                    (10, 10, plate(plain)?),
                    (16, 16, glyph(3)?),
                    // One layer over the whole window, as ModePicker's rows and the bar's halves.
                    (0, 0, row(10, 240, 200, 60, 16, glyph(4)?)?),
                    (0, 0, row(11, 240, 200, 60, 150, glyph(5)?)?),
                    // Scrolled rows are laid out past their viewport.
                    (100, 14, rows.clone().viewport(60)?.keyed(13)),
                    // An accent button and its icon, both beside the plate.
                    (20, 50, rect(40, 30, 0xff0a84ff)?.keyed(14)),
                    (30, 56, glyph(8)?),
                ])
        };
        let mut host = ui.host(Kind::Bar, &tree(false)?, 200, false)?;
        let extra = |host: &Host, id| -> Result<f32> {
            let layer = host.layer(id)?;
            Ok(layer.Children()?.First()?.Current()?.Size()?.X - layer.Size()?.X)
        };
        for (id, want, why) in [
            (3, 16., "beside the plate"),
            (4, 16., "in a layer beside the plate"),
            (5, 0., "the same layer, off the plate"),
            (6, 16., "a scrolled row"),
            (7, 16., "a row below the fold"),
            (8, 0., "on an opaque button"),
        ] {
            assert_eq!(extra(&host, id)?, want, "{why}");
        }
        host.set_tree(tree(true)?)?;
        for id in 3..=8 {
            assert_eq!(extra(&host, id)?, 0., "{id}: no glass under it any more");
        }
        Ok(())
    }

    /// The pixels, not the constant: the 1 px ring beside a thin glyph, over the plate's fill
    /// at its strength over a black or a white window.
    #[test]
    fn halo_keeps_text_readable_over_black_and_white() -> Result<()> {
        let ui = Ui::new_proof()?;
        let linear = |v: f32| {
            let v = v / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        // Greys only, so one channel is the luminance.
        for (ink, plate) in [(0xffffffffu32, 0x10u32), (0xff131313, 0xff)] {
            let text = ui.label("l", 13., 400, 128, false, ink)?;
            let scale = 2.;
            let drawn = |halo| -> Result<(Vec<u8>, usize)> {
                let surface = ui.raster_halo(&text, scale, halo)?;
                let e = extent(&text, scale);
                let pad = if halo.is_some() {
                    2. * halo_pad(scale)
                } else {
                    0.
                };
                let size = Size {
                    Width: e.X + pad,
                    Height: e.Y + pad,
                };
                let pixels = d2d_locked(&ui.d2d.borrow(), || {
                    readback(&ui.device.borrow(), &surface.cast()?, size)
                })?;
                Ok((pixels, size.Width as usize))
            };
            let (bare, w) = drawn(None)?;
            let (ringed, wide) = drawn(halo_of(ink))?;
            let pad = halo_pad(scale) as usize;
            let row = bare.len() / 4 / w / 2;
            let alpha = |x: usize| bare[(row * w + x) * 4 + 3];
            let first = (0..w).find(|&x| alpha(x) > 128).expect("a stroke");
            let last = (0..w).rfind(|&x| alpha(x) > 128).expect("a stroke");
            // The first pixel on each side the ink itself does not cover.
            let ring = [
                (0..first).rfind(|&x| alpha(x) < 16),
                (last + 1..w).find(|&x| alpha(x) < 16),
            ];
            let ink_y = linear((ink & 255) as f32);
            // A shadow, not an outline: strong at the stroke, softer with every DIP, gone
            // inside its room, and never a hard step.
            let left = ring[0].expect("a pixel beside the stroke");
            let shade = |out: usize| ringed[((row + pad) * wide + left + pad - out) * 4 + 3];
            assert!(shade(0) >= halo_shade(), "{} at the stroke", shade(0));
            let steps: Vec<u8> = (0..left.min(7) + pad).map(shade).collect();
            assert!(steps.windows(2).all(|w| w[0] + 2 >= w[1]), "{steps:?}");
            assert!(
                steps.windows(2).all(|w| w[0].saturating_sub(w[1]) < 90),
                "{steps:?}"
            );
            assert!(
                steps[4] > 8 && steps[4] < 70,
                "2 DIP further out: {steps:?}"
            );
            assert!(steps[pad - 1] < 8, "gone inside its room: {steps:?}");
            for at in ring {
                let at = ((row + pad) * wide + at.map_or(0, |x| x + pad)) * 4;
                let (c, a) = (f32::from(ringed[at]), f32::from(ringed[at + 3]) / 255.);
                for g in [0, 25, 50, 75, 100] {
                    let fill = crate::liquid::fill_opacity(g, Default::default());
                    for window in [0., 255.] {
                        let under = window * (1. - fill) + plate as f32 * fill;
                        let seen = linear(c + under * (1. - a));
                        let (hi, lo) = (seen.max(ink_y) + 0.05, seen.min(ink_y) + 0.05);
                        assert!(
                            hi / lo >= 4.5,
                            "ink {ink:x} g {g} window {window}: {:.2}, halo {a:.2}",
                            hi / lo
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// Windows' backdrop shows what is behind the window, not the black bar a pill lies on.
    #[test]
    fn a_plate_on_an_opaque_fill_draws_no_backdrop() {
        let at = |x, y| Vector2::new(x, y);
        let mut pass = MountPass::default();
        assert!(!pass.on_solid(at(5., 5.)), "nothing under it");
        pass.covers.push(([0., 0., 100., 30.], false));
        assert!(pass.on_solid(at(5., 5.)) && !pass.on_solid(at(5., 40.)));
        pass.covers.push(([0., 0., 50., 30.], true));
        assert!(
            pass.on_solid(at(5., 5.)),
            "glass between does not uncover it"
        );
        pass.covers.push(([0., 40., 50., 30.], true));
        assert!(!pass.on_solid(at(5., 45.)), "glass beside the opaque fill");
    }

    /// Both tones at the liquid end: the ink over the brightest (or darkest) picture its tone
    /// is chosen for, dimmed by the plate, reads even without the shadow's help at 3:1, and
    /// with it (`halo_shade`) at 4.5:1; over any picture at all it still does with it.
    #[test]
    fn each_tone_reads_over_its_pictures() {
        use crate::{Behind, Tone, tone};
        let linear = |v: f64| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let ratio = |a: f64, b: f64| {
            let (a, b) = (linear(a) + 0.05, linear(b) + 0.05);
            a.max(b) / a.min(b)
        };
        let grey = |argb: u32| f64::from(argb >> 8 & 255) / 255.;
        let shade = f64::from(halo_shade()) / 255.;
        for windows in [Tone::Dark, Tone::Light] {
            for picture in 0..=100 {
                let picture = f64::from(picture) / 100.;
                let t = tone(Behind::Picture(picture as f32), windows);
                let dim = f64::from(crate::plate_alpha(100, false)) / 255.;
                let (plate, halo) = match t {
                    Tone::Dark => (grey(0x0c1016), 0.),
                    Tone::Light => (1., 1.),
                };
                let under = picture * (1. - dim) + plate * dim;
                let ink = grey(t.ink());
                assert!(
                    ratio(ink, under) >= 3.,
                    "{t:?} over {picture}: {}",
                    ratio(ink, under)
                );
                let soft = under * (1. - shade) + halo * shade;
                assert!(
                    ratio(ink, soft) >= 4.5,
                    "{t:?} over {picture}: {}",
                    ratio(ink, soft)
                );
            }
        }
    }

    #[test]
    fn the_shadow_follows_its_plate_under_one_key() -> Result<()> {
        let ui = Ui::new_proof()?;
        let tree = |h: u32| -> Result<Node> {
            let plate = rect(200, h, 0x40172648)?
                .keyed(2)
                .material(Material::default());
            let shadow = Node::shadow(200, h, 12.)?;
            Node::leaf(240, 240, Paint::Empty)?
                .keyed(1)
                .transparent()
                .with_children(vec![
                    (
                        20 - crate::SHADOW_REACH,
                        20 - crate::SHADOW_REACH + crate::SHADOW_DROP,
                        shadow,
                    ),
                    (20, 20, plate),
                ])
        };
        let mut host = ui.host(Kind::Bar, &tree(80)?, 100, false)?;
        let layer = host.layer(crate::SHADOW)?.clone();
        let geo = |host: &Host| host.geometry[&crate::SHADOW].0.Size();
        assert_eq!(geo(&host)?, Vector2::new(216., 96.));
        host.set_tree(tree(160)?)?;
        assert_eq!(geo(&host)?, Vector2::new(216., 176.));
        assert!(
            *host.layer(crate::SHADOW)? == layer,
            "retained, not remounted"
        );
        Ok(())
    }
}

/// Frame by frame over white: a fill that rests clear never darkens on its way to white, and
/// white back to a dark blue never passes through pink (a mix round the hues did).
#[test]
fn a_fill_fades_straight_to_its_new_colour() -> Result<()> {
    use crate::{Curve, Input, Motion, Preset, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = Ui::new_proof()?;
    let page = |argb| -> Result<Node> {
        let flat = |argb| Paint::Rect {
            argb,
            radius: 0.,
            border: None,
        };
        Node::leaf(64, 64, flat(u32::MAX))?
            .keyed(1)
            .with_children(vec![(0, 0, Node::leaf(64, 64, flat(argb))?.keyed(2))])
    };
    let m = Motion {
        preset: Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    // [blue, green, red] of the middle, frame by frame.
    let watch = |host: &Host| -> Result<Vec<[i32; 3]>> {
        let mut observer = Observer::proof(host)?;
        let (mut out, start) = (vec![], Instant::now());
        while start.elapsed() < Duration::from_millis(500) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(5))?;
            observer.inspect_fixture(None, |w, h, px| {
                let at = ((h / 2 * w + w / 2) * 4) as usize;
                out.push([0, 1, 2].map(|i| i32::from(px[at + i])));
            })?;
        }
        Ok(out)
    };
    let mut host = ui.host(crate::Kind::Bar, &page(0)?, 100, false)?;
    watch(&host)?;
    host.animate_tree(page(u32::MAX)?, m)?;
    let seen = watch(&host)?;
    assert!(
        seen.iter().all(|p| p[1] >= 250),
        "dark on the way: {seen:?}"
    );
    host.set_tree(page(0xf2ff_ffff)?)?;
    watch(&host)?;
    host.tint_to(2, 0x1c0e_1a32, 400., Curve::Out, m)?;
    let seen = watch(&host)?;
    assert!(seen.iter().all(|p| p[2] <= p[1] + 3), "pink: {seen:?}");
    // A row icon's hover, ending and starting: never darker than the faint end it rests at.
    let rest = seen.last().copied().unwrap_or_default()[1];
    assert!(seen.iter().all(|p| p[1] >= rest - 3), "grey: {seen:?}");
    host.tint_to(2, u32::MAX, 400., Curve::Out, m)?;
    let seen = watch(&host)?;
    assert!(seen.iter().all(|p| p[1] >= rest - 3), "grey: {seen:?}");
    assert!(seen.last().is_some_and(|p| p[1] >= 253), "lands: {seen:?}");
    Ok(())
}

/// Hidden: only the no-keyboard bit goes.
#[test]
fn a_pinned_card_may_take_the_keyboard() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let tree = crate::Node::leaf(4, 4, crate::Paint::Empty)?;
    let host = ui.host(crate::Kind::Popup, &tree, 100, false)?;
    let hwnd = host.hwnd();
    // SAFETY: the style bits of this test's own hidden window.
    let [was, is] = unsafe {
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) | WS_EX_NOACTIVATE.0 as i32;
        SetWindowLongW(hwnd, GWL_EXSTYLE, style);
        host.take_keys();
        [style, GetWindowLongW(hwnd, GWL_EXSTYLE)]
    };
    assert_eq!(is, was & !(WS_EX_NOACTIVATE.0 as i32));
    Ok(())
}

/// A plate that takes a new colour while it grows (a song's name first, its cover a moment later)
/// is mounted again: its fill and its rim go on together from where they were.
#[test]
fn a_plate_recoloured_on_its_way_keeps_its_rim_at_its_end() -> Result<()> {
    let ui = Ui::new_proof()?;
    let tree = |w: u32, wash: u32| -> Result<Node> {
        let paint = Paint::Rect {
            argb: 0xff202838,
            radius: 14.,
            border: None,
        };
        let plate = Node::leaf(w, 28, paint)?
            .keyed(2)
            .material(crate::Material {
                wash,
                ..Default::default()
            });
        Node::leaf(320, 40, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(10, 6, plate)])
    };
    let motion = crate::Motion {
        preset: crate::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    // On the middle row: where the plate ends, and where its lightest pixel (the rim) is.
    let end = |px: &[u8], w: usize| {
        let row = &px.as_chunks::<4>().0[40 * w..][..w];
        let last = row.iter().rposition(|p| p[3] > 128)?;
        let light = |x: &usize| row[*x][..3].iter().map(|&v| u32::from(v)).sum::<u32>();
        Some((last, (last / 2..=last).max_by_key(light)?))
    };
    // (`fade`: the second colour comes with Reduce motion's crossfade, as a new tone does.)
    for (from, to, fade) in [(100, 260, false), (260, 100, false), (100, 260, true)] {
        let mut host = ui.host(Kind::Bar, &tree(from, 0x802020)?, 200, false)?;
        let mut shot = crate::diagnostics::Observer::proof(&host)?;
        let mut seen: Vec<(usize, usize)> = Vec::new();
        for (step, ms) in [(0, 200), (1, 100), (2, 900)] {
            if step > 0 {
                let wash = [0x802020, 0x203080][step - 1];
                let fade = fade && step == 2;
                host.animate_tree(tree(to, wash)?, crate::Motion { fade, ..motion })?;
            }
            let start = std::time::Instant::now();
            while start.elapsed() < std::time::Duration::from_millis(ms) {
                crate::Input::pump(&mut [])?;
                crate::Input::wait(&host, std::time::Duration::from_millis(3))?;
                shot.inspect_fading(None, |w, _, px| seen.extend(end(px, w as usize)))?;
            }
        }
        let rest = 2 * to as usize + 19;
        assert!(
            seen.last().is_some_and(|s| s.0.abs_diff(rest) <= 1),
            "{seen:?}"
        );
        assert!(
            seen.iter().all(|&(plate, rim)| plate - rim <= 6),
            "the rim is not at the plate's end: {seen:?}"
        );
    }
    Ok(())
}

/// A plate mounted again in other colours (its border changes too) fades to them instead of
/// changing in one frame.
#[test]
fn a_remounted_plate_fades_to_its_new_colours() -> Result<()> {
    let ui = Ui::new_proof()?;
    let tree = |argb: u32, edge: u32, radius: f32| -> Result<Node> {
        let paint = Paint::Rect {
            argb,
            radius,
            border: Some(edge),
        };
        Node::leaf(80, 40, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(10, 6, Node::leaf(60, 28, paint)?.keyed(2))])
    };
    let [red, blue] = [0xffc0_2020, 0xff20_30c0];
    let motion = crate::Motion {
        preset: crate::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut host = ui.host(Kind::Bar, &tree(red, red, 14.)?, 100, false)?;
    let mut shot = crate::diagnostics::Observer::proof(&host)?;
    // [blue, green, red] of the middle, frame by frame.
    let mut watch = |host: &Host| -> Result<Vec<[u8; 3]>> {
        let mut seen = vec![];
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_millis(400) {
            crate::Input::pump(&mut [])?;
            crate::Input::wait(host, std::time::Duration::from_millis(3))?;
            shot.inspect_fixture(None, |w, h, px| {
                let at = ((h / 2 * w + w / 2) * 4) as usize;
                seen.push([px[at], px[at + 1], px[at + 2]]);
            })?;
        }
        Ok(seen)
    };
    watch(&host)?;
    host.animate_tree(tree(blue, blue, 14.)?, motion)?;
    let faded = host.tinted.borrow().get(&2).map(|t| (t.from, t.to));
    assert_eq!(faded, Some((red, blue)), "no fade");
    let seen = watch(&host)?;
    // A frame takes about 55 ms to read here, so the first one is already on its way: it must
    // not be the end colour yet (blue 192, red 32).
    assert!(
        seen.first().is_some_and(|p| p[0] < 180 && p[2] > 48),
        "changed at once: {seen:?}"
    );
    assert!(
        seen.last().is_some_and(|p| p[0] > 180 && p[2] < 50),
        "did not arrive: {seen:?}"
    );
    // Another corner is another shape, and an instant change stays instant.
    host.animate_tree(tree(red, red, 6.)?, motion)?;
    assert!(host.tinted.borrow().get(&2).is_none());
    let instant = crate::Motion {
        instant: true,
        ..motion
    };
    host.animate_tree(tree(blue, blue, 6.)?, instant)?;
    assert!(host.tinted.borrow().get(&2).is_none());
    Ok(())
}

/// A press on a card that keeps the front reaches it without activating it.
#[test]
fn a_card_that_keeps_the_front_refuses_activation() -> Result<()> {
    let ui = Ui::new_proof()?;
    let tree = crate::Node::leaf(40, 40, Paint::Empty)?;
    let card = ui.host(Kind::Bar, &tree, 100, false)?;
    let other = ui.host(Kind::Bar, &tree, 100, false)?;
    card.keep_front();
    let ask = |hwnd| {
        // SAFETY: a message with no pointers to this thread's own hidden window.
        unsafe { SendMessageW(hwnd, WM_MOUSEACTIVATE, Some(WPARAM(0)), Some(LPARAM(0))) }
    };
    let refused = LRESULT(MA_NOACTIVATE as isize);
    assert_eq!(ask(card.hwnd()), refused);
    assert_ne!(ask(other.hwnd()), refused, "only that window");
    drop(card);
    assert_eq!(KEEPS_FRONT.get(), HWND::default());
    Ok(())
}

/// A panel being built or shown runs at full speed; parked or gone, Windows decides again.
#[test]
fn a_panel_is_boosted_until_it_is_parked_or_gone() -> Result<()> {
    use std::time::Duration;
    let long = Duration::from_secs(10);
    let boosted = || glass_sys::calm::settle(long) < long;
    let ui = Ui::new_proof()?;
    let tree = Node::leaf(40, 40, Paint::Empty)?;
    // (With the measuring switch set there is nothing to prove.)
    let off = std::env::var_os("GLASS_NO_BOOST").is_some();
    let host = ui.host(Kind::Popup, &tree, 0, false)?;
    assert!(off || boosted());
    host.park();
    assert!(!boosted());
    drop(host);
    let host = ui.host(Kind::Popup, &tree, 0, false)?;
    assert!(off || boosted());
    drop(host);
    assert!(!boosted());
    Ok(())
}

/// A squircle plate that changes size mounts again: a page still fading out of it goes on
/// fading over the new content instead of being cut in one frame.
#[test]
fn a_page_leaving_a_remounted_plate_keeps_fading() -> Result<()> {
    let ui = Ui::new_proof()?;
    let rect = |w, h, key| -> Result<Node> {
        let paint = Paint::Rect {
            argb: 0x40ff_ffff,
            radius: 14.,
            border: None,
        };
        Ok(Node::leaf(w, h, paint)?.keyed(key))
    };
    let out = crate::Appear {
        ms: 100.,
        ..crate::Appear::EXIT
    };
    let tree = |h: u32, page: usize| -> Result<Node> {
        let plate = rect(100, h, 2)?
            .material(crate::Material {
                squircle: true,
                ..Default::default()
            })
            .with_children(vec![
                (0, 0, rect(100, 40, 3)?),
                (10, 10, rect(40, 20, page)?.leaving(out)),
            ])?;
        Node::leaf(100, 200, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(0, 0, plate)])
    };
    let motion = crate::Motion {
        preset: crate::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut host = ui.host(Kind::Bar, &tree(80, 4)?, 100, false)?;
    let old = host.layer(4)?.clone();
    host.animate_tree(tree(120, 5)?, motion)?;
    let plate = host.layer(2)?;
    assert_eq!(old.Parent()?, *plate);
    let [body, left] = [host.layer(3)?.cast::<Visual>()?, old.cast()?];
    let order: Vec<Visual> = plate.Children()?.into_iter().collect();
    let at = |v: &Visual| order.iter().position(|o| o == v);
    assert!(at(&left) > at(&body), "under the body");
    Ok(())
}

/// Reduce motion: the old row is gone before the new one in its place reads.
#[test]
fn reduce_motion_never_shows_old_and_new_words_together() -> Result<()> {
    use crate::{Input, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = Ui::new_proof()?;
    let tree = |argb, key| -> Result<Node> {
        let paint = Paint::Rect {
            argb,
            radius: 0.,
            border: None,
        };
        Node::leaf(60, 40, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(0, 0, Node::leaf(60, 40, paint)?.keyed(key))])
    };
    let motion = crate::Motion {
        preset: crate::Preset::Default,
        fade: true,
        live: true,
        instant: false,
        speed: 1.,
    };
    let mut host = ui.host(Kind::Bar, &tree(0xffff_0000, 2)?, 100, false)?;
    let mut observer = Observer::proof(&host)?;
    // (red, blue) of the middle, premultiplied, frame by frame.
    let mut watch = |host: &Host, ms| -> Result<Vec<(f32, f32)>> {
        let (mut seen, start) = (vec![], Instant::now());
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(3))?;
            observer.inspect_press(|w, h, px| {
                let at = ((h / 2 * w + w / 2) * 4) as usize;
                seen.push((f32::from(px[at + 2]) / 255., f32::from(px[at]) / 255.));
            })?;
        }
        Ok(seen)
    };
    watch(&host, 200)?;
    host.animate_tree(tree(0xff00_00ff, 3)?, motion)?;
    let seen = watch(&host, 600)?;
    // The new row lies on the old one: `blue` is its opacity, `red` shows through the rest.
    assert!(
        (seen.iter()).all(|&(red, blue)| blue <= 0.3 || red <= 0.3 * (1. - blue) + 0.02),
        "{seen:?}"
    );
    assert!(seen.last().is_some_and(|s| s.1 > 0.9), "{seen:?}");
    Ok(())
}
