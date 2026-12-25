use crate::*;

use windows::{
    Graphics::DirectX::*,
    Win32::{
        Foundation::*,
        Graphics::{Direct3D11::*, Dxgi::*},
        UI::WindowsAndMessaging::*,
    },
    core::{Interface, Result},
};
pub const PRESETS: [Preset; 4] = [
    Preset::Default,
    Preset::Snappy,
    Preset::Bouncy,
    Preset::Gentle,
];
pub fn ring_target(host: &crate::Host<'_>, id: usize) -> Option<f32> {
    host.rings.borrow().get(&id).map(|parts| parts.5)
}
fn rect(w: u32, h: u32, argb: u32) -> Result<Node> {
    Node::leaf(
        w,
        h,
        Paint::Rect {
            argb,
            radius: 10.,
            border: None,
        },
    )
}
pub fn layout(ui: &Ui) -> Result<Node> {
    let mut rows = vec![];
    for (i, p) in PRESETS.into_iter().enumerate() {
        let base = 3 + i * 7;
        let text = ui.label(&format!("{p:?}"), 15., 600, 96, false, u32::MAX)?;
        let label = Node::group(
            Flow::Stack,
            0,
            0,
            Align::Center,
            vec![rect(96, 40, 0xff334056)?.keyed(base + 2), text],
        )?;
        let track = Node::group(
            Flow::Stack,
            0,
            0,
            Align::Start,
            vec![
                rect(292, 40, 0xff283246)?,
                rect(40, 40, 0xff37ebc3)?.keyed(base + 6),
            ],
        )?;
        rows.push(
            Node::group(Flow::Row, 0, 12, Align::Center, vec![label, track])?
                .keyed(base)
                .accessible(&format!("{p:?}"), Role::Button),
        );
    }
    rows.push(ui.label(
        "Click row to slide   |   Right-click to center   |   Drag or scroll   |   Esc",
        13.,
        500,
        400,
        false,
        0xffbed0ec,
    )?);
    let content = Node::group(Flow::Column, 16, 10, Align::Start, rows)?;
    let (w, h) = content.size();
    Node::group(
        Flow::Stack,
        0,
        0,
        Align::Start,
        vec![rect(w, h, 0xff131a28)?, content],
    )
}
use windows::{
    Graphics::Capture::*,
    Win32::System::WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop},
};
// Six buffers did not resolve CPU-stress starvation. Keep the smaller pool.
pub const CAPTURE_BUFFERS: i32 = 3;
type Sample = (i64, [(i32, i32); 4]);
pub struct Observer {
    gpu: ID3D11Device,
    staging: Option<ID3D11Texture2D>,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
}
impl Drop for Observer {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
impl Observer {
    pub fn new(host: &Host) -> Result<Self> {
        Self::start(host, false)
    }
    pub fn proof(host: &Host) -> Result<Self> {
        Self::start(host, true)
    }
    fn start(host: &Host, offscreen: bool) -> Result<Self> {
        // SAFETY: the device and target belong to the same local fixture.
        unsafe {
            let hwnd = host.hwnd();
            let gpu = host.device();
            let device: windows::Graphics::DirectX::Direct3D11::IDirect3DDevice =
                CreateDirect3D11DeviceFromDXGIDevice(&gpu.cast::<IDXGIDevice>()?)?.cast()?;
            let item: GraphicsCaptureItem = if offscreen {
                GraphicsCaptureItem::CreateFromVisual(host.proof_root()?)?
            } else {
                windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?
                    .CreateForWindow(hwnd)?
            };
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                CAPTURE_BUFFERS,
                item.Size()?,
            )?;
            let session = pool.CreateCaptureSession(&item)?;
            session.SetIsCursorCaptureEnabled(false)?;
            session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 0 })?;
            if session.MinUpdateInterval()?.Duration != 0 {
                return Err(E_FAIL.into());
            }
            session.StartCapture()?;
            Ok(Self {
                gpu,
                pool,
                session,
                staging: None,
            })
        }
    }

    pub fn sample(&mut self, scale: f32) -> Result<Option<Sample>> {
        self.sample_rows(scale, false)
    }
    /// The next captured frame's time only: no GPU copy or CPU read, so a cadence
    /// recorder never stalls the thread that drives the motion it measures.
    pub fn time(&mut self) -> Result<Option<i64>> {
        match self.pool.TryGetNextFrame() {
            Ok(frame) => Ok(Some(frame.SystemRelativeTime()?.Duration)),
            Err(e) if e.code().0 == 0 => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// Timestamp and horizontal coverage of the first nontransparent content on the synthetic host.
    pub fn coverage(&mut self, scale: f32) -> Result<Option<(i64, i32)>> {
        Ok(self
            .sample_rows(scale, true)?
            .map(|(t, rows)| (t, rows[0].1)))
    }
    fn sample_rows(&mut self, scale: f32, alpha: bool) -> Result<Option<Sample>> {
        let frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => frame,
            Err(e) if e.code().0 == 0 => return Ok(None),
            Err(e) => return Err(e),
        };
        let time = frame.SystemRelativeTime()?.Duration;
        // SAFETY: Copy our owned window frame to a matching CPU-readable texture. Rows are bounded by its descriptor.
        unsafe {
            let src: ID3D11Texture2D = frame
                .Surface()?
                .cast::<IDirect3DDxgiInterfaceAccess>()?
                .GetInterface()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            src.GetDesc(&mut d);
            let size = frame.ContentSize()?;
            if d.Width != size.Width as u32
                || d.Height != size.Height as u32
                || d.MipLevels != 1
                || d.ArraySize != 1
                || d.SampleDesc.Count != 1
                || d.Format != Common::DXGI_FORMAT_B8G8R8A8_UNORM
            {
                return Err(E_FAIL.into());
            }
            let height = d.Height;
            d.Height = 4;
            d.Usage = D3D11_USAGE_STAGING;
            d.BindFlags = 0;
            d.MiscFlags = 0;
            d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            if self.staging.is_none() {
                self.gpu
                    .CreateTexture2D(&d, None, Some(&mut self.staging))?
            }
            let tex = self.staging.as_ref().ok_or(E_FAIL)?;
            let mut check = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut check);
            if check.Width != d.Width || check.Height != d.Height || check.Format != d.Format {
                return Err(E_FAIL.into());
            }
            let ctx = self.gpu.GetImmediateContext()?;
            for row in 0..4 {
                let y = ((36 + row * 50) as f32 * scale) as u32;
                if y >= height {
                    return Err(E_FAIL.into());
                }
                let region = D3D11_BOX {
                    left: 0,
                    top: y,
                    front: 0,
                    right: d.Width,
                    bottom: y + 1,
                    back: 1,
                };
                ctx.CopySubresourceRegion(tex, 0, 0, row, 0, &src, 0, Some(&region));
            }
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(tex, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let mut marks = [(-1, 0); 4];
            for (i, mark) in marks.iter_mut().enumerate() {
                let y = i as u32;
                let row = std::slice::from_raw_parts(
                    m.pData
                        .cast::<[u8; 4]>()
                        .byte_add((m.RowPitch * y) as usize),
                    d.Width as usize,
                );
                for (x, p) in row.iter().enumerate() {
                    if if alpha {
                        p[3] > 32
                    } else {
                        x as f32 > 112. * scale && i32::from(p[1]) - i32::from(p[2]) > 55
                    } {
                        if mark.0 < 0 {
                            mark.0 = x as i32
                        }
                        mark.1 += 1
                    }
                }
            }
            ctx.Unmap(tex, 0);
            Ok(Some((time, marks)))
        }
    }
}

