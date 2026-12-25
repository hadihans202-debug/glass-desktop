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
pub(super) struct Gpu {
    swap: IDXGISwapChain,
    ctx: ID3D11DeviceContext,
    target: [Option<ID3D11RenderTargetView>; 1],
    params: ID3D11Buffer,
    fit: [f32; 2],
}
impl Gpu {
    pub(super) fn new(hwnd: HWND, width: u32, height: u32, path: &Path) -> Result<Self> {
        // SAFETY: COM is initialized on this worker. WIC writes exactly stride * height
        // bytes. All descriptors and bytecode are local and all outputs checked.
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            const ART: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/velvet.jpg"));
            let decoder = if !path.exists() && !ART.is_empty() {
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
            if w < 64 || h < 64 || w > 8192 || h > 8192 || width == 0 || height == 0 {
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
            let format = DXGI_FORMAT_B8G8R8A8_UNORM;
            let desc = DXGI_SWAP_CHAIN_DESC {
                BufferDesc: DXGI_MODE_DESC {
                    Width: width,
                    Height: height,
                    Format: format,
                    ..Default::default()
                },
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                OutputWindow: hwnd,
                Windowed: true.into(),
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                ..Default::default()
            };
            let (mut swap, mut dev, mut ctx) = (None, None, None);
            // The low-power adapter, as glass-ui asks: a wallpaper must not wake the big one.
            let adapter: IDXGIAdapter = CreateDXGIFactory1::<IDXGIFactory6>()?
                .EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)?;
            D3D11CreateDeviceAndSwapChain(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&desc),
                Some(&mut swap),
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )?;
            let (swap, dev, ctx) = (swap.ok_or(E_FAIL)?, dev.ok_or(E_FAIL)?, ctx.ok_or(E_FAIL)?);
            let back: ID3D11Texture2D = swap.GetBuffer(0)?;
            let mut target = None;
            dev.CreateRenderTargetView(&back, None, Some(&mut target))?;
            let mut texture = None;
            dev.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: tw,
                    Height: th,
                    MipLevels: 0,
                    ArraySize: 1,
                    Format: format,
                    SampleDesc: desc.SampleDesc,
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
                    MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )?;
            let texture = texture.ok_or(E_FAIL)?;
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
                ctx.UpdateSubresource(&texture, 0, Some(&band), data.as_ptr().cast(), tw * 4, 0);
            }
            drop((data, source, scale, frame, decoder, factory));
            let mut srv = None;
            dev.CreateShaderResourceView(&texture, None, Some(&mut srv))?;
            ctx.GenerateMips(srv.as_ref().ok_or(E_FAIL)?);
            // The shader reads LOD 0 and 6.6 only. Preserve hardware filtering
            // exactly, then release intermediate mip levels after upload.
            let keep = |first: u32, count: u32| -> Result<_> {
                let mut dst = None;
                dev.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: (tw >> first).max(1),
                        Height: (th >> first).max(1),
                        MipLevels: count,
                        ArraySize: 1,
                        Format: format,
                        SampleDesc: desc.SampleDesc,
                        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut dst),
                )?;
                let dst = dst.ok_or(E_FAIL)?;
                for i in 0..count {
                    ctx.CopySubresourceRegion(&dst, i, 0, 0, 0, &texture, i + first, None);
                }
                let mut view = None;
                dev.CreateShaderResourceView(&dst, None, Some(&mut view))?;
                Ok(view)
            };
            let levels = tw.max(th).ilog2() + 1;
            let views = [keep(0, 1)?, keep(6, (levels - 6).min(2))?];
            ctx.PSSetShaderResources(0, Some(&views));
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
            let (mut vs, mut ps, mut params) = (None, None, None);
            dev.CreateVertexShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/vs")),
                None,
                Some(&mut vs),
            )?;
            dev.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/ps")),
                None,
                Some(&mut ps),
            )?;
            dev.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 48,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut params),
            )?;
            let params = params.ok_or(E_FAIL)?;
            ctx.PSSetConstantBuffers(0, Some(&[Some(params.clone())]));
            ctx.VSSetShader(vs.as_ref(), None);
            ctx.PSSetShader(ps.as_ref(), None);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: width as f32,
                Height: height as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            let a = (width as f32 / height as f32) / (w as f32 / h as f32);
            Ok(Self {
                swap,
                ctx,
                target: [target],
                params,
                fit: [a.min(1.), (1. / a).min(1.)],
            })
        }
    }
    // After texture upload settles or on entry to a stationary frame.
    pub(super) fn trim(&self) {
        use windows::core::Interface;
        // SAFETY: this worker exclusively owns the device. Trim preserves bound textures.
        unsafe {
            if let Ok(dev) = self.ctx.GetDevice().and_then(|d| d.cast::<IDXGIDevice3>()) {
                dev.Trim();
            }
        }
    }
    pub(super) fn draw(&self, constants: [f32; 12]) -> Result<()> {
        self.render(constants);
        // SAFETY: swap chain belongs to this worker.
        unsafe { self.swap.Present(1, DXGI_PRESENT(0)).ok() }
    }
    fn render(&self, mut constants: [f32; 12]) {
        constants[..2].copy_from_slice(&self.fit);
        // SAFETY: retained context, 48-byte uniform and backbuffer belong to this thread.
        unsafe {
            self.ctx
                .UpdateSubresource(&self.params, 0, None, constants.as_ptr().cast(), 0, 0);
            self.ctx.OMSetRenderTargets(Some(&self.target), None);
            self.ctx.Draw(3, 0);
        }
    }
}
#[cfg(test)]
impl Gpu {
    pub(super) fn usage(&self) -> Result<(u64, u64)> {
        use windows::core::Interface;
        // SAFETY: context remains live here.
        let a = unsafe {
            self.ctx
                .GetDevice()?
                .cast::<IDXGIDevice>()?
                .GetAdapter()?
                .cast()?
        };
        glass_sys::gpu_bytes(&a)
    }
    pub(super) fn pixels(&self) -> Result<Vec<u8>> {
        // SAFETY: read only this test's own BGRA render target after draw, before Present.
        unsafe {
            let dev = self.ctx.GetDevice()?;
            let src: ID3D11Texture2D = self.swap.GetBuffer(0)?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            src.GetDesc(&mut d);
            d.Usage = D3D11_USAGE_STAGING;
            d.BindFlags = 0;
            d.MiscFlags = 0;
            d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut stage = None;
            dev.CreateTexture2D(&d, None, Some(&mut stage))?;
            let stage = stage.ok_or(E_FAIL)?;
            self.ctx.CopyResource(&stage, &src);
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
    let gpu = Gpu::new(hwnd, w, h, &path)?;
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
        gpu.render(s.params(if label == "moving" { 8. } else { 0. }, 1.));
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
            gpu.render(twilight.params(0., 1.));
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
        gpu.draw(s.params(i as f32 / 30., 1.))?;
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
    let frozen = s.params(4., 1.);
    gpu.render(frozen);
    let old = gpu.pixels()?;
    gpu.trim();
    gpu.render(frozen);
    assert!(
        gpu.pixels()? == old,
        "still-frame pixels changed after trim"
    );
    Ok(())
}
