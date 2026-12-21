//! The mesh owns one small composition surface. Record all geometry and
//! pipeline state once, then replay it with the current morph constants.
use glass_ui::Host;
use windows::{
    UI::Composition::{ContainerVisual, SpriteVisual},
    Win32::{
        Foundation::{CloseHandle, E_FAIL, HANDLE, WAIT_FAILED},
        Graphics::{
            Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        System::Threading::WaitForSingleObject,
        System::WinRT::Composition::ICompositorInterop,
    },
    core::{Interface, Result},
};

const ROWS: u16 = 224;
const COLS: u16 = 48;
const COUNT: usize = ROWS as usize * COLS as usize * 6;

fn grid() -> Vec<u16> {
    let mut mesh = Vec::with_capacity(COUNT);
    for row in 0..ROWS {
        for col in 0..COLS {
            let a = row * (COLS + 1) + col;
            let b = a + COLS + 1;
            mesh.extend([a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    mesh
}

pub(super) struct Fold {
    parent: ContainerVisual,
    sprite: SpriteVisual,
    swap: IDXGISwapChain1,
    ready: Option<HANDLE>,
    immediate: ID3D11DeviceContext,
    commands: ID3D11CommandList,
    params: ID3D11Buffer,
    side: u32,
}

fn extent(host: &Host<'_>) -> u32 {
    (super::art::SIDE as f32 * host.scale())
        .round()
        .clamp(1., 592.) as u32
}

impl Fold {
    pub(super) fn new(host: &Host<'_>, id: usize) -> Result<Self> {
        let parent = host.layer(id)?.clone();
        let compositor = parent.Compositor()?;
        let interop: ICompositorInterop = compositor.cast()?;
        let dev = host.device();
        let side = extent(host);
        let sample = DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        };
        // SAFETY: all views, shaders and buffers use the host's device.
        // Shader bytecode and initial index data live through their creation
        // calls. No state is recorded on the host's immediate context.
        unsafe {
            let factory: IDXGIFactory2 = dev.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            let create = |flags| {
                factory.CreateSwapChainForComposition(
                    &dev,
                    &DXGI_SWAP_CHAIN_DESC1 {
                        Flags: flags,
                        Width: side,
                        Height: side,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                        BufferCount: 3,
                        SampleDesc: sample,
                        Scaling: DXGI_SCALING_STRETCH,
                        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                        AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                        ..Default::default()
                    },
                    None,
                )
            };
            // Older drivers may reject a waitable composition chain.
            let (swap, waitable) =
                match create(DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32) {
                    Ok(chain) => (chain, true),
                    Err(_) => (create(0)?, false),
                };
            let back: ID3D11Texture2D = swap.GetBuffer(0)?;
            let aa = [4, 2]
                .into_iter()
                .find(|&n| {
                    [DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_D16_UNORM]
                        .into_iter()
                        .all(|f| dev.CheckMultisampleQualityLevels(f, n).is_ok_and(|q| q > 0))
                })
                .unwrap_or(1);
            let sample = DXGI_SAMPLE_DESC {
                Count: aa,
                Quality: 0,
            };
            let color = if aa > 1 {
                let mut tex = None;
                dev.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: side,
                        Height: side,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: sample,
                        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut tex),
                )?;
                tex.ok_or(E_FAIL)?
            } else {
                back.clone()
            };
            let mut target = None;
            dev.CreateRenderTargetView(&color, None, Some(&mut target))?;
            let target = target.ok_or(E_FAIL)?;
            let mut depth = None;
            dev.CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: side,
                    Height: side,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_D16_UNORM,
                    SampleDesc: sample,
                    BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut depth),
            )?;
            let mut z = None;
            dev.CreateDepthStencilView(&depth.ok_or(E_FAIL)?, None, Some(&mut z))?;
            let z = z.ok_or(E_FAIL)?;
            let mut raster = None;
            dev.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    DepthClipEnable: true.into(),
                    MultisampleEnable: (aa > 1).into(),
                    ..Default::default()
                },
                Some(&mut raster),
            )?;
            let (mut vs, mut ps, mut params, mut indices) = (None, None, None, None);
            dev.CreateVertexShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/fold.vs")),
                None,
                Some(&mut vs),
            )?;
            dev.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/fold.ps")),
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
            let mesh = grid();
            dev.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: std::mem::size_of_val(mesh.as_slice()) as u32,
                    Usage: D3D11_USAGE_IMMUTABLE,
                    BindFlags: D3D11_BIND_INDEX_BUFFER.0 as u32,
                    ..Default::default()
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: mesh.as_ptr().cast(),
                    ..Default::default()
                }),
                Some(&mut indices),
            )?;
            let mut ctx = None;
            dev.CreateDeferredContext(0, Some(&mut ctx))?;
            let ctx = ctx.ok_or(E_FAIL)?;
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetIndexBuffer(&indices.ok_or(E_FAIL)?, DXGI_FORMAT_R16_UINT, 0);
            ctx.VSSetShader(&vs.ok_or(E_FAIL)?, None);
            ctx.PSSetShader(&ps.ok_or(E_FAIL)?, None);
            let constants = [Some(params.clone())];
            ctx.VSSetConstantBuffers(0, Some(&constants));
            ctx.PSSetConstantBuffers(0, Some(&constants));
            ctx.RSSetState(&raster.ok_or(E_FAIL)?);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: side as f32,
                Height: side as f32,
                MaxDepth: 1.,
                ..Default::default()
            }]));
            ctx.ClearRenderTargetView(&target, &[0.; 4]);
            ctx.ClearDepthStencilView(&z, D3D11_CLEAR_DEPTH.0, 1., 0);
            ctx.OMSetRenderTargets(Some(&[Some(target)]), &z);
            ctx.DrawIndexed(COUNT as u32, 0, 0);
            if aa > 1 {
                ctx.OMSetRenderTargets(None, None);
                ctx.ResolveSubresource(&back, 0, &color, 0, DXGI_FORMAT_B8G8R8A8_UNORM);
            }
            let mut commands = None;
            ctx.FinishCommandList(false, Some(&mut commands))?;
            let commands = commands.ok_or(E_FAIL)?;
            let immediate = dev.GetImmediateContext()?;
            let surface = interop.CreateCompositionSurfaceForSwapChain(&swap)?;
            let brush = compositor.CreateSurfaceBrushWithSurface(&surface)?;
            let sprite = compositor.CreateSpriteVisual()?;
            sprite.SetBrush(&brush)?;
            sprite.SetSize(parent.Size()?)?;
            parent.Children()?.InsertAtTop(&sprite)?;
            // Per-chain limit. Never change buffering on the shared device.
            let ready = if waitable {
                swap.cast::<IDXGISwapChain2>().ok().and_then(|chain| {
                    chain.SetMaximumFrameLatency(1).ok()?;
                    let h = chain.GetFrameLatencyWaitableObject();
                    (!h.is_invalid()).then_some(h)
                })
            } else {
                None
            };
            if let Some(h) = ready {
                let _ = WaitForSingleObject(h, 0);
            }
            Ok(Self {
                parent,
                sprite,
                swap,
                ready,
                immediate,
                commands,
                params,
                side,
            })
        }
    }
    pub(super) fn attached(&self, host: &Host<'_>, id: usize) -> bool {
        self.side == extent(host)
            && host.layer(id).is_ok_and(|p| p == &self.parent)
            && self.sprite.Parent().is_ok_and(|p| p == self.parent)
    }
    // A timeout already paced this iteration. Avoid paying a second period.
    pub(super) fn wait(&self) -> bool {
        self.ready.is_some_and(|h| {
            // SAFETY: the chain and its owned frame event outlive this wait.
            unsafe { WaitForSingleObject(h, 18) != WAIT_FAILED }
        })
    }
    #[cfg(test)]
    pub(super) fn accepted(&self) -> Result<u32> {
        // SAFETY: self owns the live swap chain.
        unsafe { self.swap.GetLastPresentCount() }
    }
    pub(super) fn draw(&mut self, constants: &[f32; 12]) -> Result<()> {
        // SAFETY: UpdateSubresource copies exactly 48 bytes; the command
        // list restores all prior immediate state before returning to Glass.
        unsafe {
            self.immediate.UpdateSubresource(
                &self.params,
                0,
                None,
                constants.as_ptr().cast(),
                0,
                0,
            );
            self.immediate.ExecuteCommandList(&self.commands, true);
            let result = self
                .swap
                .Present(u32::from(self.ready.is_some()), DXGI_PRESENT_DO_NOT_WAIT);
            if result == DXGI_ERROR_WAS_STILL_DRAWING {
                return Ok(());
            }
            result.ok()
        }
    }
}

impl Drop for Fold {
    fn drop(&mut self) {
        if let Some(h) = self.ready.take() {
            // SAFETY: DXGI transfers ownership of the frame event to the caller.
            unsafe {
                let _ = CloseHandle(h);
            }
        }
        if let Ok(children) = self.parent.Children() {
            let _ = children.Remove(&self.sprite);
        }
    }
}

#[test]
fn fold_mesh_matches_shader_stride() {
    let mesh = grid();
    assert_eq!(mesh.len(), 224 * 48 * 6);
    assert_eq!(&mesh[..6], &[0, 49, 1, 1, 49, 50]);
    assert_eq!(mesh.iter().copied().max(), Some(225 * 49 - 1));
}
