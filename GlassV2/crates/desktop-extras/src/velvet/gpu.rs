use super::scene::Scene;
use std::path::Path;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
            Imaging::*,
        },
        System::Com::*,
    },
    core::{HSTRING, Result},
};
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
const ONE: DXGI_SAMPLE_DESC = DXGI_SAMPLE_DESC {
    Count: 1,
    Quality: 0,
};
/// The place in [`Uniform`] of how much a pass over the scene shows.
pub(super) const STRENGTH: usize = 21;
fn upload_rows(width: u32, height: u32) -> u32 {
    height.min(1_048_576 / (4 * width))
}
#[test]
fn velvet_upload_is_bounded_at_double_scale() {
    for (w, h) in [(3201, 1800), (8192, 1464), (64, 64)] {
        let rows = upload_rows(w, h);
        assert!(rows > 0 && rows <= h && w * rows * 4 <= 1_048_576);
    }
}
/// One scene's numbers, the `Scene` buffer of `scenes.hlsl`. Velvet's own shader reads the
/// first twelve with its own meaning.
pub(super) type Uniform = [f32; 24];
/// Where the Velvet art or the Windows picture comes from.
pub(super) struct Gpu {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    swap: Option<IDXGISwapChain>,
    target: Option<ID3D11RenderTargetView>,
    /// What `target` draws into: the back buffer, or its own texture without a window.
    canvas: Option<ID3D11Texture2D>,
    params: ID3D11Buffer,
    blend: ID3D11BlendState,
    wet: ID3D11PixelShader,
    fade: ID3D11PixelShader,
    shader: Option<ID3D11PixelShader>,
    views: [Option<ID3D11ShaderResourceView>; 4],
    /// The screen the picture fills, physical px.
    screen: [u32; 2],
    /// What is drawn: the screen, or half of it.
    size: [u32; 2],
    pub(super) scene: Scene,
    pub(super) fit: [f32; 2],
    /// The frame before a change, while it fades.
    old: Option<ID3D11ShaderResourceView>,
    last: Uniform,
}
/// What lies over the scene in the same frame.
#[derive(Clone, Copy, Default)]
pub(super) struct Over {
    /// The weather's numbers, when something falls.
    pub(super) wet: Option<Uniform>,
    /// How much of the frame before still shows, 0 = none (and it is freed).
    pub(super) fade: f32,
}
impl Gpu {
    /// `hwnd` None: draws off screen (`still`). `path`: the picture of a scene that has one.
    pub(super) fn new(
        hwnd: Option<HWND>,
        width: u32,
        height: u32,
        scene: Scene,
        path: Option<&Path>,
    ) -> Result<Self> {
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: COM is initialized on this worker. All descriptors and bytecode are local and
        // all outputs checked.
        unsafe {
            // The low-power adapter, as glass-ui asks: a wallpaper must not wake the big one.
            let adapter: IDXGIAdapter = CreateDXGIFactory1::<IDXGIFactory6>()?
                .EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)?;
            let (mut swap, mut dev, mut ctx) = (None, None, None);
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            let levels = [D3D_FEATURE_LEVEL_11_0];
            if let Some(hwnd) = hwnd {
                let desc = DXGI_SWAP_CHAIN_DESC {
                    BufferDesc: DXGI_MODE_DESC {
                        Width: width,
                        Height: height,
                        Format: FORMAT,
                        ..Default::default()
                    },
                    SampleDesc: ONE,
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: 2,
                    OutputWindow: hwnd,
                    Windowed: true.into(),
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    ..Default::default()
                };
                D3D11CreateDeviceAndSwapChain(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    flags,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&desc),
                    Some(&mut swap),
                    Some(&mut dev),
                    None,
                    Some(&mut ctx),
                )?;
            } else {
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    flags,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut dev),
                    None,
                    Some(&mut ctx),
                )?;
            }
            let (dev, ctx) = (dev.ok_or(E_FAIL)?, ctx.ok_or(E_FAIL)?);
            let mut sampler = None;
            dev.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    MaxAnisotropy: 1,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;
            ctx.PSSetSamplers(0, Some(&[sampler]));
            let (mut vs, mut wet, mut fade, mut params, mut blend) = (None, None, None, None, None);
            dev.CreateVertexShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/vs")),
                None,
                Some(&mut vs),
            )?;
            dev.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/ps_wet")),
                None,
                Some(&mut wet),
            )?;
            dev.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/ps_fade")),
                None,
                Some(&mut fade),
            )?;
            dev.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<Uniform>() as u32,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut params),
            )?;
            // Premultiplied "over".
            let mut over = D3D11_BLEND_DESC::default();
            over.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            dev.CreateBlendState(&over, Some(&mut blend))?;
            let params = params.ok_or(E_FAIL)?;
            ctx.PSSetConstantBuffers(0, Some(&[Some(params.clone())]));
            ctx.VSSetShader(vs.as_ref(), None);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let mut gpu = Self {
                dev,
                ctx,
                swap,
                target: None,
                canvas: None,
                params,
                blend: blend.ok_or(E_FAIL)?,
                wet: wet.ok_or(E_FAIL)?,
                fade: fade.ok_or(E_FAIL)?,
                shader: None,
                views: [None, None, None, None],
                screen: [width, height],
                size: [0, 0],
                scene,
                fit: [1., 1.],
                old: None,
                last: [0.; 24],
            };
            gpu.set_scene(scene, path)?;
            Ok(gpu)
        }
    }
    /// Loads a scene's shader, picture and size. The device stays.
    pub(super) fn set_scene(&mut self, scene: Scene, path: Option<&Path>) -> Result<()> {
        // (off screen there is nothing to stretch a half size picture)
        let half = scene.half_size() && self.swap.is_some();
        let size = self.screen.map(|v| if half { v.div_ceil(2) } else { v });
        if size != self.size {
            // SAFETY: every reference to the old back buffer is let go before the resize.
            unsafe {
                self.ctx.OMSetRenderTargets(None, None);
                (self.target, self.canvas) = (None, None);
                let canvas: ID3D11Texture2D = match &self.swap {
                    Some(swap) => {
                        if self.size != [0, 0] {
                            swap.ResizeBuffers(
                                0,
                                size[0],
                                size[1],
                                DXGI_FORMAT_UNKNOWN,
                                DXGI_SWAP_CHAIN_FLAG(0),
                            )?;
                        }
                        swap.GetBuffer(0)?
                    }
                    None => self.texture(size, FORMAT, D3D11_BIND_RENDER_TARGET, 1)?,
                };
                let mut target = None;
                self.dev
                    .CreateRenderTargetView(&canvas, None, Some(&mut target))?;
                (self.target, self.canvas, self.size) = (target, Some(canvas), size);
            }
        }
        self.views = [None, None, None, None];
        self.fit = [1., 1.];
        let mut shader = None;
        // SAFETY: bytecode built by build.rs, a checked output.
        unsafe {
            self.dev
                .CreatePixelShader(scene.ps(), None, Some(&mut shader))?
        };
        self.shader = shader;
        self.scene = scene;
        if scene == Scene::Velvet || scene.photo() {
            self.picture(path.ok_or(E_INVALIDARG)?, scene)?;
        }
        Ok(())
    }
    fn texture(
        &self,
        [width, height]: [u32; 2],
        format: DXGI_FORMAT,
        bind: D3D11_BIND_FLAG,
        mips: u32,
    ) -> Result<ID3D11Texture2D> {
        let mut out = None;
        // SAFETY: a local descriptor and a checked output.
        unsafe {
            self.dev.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: width,
                    Height: height,
                    MipLevels: mips,
                    ArraySize: 1,
                    Format: format,
                    SampleDesc: ONE,
                    BindFlags: bind.0 as u32,
                    MiscFlags: if mips == 0 {
                        D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32
                    } else {
                        0
                    },
                    ..Default::default()
                },
                None,
                Some(&mut out),
            )?;
        }
        out.ok_or(E_FAIL.into())
    }
    fn view(&self, texture: &ID3D11Texture2D) -> Result<Option<ID3D11ShaderResourceView>> {
        let mut view = None;
        // SAFETY: our own texture, a checked output.
        unsafe {
            self.dev
                .CreateShaderResourceView(texture, None, Some(&mut view))?;
        }
        Ok(view)
    }
    /// Decodes the Velvet art (or the built-in one) or the Windows picture, no larger than the
    /// screen needs.
    fn picture(&mut self, path: &Path, scene: Scene) -> Result<()> {
        // SAFETY: COM is initialized on this worker. WIC writes exactly stride * height bytes.
        unsafe {
            let [width, height] = self.screen;
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            const ART: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/velvet.jpg"));
            let decoder = if scene == Scene::Velvet && !path.exists() && !ART.is_empty() {
                let stream =
                    windows::Win32::UI::Shell::SHCreateMemStream(Some(ART)).ok_or(E_FAIL)?;
                factory.CreateDecoderFromStream(
                    &stream,
                    std::ptr::null(),
                    WICDecodeMetadataCacheOnDemand,
                )?
            } else {
                factory.CreateDecoderFromFilename(
                    &HSTRING::from(path.as_os_str()),
                    None,
                    GENERIC_READ,
                    WICDecodeMetadataCacheOnDemand,
                )?
            };
            let frame = decoder.GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            if w < 64 || h < 64 || w > 16384 || h > 16384 {
                return Err(E_INVALIDARG.into());
            }
            let ratio = (width as f32 / w as f32)
                .max(height as f32 / h as f32)
                .min(1.);
            let (tw, th) = (
                (w as f32 * ratio).ceil() as u32,
                (h as f32 * ratio).ceil() as u32,
            );
            if u64::from(tw) * u64::from(th) > 12_000_000 {
                return Err(E_INVALIDARG.into());
            }
            let scale = factory.CreateBitmapScaler()?;
            scale.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant)?;
            let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &scale)?;
            let velvet = scene == Scene::Velvet;
            let bind = if velvet {
                D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET
            } else {
                D3D11_BIND_SHADER_RESOURCE
            };
            let texture = self.texture([tw, th], FORMAT, bind, u32::from(!velvet))?;
            // Decode sequentially into one reusable band. UpdateSubresource on
            // this immediate context has consumed the supplied bytes on return.
            let rows = upload_rows(tw, th);
            let mut data = vec![0u8; (tw * rows * 4) as usize];
            for top in (0..th).step_by(rows as usize) {
                let bottom = (top + rows).min(th);
                let rect = WICRect {
                    X: 0,
                    Y: top as i32,
                    Width: tw as i32,
                    Height: (bottom - top) as i32,
                };
                source.CopyPixels(
                    &rect,
                    tw * 4,
                    &mut data[..(tw * (bottom - top) * 4) as usize],
                )?;
                let band = D3D11_BOX {
                    left: 0,
                    top,
                    front: 0,
                    right: tw,
                    bottom,
                    back: 1,
                };
                self.ctx.UpdateSubresource(
                    &texture,
                    0,
                    Some(&band),
                    data.as_ptr().cast(),
                    tw * 4,
                    0,
                );
            }
            drop((data, source, scale, frame, decoder, factory));
            let a = (width as f32 / height as f32) / (w as f32 / h as f32);
            self.fit = [a.min(1.), (1. / a).min(1.)];
            let srv = self.view(&texture)?;
            if !velvet {
                self.views[0] = srv;
                return Ok(());
            }
            self.ctx.GenerateMips(srv.as_ref().ok_or(E_FAIL)?);
            // The shader reads LOD 0 and 6.6 only. Preserve hardware filtering
            // exactly, then release intermediate mip levels after upload.
            let keep = |first: u32, count: u32| -> Result<_> {
                let dst = self.texture(
                    [(tw >> first).max(1), (th >> first).max(1)],
                    FORMAT,
                    D3D11_BIND_SHADER_RESOURCE,
                    count,
                )?;
                for i in 0..count {
                    self.ctx
                        .CopySubresourceRegion(&dst, i, 0, 0, 0, &texture, i + first, None);
                }
                self.view(&dst)
            };
            let levels = tw.max(th).ilog2() + 1;
            let views = [keep(0, 1)?, keep(6, (levels - 6).min(2))?];
            [self.views[0], self.views[1]] = views;
            Ok(())
        }
    }
    /// One plain texture from memory in slot `slot`: `bytes` a pixel, rows packed.
    pub(super) fn upload(
        &mut self,
        slot: usize,
        size: [u32; 2],
        format: DXGI_FORMAT,
        data: &[u8],
        mips: bool,
    ) -> Result<()> {
        let [w, h] = size;
        let bytes: u32 = match format {
            DXGI_FORMAT_R8_UNORM => 1,
            DXGI_FORMAT_R8G8_UNORM => 2,
            _ => 4,
        };
        if w == 0 || h == 0 || data.len() as u64 != u64::from(w) * u64::from(h) * u64::from(bytes) {
            return Err(E_INVALIDARG.into());
        }
        let bind = if mips {
            D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET
        } else {
            D3D11_BIND_SHADER_RESOURCE
        };
        let texture = self.texture(size, format, bind, u32::from(!mips))?;
        // SAFETY: the length was checked against the texture's size above.
        unsafe {
            self.ctx
                .UpdateSubresource(&texture, 0, None, data.as_ptr().cast(), w * bytes, 0);
        }
        let view = self.view(&texture)?;
        if mips {
            // SAFETY: a view of a texture made for it.
            unsafe { self.ctx.GenerateMips(view.as_ref().ok_or(E_FAIL)?) };
        }
        self.views[slot] = view;
        Ok(())
    }
    /// Keeps the frame last drawn, to fade it out over what comes next.
    pub(super) fn keep_old(&mut self) -> Result<()> {
        if self.shader.is_none() {
            return Ok(());
        }
        let texture = self.texture(
            self.size,
            FORMAT,
            D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET,
            1,
        )?;
        let mut target = None;
        // SAFETY: our own texture, a checked output.
        unsafe {
            self.dev
                .CreateRenderTargetView(&texture, None, Some(&mut target))?;
        }
        self.pass(&target, self.size, self.shader.as_ref(), &self.last, false);
        self.old = self.view(&texture)?;
        Ok(())
    }
    // After texture upload settles or on entry to a stationary frame.
    pub(super) fn trim(&self) {
        use windows::core::Interface;
        // SAFETY: this worker exclusively owns the device. Trim preserves bound textures.
        unsafe {
            if let Ok(dev) = self.dev.cast::<IDXGIDevice3>() {
                dev.Trim();
            }
        }
    }
    /// `sync`: screen refreshes to wait for (1, or 2 and 4 to pace the depth spring).
    pub(super) fn draw(&mut self, constants: Uniform, over: Over, sync: u32) -> Result<()> {
        self.render(constants, over);
        match &self.swap {
            // SAFETY: swap chain belongs to this worker.
            Some(swap) => unsafe { swap.Present(sync, DXGI_PRESENT(0)).ok() },
            None => Ok(()),
        }
    }
    fn render(&mut self, constants: Uniform, over: Over) {
        self.last = constants;
        let size = self.size;
        self.pass(&self.target, size, self.shader.as_ref(), &constants, false);
        if let Some(wet) = over.wet {
            self.pass(&self.target, size, Some(&self.wet), &wet, true);
        }
        if over.fade <= 0. {
            self.old = None;
        } else if self.old.is_some() {
            let mut fade = [0.; 24];
            fade[STRENGTH] = over.fade.min(1.);
            // SAFETY: the old frame takes slot 0 for this one pass; `pass` binds its own again.
            unsafe {
                self.ctx
                    .PSSetShaderResources(0, Some(std::slice::from_ref(&self.old)));
            }
            self.draw_with(&self.target, size, &self.fade, &fade, true);
        }
    }
    fn pass(
        &self,
        target: &Option<ID3D11RenderTargetView>,
        size: [u32; 2],
        shader: Option<&ID3D11PixelShader>,
        constants: &Uniform,
        blended: bool,
    ) {
        // SAFETY: retained views of this device.
        unsafe { self.ctx.PSSetShaderResources(0, Some(&self.views)) };
        if let Some(shader) = shader {
            self.draw_with(target, size, shader, constants, blended);
        }
    }
    fn draw_with(
        &self,
        target: &Option<ID3D11RenderTargetView>,
        [w, h]: [u32; 2],
        shader: &ID3D11PixelShader,
        constants: &Uniform,
        blended: bool,
    ) {
        // SAFETY: retained context, a buffer of the uniform's size and our own target.
        unsafe {
            self.ctx
                .UpdateSubresource(&self.params, 0, None, constants.as_ptr().cast(), 0, 0);
            self.ctx
                .OMSetRenderTargets(Some(std::slice::from_ref(target)), None);
            self.ctx
                .OMSetBlendState(blended.then_some(&self.blend), None, u32::MAX);
            self.ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: w as f32,
                Height: h as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            self.ctx.PSSetShader(shader, None);
            self.ctx.Draw(3, 0);
        }
    }
    /// Size of what is drawn.
    pub(super) fn size(&self) -> [u32; 2] {
        self.size
    }
    /// The frame last drawn, packed BGRA. Read before `Present` on a window.
    pub(super) fn pixels(&self) -> Result<Vec<u8>> {
        let src = self.canvas.as_ref().ok_or(E_FAIL)?;
        // SAFETY: read only our own BGRA render target through a staging copy.
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            src.GetDesc(&mut d);
            d.Usage = D3D11_USAGE_STAGING;
            d.BindFlags = 0;
            d.MiscFlags = 0;
            d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut stage = None;
            self.dev.CreateTexture2D(&d, None, Some(&mut stage))?;
            let stage = stage.ok_or(E_FAIL)?;
            self.ctx.CopyResource(&stage, src);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&stage, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let mut out = Vec::with_capacity((d.Width * d.Height * 4) as usize);
            for row in 0..d.Height {
                out.extend_from_slice(std::slice::from_raw_parts(
                    map.pData.cast::<u8>().add((row * map.RowPitch) as usize),
                    d.Width as usize * 4,
                ));
            }
            self.ctx.Unmap(&stage, 0);
            Ok(out)
        }
    }
}
#[cfg(test)]
impl Gpu {
    pub(super) fn usage(&self) -> Result<(u64, u64)> {
        use windows::core::Interface;
        // SAFETY: device remains live here.
        let a = unsafe { self.dev.cast::<IDXGIDevice>()?.GetAdapter()?.cast()? };
        glass_sys::gpu_bytes(&a)
    }
}
#[test]
#[ignore = "requires local wallpaper and hardware D3D11"]
fn velvet_native_pixels() -> crate::Result<()> {
    use super::State;
    use std::time::{Duration, Instant};
    assert!(!glass_sys::desktop::game_holds_screen());
    let _worker = glass_sys::status::Worker::new()?;
    let settings = glass_core::shared()?;
    let dir = std::path::PathBuf::from(std::env::var_os("VELVET_PROOF").ok_or("proof")?);
    let path = std::path::PathBuf::from(std::env::var_os("VELVET_IMAGE").ok_or("image")?);
    let (w, h) = (2880u32, 1800u32);
    // SAFETY: an invisible nonactivating target created and destroyed by this test alone.
    let hwnd = unsafe {
        use windows::Win32::UI::WindowsAndMessaging::*;
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            windows::core::w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            w as i32,
            h as i32,
            None,
            None,
            None,
            None,
        )?
    };
    let _owner = super::host::Owned(hwnd);
    let start = Instant::now();
    let initial = glass_sys::sample()?.resident;
    let mut gpu = Gpu::new(Some(hwnd), w, h, Scene::Velvet, Some(&path))?;
    let mut s = State::read(&settings, glass_sys::status::power().ok().as_ref());
    let after = glass_sys::sample()?.resident;
    eprintln!(
        "velvet init_ms={} resident_delta={} motion={}",
        start.elapsed().as_millis(),
        after.saturating_sub(initial),
        s.amp
    );
    for (label, time) in [
        ("current", None),
        ("night", Some(0.)),
        ("dawn", Some(6.)),
        ("day", Some(11.)),
        ("moving", Some(11.)),
    ] {
        if std::env::var_os("VELVET_TIMING_ONLY").is_some() {
            continue;
        }
        if let Some(at) = time {
            s.solar = super::daylight_curve(at, 6., 18.)
        }
        gpu.render(
            s.velvet(if label == "moving" { 8. } else { 0. }, 1., gpu.fit),
            Over::default(),
        );
        let px = gpu.pixels()?;
        let corner = &px[160..163];
        eprintln!("velvet {label} corner={corner:?}");
        if label == "night" {
            assert!(corner.iter().all(|&v| v <= 1))
        }
        if label == "day" {
            assert!(corner.iter().all(|&v| v > 120))
        }
        // Just inside twilight the general palette must match both fast paths
        // to within one output code, at the same wave phase and solar angle.
        if matches!(label, "day" | "night") {
            let mut twilight = s;
            twilight.solar.night = if label == "day" {
                f32::EPSILON
            } else {
                1. - f32::EPSILON
            };
            gpu.render(twilight.velvet(0., 1., gpu.fit), Over::default());
            let reference = gpu.pixels()?;
            assert!(px.iter().zip(reference).all(|(a, b)| a.abs_diff(b) <= 1));
        }
        glass_ui::diagnostics::png(&dir.join(format!("{label}.png")), w, h, px)?;
    }
    let before = glass_sys::sample()?;
    let mut gaps = Vec::with_capacity(121);
    let mut next = Instant::now();
    for i in 0..121 {
        if i % 30 == 0 {
            assert!(!glass_sys::desktop::game_holds_screen())
        }
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        let at = Instant::now();
        gpu.draw(s.velvet(i as f32 / 30., 1., gpu.fit), Over::default(), 1)?;
        if i == 30 {
            gpu.trim();
        }
        gaps.push(at.elapsed().as_micros());
        next += Duration::from_secs_f64(1. / 30.);
    }
    let sample = glass_sys::sample()?;
    eprintln!(
        "velvet cpu_ms={} ws_private={} gpu_bytes={:?}",
        (sample.cpu - before.cpu).as_millis(),
        sample.private_working_set,
        gpu.usage()?
    );
    gaps.sort_unstable();
    eprintln!(
        "velvet submit_us median={} p95={} worst={} resident_delta={}",
        gaps[60],
        gaps[114],
        gaps[120],
        glass_sys::sample()?.resident.saturating_sub(initial)
    );
    // Sample the idle interval before allocating the test's readback buffers.
    for trim in [false, true] {
        let a = gpu.usage()?;
        let ws = glass_sys::sample()?.private_working_set;
        if trim {
            gpu.trim();
        }
        std::thread::sleep(Duration::from_millis(300));
        eprintln!(
            "velvet still trim={trim} private_delta={} gpu_before={a:?} gpu_after={:?}",
            glass_sys::sample()?.private_working_set as i64 - ws as i64,
            gpu.usage()?
        );
    }
    let frozen = s.velvet(4., 1., gpu.fit);
    gpu.render(frozen, Over::default());
    let old = gpu.pixels()?;
    gpu.trim();
    gpu.render(frozen, Over::default());
    assert!(
        gpu.pixels()? == old,
        "still-frame pixels changed after trim"
    );
    Ok(())
}