pub fn show(host: &Host) -> Result<IDXGIAdapter3> {
    // SAFETY: show the caller's synthetic click-through host without activation.
    unsafe {
        let _ = ShowWindow(host.hwnd(), SW_SHOWNOACTIVATE);
        host.adapter()
    }
}

/// Committed fill colors: the plate colour at the glass value’s fill strength.
pub fn tint_samples(tree: &crate::Node, style: crate::Material) -> Vec<u32> {
    material_samples(tree, style)
        .into_iter()
        .map(|(_, shown)| shown)
        .collect()
}
/// Pairs of source and committed colors, so the fill strength cannot mask a bad fill.
pub fn material_samples(tree: &crate::Node, style: crate::Material) -> Vec<(u32, u32)> {
    let mut values = vec![];
    if let Some(m) = tree.material
        && m.wash == style.wash
        && m.frosted == style.frosted
        && let crate::Paint::Rect { argb, .. } = tree.paint
    {
        let g = glass_sys::tint::liquid();
        let shown = if argb >> 24 == 0 {
            0
        } else {
            (crate::liquid::fill_opacity(g, tree.fill) * 255.).round() as u32
        };
        values.push((argb, (argb & 0xffffff) | shown << 24));
    }
    for child in tree.children() {
        values.extend(material_samples(child, style))
    }
    values
}
/// DWM vblank origin and interval in the same 100 ns clock as capture.
pub fn refresh_grid() -> Result<(i64, i64, u64)> {
    use windows::Win32::{Graphics::Dwm::*, System::Performance::QueryPerformanceFrequency};
    let mut d = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    let mut freq = 0;
    // SAFETY: size-tagged DWM output and a writable QPC frequency.
    unsafe {
        DwmGetCompositionTimingInfo(HWND::default(), &mut d)?;
        QueryPerformanceFrequency(&mut freq)?;
    }
    let convert = |x: u64| (x as i128 * 10_000_000 / freq as i128) as i64;
    let period = convert(d.qpcRefreshPeriod);
    if period <= 0 || d.qpcVBlank == 0 {
        return Err(E_FAIL.into());
    }
    Ok((convert(d.qpcVBlank), period, d.cRefresh))
}
pub fn clock() -> Result<i64> {
    use windows::Win32::System::Performance::*;
    let (mut t, mut f) = (0, 0);
    // SAFETY: writable counters. Convert QPC to WGC 100ns units without overflow.
    unsafe {
        QueryPerformanceFrequency(&mut f)?;
        QueryPerformanceCounter(&mut t)?;
    }
    Ok((t as i128 * 10_000_000 / f as i128) as i64)
}
/// Configured Windows mode for this host. Keep device identity out of reports.
#[derive(PartialEq, Eq)]
pub struct DisplayMode {
    monitor: isize,
    width: u32,
    height: u32,
    pub hz: u32,
}
pub fn display_mode(host: &Host) -> Result<DisplayMode> {
    use windows::Win32::Graphics::Gdi::*;
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: read the current mode of the monitor containing our own HWND.
    // Both size-tagged outputs are writable. The device name stays local.
    unsafe {
        let monitor = MonitorFromWindow(host.hwnd(), MONITOR_DEFAULTTONULL);
        GetMonitorInfoW(monitor, (&raw mut info).cast()).ok()?;
        EnumDisplaySettingsW(
            windows::core::PCWSTR(info.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut mode,
        )
        .ok()?;
        if !(20..=1000).contains(&mode.dmDisplayFrequency) {
            return Err(E_FAIL.into());
        }
        Ok(DisplayMode {
            monitor: monitor.0 as isize,
            width: mode.dmPelsWidth,
            height: mode.dmPelsHeight,
            hz: mode.dmDisplayFrequency,
        })
    }
}
pub fn timing() -> Result<(f64, u64, u64, u64, f64)> {
    use windows::Win32::{Graphics::Dwm::*, System::Threading::GetSystemTimes};
    let mut timing = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    let (mut idle, mut kernel, mut user) = Default::default();
    // SAFETY: size-tagged DWM record and three writable FILETIMEs.
    unsafe {
        DwmGetCompositionTimingInfo(HWND::default(), &mut timing)?;
        GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user))?;
    }
    let ticks = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    let hz = timing.rateRefresh.uiNumerator as f64 / timing.rateRefresh.uiDenominator as f64;
    if !(20.0..=1000.).contains(&hz) {
        return Err(E_FAIL.into());
    }
    Ok((
        hz,
        timing.cFramesDropped,
        ticks(idle),
        ticks(kernel) + ticks(user),
        {
            let mut freq = 0;
            // SAFETY: writable QPC frequency and a copied DWM timing record.
            unsafe {
                windows::Win32::System::Performance::QueryPerformanceFrequency(&mut freq)?;
            }
            let interval = timing.qpcRefreshPeriod as f64 * 10_000_000. / freq as f64;
            if !(10000.0..=500000.0).contains(&interval) {
                return Err(E_FAIL.into());
            }
            interval
        },
    ))
}
pub fn plate(ui: &Ui, kind: Kind) -> Result<Node> {
    let plate = Node::leaf(
        192,
        48,
        Paint::Rect {
            argb: 0x99121a32,
            radius: 12.,
            border: Some(0x80ffffff),
        },
    )?;
    let block = Node::leaf(
        24,
        24,
        Paint::Rect {
            argb: 0xff35d6b1,
            radius: 8.,
            border: None,
        },
    )?;
    let icon = Node::leaf(
        8,
        8,
        Paint::Image {
            width: 2,
            height: 2,
            bgra: [70, 52, 18, 255].repeat(4).into(),
        },
    )?;
    let mark = Node::group(Flow::Stack, 0, 0, Align::Center, vec![block, icon])?;
    let label = ui.label(
        &format!("Glass   /   {kind:?}"),
        15.,
        600,
        132,
        false,
        0xffffffff,
    )?;
    let row = Node::group(Flow::Row, 0, 12, Align::Center, vec![mark, label])?;
    let tree = Node::group(Flow::Stack, 0, 0, Align::Center, vec![plate, row])?;
    Ok(tree)
}
pub const VIEW: usize = 1000;
pub const CONTENT: usize = 1001;
pub fn panel(ui: &Ui) -> Result<Node> {
    controls(ui, false)
}
pub fn controls(ui: &Ui, picture: bool) -> Result<Node> {
    let label = |s: &str, sz| ui.label(s, sz, 500, 364, false, 0xffffffff);
    let mut rows = vec![];
    for i in 1..=48 {
        let plate = Node::leaf(
            368,
            36,
            Paint::Rect {
                argb: if i % 2 == 1 { 0xff26394a } else { 0xff203040 },
                radius: 7.,
                border: None,
            },
        )?;
        let name = label(&format!("Sample row  {i:02}"), 15.)?;
        rows.push(Node::group(
            Flow::Stack,
            0,
            0,
            Align::Center,
            vec![plate, name],
        )?);
    }
    let list = Node::group(Flow::Column, 0, 4, Align::Start, rows)?
        .keyed(CONTENT)
        .viewport(236)?
        .keyed(VIEW)
        .accessible("Sample rows", Role::List);
    let mut layout = Node::group(
        Flow::Column,
        16,
        8,
        Align::Start,
        vec![
            Node::group(
                Flow::Stack,
                0,
                0,
                Align::Start,
                vec![
                    label("Click the field below to type", 16.)?.keyed(1002),
                    ui.label(
                        "TEXT ACTIVE  /  Tab goes to list",
                        16.,
                        700,
                        368,
                        false,
                        0xff82ffc8,
                    )?
                    .keyed(1003),
                    ui.label(
                        "LIST ACTIVE  /  Tab goes to text",
                        16.,
                        700,
                        368,
                        false,
                        0xff98daff,
                    )?
                    .keyed(1004),
                ],
            )?,
            Node::leaf(368, 34, Paint::Empty)?.keyed(1005),
            list,
            label("Tab: focus    F2: slide    F3: redraw    Esc: close", 13.)?,
        ],
    )?;
    if picture {
        layout.children[0].children.truncate(1);
        let list = &mut layout.children[2].children[0];
        list.children.truncate(6);
        list.height = 236;
        layout.children[1].paint = Paint::Rect {
            argb: 0xff1c293b,
            radius: 3.,
            border: None,
        };
    }
    let (w, h) = layout.size();
    Node::group(
        Flow::Stack,
        0,
        0,
        Align::Start,
        vec![
            Node::leaf(
                w,
                h,
                Paint::Rect {
                    argb: 0xee101d2c,
                    radius: 12.,
                    border: None,
                },
            )?
            .keyed(1),
            layout,
        ],
    )
}

pub fn png(path: &std::path::Path, w: u32, h: u32, mut pixels: Vec<u8>) -> Result<()> {
    use windows::Win32::{Graphics::Imaging::*, System::Com::*};
    if w == 0 || h == 0 || w > 8192 || h > 8192 || pixels.len() != (w * h * 4) as usize {
        return Err(E_INVALIDARG.into());
    }
    for p in pixels.as_chunks_mut::<4>().0 {
        let alpha = p[3] as u16;
        if alpha > 0 {
            for c in &mut p[..3] {
                *c = (((*c as u16) * 255 + alpha / 2) / alpha.max(1)).min(255) as u8
            }
        }
    }
    let name = windows::core::HSTRING::from(path.as_os_str());
    // SAFETY: COM initialized by Ui, terminated filename, checked BGRA dimensions and stride.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(&name, GENERIC_WRITE.0)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or(E_FAIL)?;
        frame.Initialize(None)?;
        frame.SetSize(w, h)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;
        if format != GUID_WICPixelFormat32bppBGRA {
            return Err(E_FAIL.into());
        }
        frame.WritePixels(h, w * 4, &pixels)?;
        frame.Commit()?;
        encoder.Commit()
    }
}
pub fn validate(node: &Node) -> Result<()> {
    if let Paint::Text { layout, .. } = &node.paint {
        use windows::Win32::Graphics::DirectWrite::*;
        let mut m = DWRITE_TEXT_METRICS::default();
        let mut lines = [DWRITE_LINE_METRICS::default()];
        let mut count = 0;
        // SAFETY: owned layout with caller-owned metric outputs. Expect single-line fixtures.
        unsafe {
            layout.GetMetrics(&mut m)?;
            layout.GetLineMetrics(Some(&mut lines), &mut count)?;
        }
        if count != 1
            || lines[0].isTrimmed.as_bool()
            || m.widthIncludingTrailingWhitespace > node.width as f32
            || m.height > node.height as f32
        {
            return Err(E_FAIL.into());
        }
    }
    for child in &node.children {
        if child.x + child.width > node.width || child.y + child.height > node.height {
            return Err(E_FAIL.into());
        }
        validate(child)?
    }
    Ok(())
}

/// Numeric counters only. Opening the bar proof requires no desktop capture.
pub fn presentation_counts() -> Result<(u64, u64)> {
    use windows::Win32::Graphics::Dwm::*;
    let mut t = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    // SAFETY: caller-owned initialized timing record.
    unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut t)? };
    Ok((t.cFramesMissed, t.cFramesDropped))
}
/// DWM's own refresh and composed-frame counters (no capture involved). While a
/// compositor animation runs DWM composes once per refresh; fewer composed frames
/// than refreshes means DWM or the GPU really fell behind, not a capture artefact.
pub fn composition_counts() -> Result<(u64, u64)> {
    use windows::Win32::Graphics::Dwm::*;
    let mut t = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    // SAFETY: caller-owned initialized timing record.
    unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut t)? };
    Ok((t.cRefresh, t.cFrame))
}
pub fn last_input() -> Result<u32> {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let mut t = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: reads only the most recent event tick. No key or device contents.
    unsafe { GetLastInputInfo(&mut t).ok()? };
    Ok(t.dwTime)
}
#[derive(Clone, Copy)]
pub enum Gesture {
    Hover,
    Press,
    Release,
    Leave,
}
pub fn post_fixture(host: &Host, gesture: Gesture, x: u32, y: u32) -> Result<()> {
    use windows::Win32::System::Threading::GetCurrentThreadId;
    let hwnd = host.hwnd();
    if x > 8192 || y > 8192 {
        return Err(E_INVALIDARG.into());
    }
    let msg = match gesture {
        Gesture::Hover => WM_MOUSEMOVE,
        Gesture::Press => WM_LBUTTONDOWN,
        Gesture::Release => WM_LBUTTONUP,
        Gesture::Leave => 0x02a3,
    };
    // SAFETY: only a supplied, live Host on this STA. No global input or cursor movement.
    unsafe {
        if GetWindowThreadProcessId(hwnd, None) != GetCurrentThreadId() {
            return Err(E_INVALIDARG.into());
        }
        PostMessageW(
            Some(hwnd),
            msg,
            WPARAM(usize::from(matches!(gesture, Gesture::Press))),
            LPARAM((x | y << 16) as isize),
        )
    }
}
impl Observer {
    /// Save a single narrow own-window WGC frame. Never create an item for the desktop.
    pub fn save_bar(&mut self, path: &std::path::Path) -> Result<bool> {
        self.inspect_bar(path, |_, _, _| {})
    }
    #[cfg(test)]
    pub(crate) fn inspect_press(&mut self, inspect: impl FnOnce(u32, u32, &[u8])) -> Result<bool> {
        self.inspect(None, 256, inspect)
    }
    pub fn inspect_bar(
        &mut self,
        path: &std::path::Path,
        inspect: impl FnOnce(u32, u32, &[u8]),
    ) -> Result<bool> {
        self.inspect(Some(path), 256, inspect)
    }
    /// Every frame of a window of any height, also one that is all but clear (a fade).
    pub fn inspect_fading(
        &mut self,
        path: Option<&std::path::Path>,
        inspect: impl FnOnce(u32, u32, &[u8]),
    ) -> Result<bool> {
        self.inspect(path, 4096, inspect)
    }
    pub fn save_fixture(&mut self, path: &std::path::Path) -> Result<bool> {
        self.inspect_fixture(Some(path), |_, _, _| {})
    }
    /// Inspect the full synthetic window, optionally saving the exact frame checked.
    pub fn inspect_fixture(
        &mut self,
        path: Option<&std::path::Path>,
        inspect: impl FnOnce(u32, u32, &[u8]),
    ) -> Result<bool> {
        self.inspect(path, 2048, inspect)
    }
    pub(crate) fn inspect(
        &mut self,
        path: Option<&std::path::Path>,
        max_height: u32,
        inspect: impl FnOnce(u32, u32, &[u8]),
    ) -> Result<bool> {
        let frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => frame,
            Err(e) if e.code().0 == 0 => return Ok(false),
            Err(e) => return Err(e),
        };
        // SAFETY: copy a bounds-checked BGRA resource, respecting mapped row pitch.
        unsafe {
            let src: ID3D11Texture2D = frame
                .Surface()?
                .cast::<IDirect3DDxgiInterfaceAccess>()?
                .GetInterface()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            src.GetDesc(&mut d);
            let size = frame.ContentSize()?;
            if d.Width == 0
                || d.Height == 0
                || d.Width > 8192
                || d.Height > max_height
                || size.Width as u32 != d.Width
                || size.Height as u32 != d.Height
                || d.MipLevels != 1
                || d.ArraySize != 1
                || d.SampleDesc.Count != 1
                || d.Format != Common::DXGI_FORMAT_B8G8R8A8_UNORM
            {
                return Err(E_INVALIDARG.into());
            }
            d.Usage = D3D11_USAGE_STAGING;
            d.BindFlags = 0;
            d.MiscFlags = 0;
            d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut tex = None;
            self.gpu.CreateTexture2D(&d, None, Some(&mut tex))?;
            let tex = tex.ok_or(E_FAIL)?;
            let ctx = self.gpu.GetImmediateContext()?;
            ctx.CopyResource(&tex, &src);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            let mut pixels = Vec::with_capacity((d.Width * d.Height * 4) as usize);
            ctx.Map(&tex, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            if !m.pData.is_null() && m.RowPitch >= d.Width * 4 {
                for y in 0..d.Height {
                    let ptr = m.pData.cast::<u8>().add(y as usize * m.RowPitch as usize);
                    pixels.extend_from_slice(std::slice::from_raw_parts(ptr, d.Width as usize * 4));
                }
            }
            ctx.Unmap(&tex, 0);
            if max_height == 2048
                && !pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|px| px[3] > 240 && px[0] > 100)
            {
                return Ok(false);
            }
            inspect(d.Width, d.Height, &pixels);
            if let Some(path) = path {
                png(path, d.Width, d.Height, pixels)?;
            }
            Ok(true)
        }
    }
}

/// Only post navigation messages to our own active fixture.
pub fn menu_key(host: &Host, key: u16) -> Result<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetFocus, VIRTUAL_KEY, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_TAB,
    };
    // SAFETY: same STA focus comparison, no global input.
    unsafe {
        if !matches!(VIRTUAL_KEY(key), VK_TAB | VK_DOWN | VK_RETURN | VK_ESCAPE)
            || GetFocus() != host.hwnd()
        {
            return Err(E_INVALIDARG.into());
        }
        PostMessageW(
            Some(host.hwnd()),
            WM_KEYDOWN,
            WPARAM(key as usize),
            LPARAM(1),
        )
    }
}

/// Return a comparison only. No foreground identity is retained in diagnostics.
pub fn owns_focus(host: &Host) -> bool {
    // SAFETY: compare two borrowed handles on the UI thread.
    unsafe { GetForegroundWindow() == host.hwnd() }
}
pub fn failure_code(e: &(dyn std::error::Error + 'static)) -> Option<i32> {
    e.downcast_ref::<windows::core::Error>().map(|x| x.code().0)
}

/// A view's targets that would get no press: neither the engine's default (`Host::feedback`)
/// nor the surface's own. `own` lists the layers the surface presses itself at run time.
/// Mounts the view on a hidden host; a surface audit asserts what is left is a region.
pub fn press_gaps(ui: &Ui, tree: &Node, targets: &[usize], own: &[usize]) -> Result<Vec<usize>> {
    let host = ui.host(Kind::Popup, tree, 100, false)?;
    for &id in own {
        host.anchored(id, [0.5; 2])?;
    }
    Ok(targets
        .iter()
        .copied()
        .filter(|&id| host.feedback(id) == crate::Feedback::None)
        .collect())
}

/// Bright or dark diagonal stripes (packed BGRA): refraction and blur show as bent or soft edges.
pub fn stripes(bright: bool, width: u32, height: u32) -> Vec<u8> {
    let colours: [[u8; 3]; 4] = if bright {
        [
            [255, 214, 92],
            [92, 190, 255],
            [255, 120, 160],
            [250, 250, 250],
        ]
    } else {
        [[40, 60, 150], [150, 40, 110], [20, 120, 120], [12, 14, 24]]
    };
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let [r, g, b] = colours[((x + y) / 22 % 4) as usize];
            bgra.extend([b, g, r, 255]);
        }
    }
    bgra
}
/// One panel over made-up stripes at 200 %, light and dark: without and with the still
/// sample (a live surface takes none). Real compositor glass from a hidden
/// host's own visuals: nothing is shown and no screen is read. `ui` must be `new_proof`;
/// `build(bright)` returns the panel and names its surface with `tint::draw_as`.
pub fn lens_pictures<E: From<windows::core::Error>>(
    ui: &Ui,
    panel: &str,
    mut build: impl FnMut(bool) -> std::result::Result<Node, E>,
) -> std::result::Result<Vec<String>, E> {
    use glass_sys::tint;
    use std::time::{Duration, Instant};
    let dir = std::env::var_os("GLASS_LENS_PICTURES")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| {
            windows::core::Error::new(E_INVALIDARG, "set GLASS_LENS_PICTURES=<folder>")
        })?;
    std::fs::create_dir_all(&dir).map_err(windows::core::Error::from)?;
    tint::force_liquid(Some(100));
    let pump = |host: &Host| -> Result<()> {
        Input::pump(&mut [])?;
        Input::wait(host, Duration::from_millis(12))
    };
    let mut saved = Vec::new();
    for (bright, tone) in [(true, "light"), (false, "dark")] {
        for variant in ["off", "rim"] {
            let strength = if variant == "off" { 0 } else { 75 };
            tint::force_lens(Some((strength, strength > 0)));
            let tree = build(bright)?;
            let (w, h) = tree.size();
            let (w, h) = (w + 48, h + 48);
            let wall = stripes(bright, w * 2, h * 2);
            let back = Node::leaf(
                w,
                h,
                Paint::Image {
                    width: w * 2,
                    height: h * 2,
                    bgra: wall.clone().into(),
                },
            )?;
            let scene = Node::leaf(w, h, Paint::Empty)?
                .transparent()
                .with_children(vec![(0, 0, back), (24, 24, tree)])?;
            let host = ui.host(Kind::Bar, &scene, 200, false)?;
            if strength > 0 {
                host.proof_lens(&wall, [w * 2, h * 2])?;
            }
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(300) {
                pump(&host)?;
            }
            let name = format!("{panel}-{tone}-{variant}.png");
            let path = dir.join(&name);
            let mut observer = Observer::proof(&host)?;
            // No flat fallback: a D2D render shows neither the blur nor the lens.
            loop {
                pump(&host)?;
                if observer.save_fixture(&path)? {
                    break;
                }
                if start.elapsed() > Duration::from_secs(5) {
                    return Err(windows::core::Error::new(E_FAIL, "no frame").into());
                }
            }
            saved.push(name);
        }
    }
    tint::force_lens(None);
    tint::force_liquid(None);
    Ok(saved)
}
