//! Opt-in recorder only for the installed Glass Dock on the 2880x1800 panel.
//! No desktop capture. Requires a verified PID and the visible bottom-centred host.
use std::{
    io::Write,
    time::{Duration, Instant},
};
use windows::{
    Graphics::{Capture::*, DirectX::*},
    Win32::{
        Foundation::*,
        Graphics::{Direct3D::*, Direct3D11::*, Dxgi::*},
        System::{
            Threading::*,
            WinRT::{Direct3D11::*, Graphics::Capture::IGraphicsCaptureItemInterop},
        },
        UI::WindowsAndMessaging::*,
    },
    core::{Interface, PWSTR, Result},
};
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().collect::<Vec<_>>();
    let timings = args.len() == 5 && args[4] == "--timings";
    if args.len() != 4 && !timings {
        return Err("expected PID, Dock handle, new recording file and optional --timings".into());
    }
    let pid = args[1].parse::<u32>()?;
    let h = HWND(args[2].parse::<isize>()? as _);
    let mut fs = glass_sys::desktop::Fullscreen::default();
    if fs.active(&[])? || glass_sys::desktop::game_foreground() {
        return Err("fullscreen".into());
    }
    let _ui = glass_ui::Ui::new()?;
    // SAFETY: The process handle is query-only and closed after checking its executable.
    // Only an installed shell HWND matching the Dock geometry can reach CreateForWindow.
    unsafe {
        let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?;
        let mut name = [0u16; 1024];
        let mut n = name.len() as u32;
        let result = QueryFullProcessImageNameW(
            proc,
            PROCESS_NAME_FORMAT(0),
            PWSTR(name.as_mut_ptr()),
            &mut n,
        );
        CloseHandle(proc)?;
        result?;
        if !String::from_utf16(&name[..n as usize])?
            .eq_ignore_ascii_case(r"C:\Program Files\G14 Tools\GlassV2\GlassV2.exe")
        {
            return Err("not installed shell".into());
        }
        let verify = || -> Result<()> {
            let mut who = 0;
            GetWindowThreadProcessId(h, Some(&mut who));
            let mut r = RECT::default();
            GetWindowRect(h, &mut r)?;
            if who != pid
                || !IsWindowVisible(h).as_bool()
                || r.bottom < 1690
                || r.bottom > 1800
                || r.top < 1360
                || r.right - r.left < 900
                || (r.left + r.right - 2880).abs() > 10
            {
                return Err(E_FAIL.into());
            }
            Ok(())
        };
        verify()?;
        let mut gpu = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut gpu),
            None,
            None,
        )?;
        let gpu = gpu.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
        let ctx = gpu.GetImmediateContext()?;
        let device: windows::Graphics::DirectX::Direct3D11::IDirect3DDevice =
            CreateDirect3D11DeviceFromDXGIDevice(&gpu.cast::<IDXGIDevice>()?)?.cast()?;
        let item: GraphicsCaptureItem =
            windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?
                .CreateForWindow(h)?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            3,
            item.Size()?,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        session.SetIsCursorCaptureEnabled(false)?;
        session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 0 })?;
        let file = std::fs::File::create_new(&args[3])?;
        // Bounded handoff. A stalled disk invalidates the measurement instead
        // of silently dropping frames or growing a full recording in RAM.
        let (send, recv) = std::sync::mpsc::sync_channel::<Vec<u8>>(4);
        let (recycle, spare) = std::sync::mpsc::channel();
        let writer = std::thread::spawn(move || -> std::io::Result<()> {
            let mut out = std::io::BufWriter::new(file);
            for bytes in recv {
                out.write_all(&bytes)?;
                let _ = recycle.send(bytes);
            }
            out.flush()
        });
        let mut stamps = Vec::with_capacity(200);
        let mut staging = Vec::with_capacity(2);
        let mut previous = None;
        let mut dims = None;
        let submit = |tex: &ID3D11Texture2D,
                      time: i64,
                      w: u32,
                      h: u32|
         -> std::result::Result<(), Box<dyn std::error::Error>> {
            let mut pixels: Vec<u8> = spare.try_recv().unwrap_or_default();
            pixels.clear();
            pixels.reserve(16 + (w * h) as usize);
            pixels.extend_from_slice(&time.to_le_bytes());
            pixels.extend_from_slice(&(w / 2).to_le_bytes());
            pixels.extend_from_slice(&(h / 2).to_le_bytes());
            let mut data = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(tex, 0, D3D11_MAP_READ, 0, Some(&mut data))?;
            if !data.pData.is_null() && data.RowPitch >= w * 4 {
                for y in 0..h / 2 {
                    let row = data
                        .pData
                        .cast::<u8>()
                        .add(2 * y as usize * data.RowPitch as usize);
                    for x in 0..w / 2 {
                        pixels.extend_from_slice(std::slice::from_raw_parts(
                            row.add(8 * x as usize),
                            4,
                        ));
                    }
                }
            }
            ctx.Unmap(tex, 0);
            if pixels.len() == 16 {
                return Err("empty readback".into());
            }
            send.try_send(pixels)
                .map_err(|_| "recorder writer stalled or failed")?;
            Ok(())
        };
        let start = Instant::now();
        let mut last = 0;
        let mut count = 0;
        session.StartCapture()?;
        while start.elapsed() < Duration::from_secs(6) && count < 200 {
            verify()?;
            if start.elapsed().as_millis() >= last + 200 {
                last = start.elapsed().as_millis();
                if fs.active(&[])? || glass_sys::desktop::game_foreground() {
                    break;
                }
            }
            let Ok(frame) = pool.TryGetNextFrame() else {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            };
            let time = frame.SystemRelativeTime()?.Duration;
            if timings {
                stamps.push(time);
                count += 1;
                continue;
            }
            let src: ID3D11Texture2D = frame
                .Surface()?
                .cast::<IDirect3DDxgiInterfaceAccess>()?
                .GetInterface()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            src.GetDesc(&mut d);
            if d.Width > 2880
                || d.Height > 440
                || d.Width == 0
                || d.Height == 0
                || d.Format != Common::DXGI_FORMAT_B8G8R8A8_UNORM
                || d.SampleDesc.Count != 1
            {
                break;
            }
            if staging.is_empty() {
                dims = Some((d.Width, d.Height));
                d.Usage = D3D11_USAGE_STAGING;
                d.BindFlags = 0;
                d.MiscFlags = 0;
                d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                for _ in 0..2 {
                    let mut tex = None;
                    gpu.CreateTexture2D(&d, None, Some(&mut tex))?;
                    staging.push(tex.ok_or_else(|| windows::core::Error::from(E_FAIL))?);
                }
            }
            if dims != Some((d.Width, d.Height)) {
                break;
            }
            // Submit today's copy before mapping yesterday's. Release the
            // capture frame before the CPU touches any staging data.
            let index = count % 2;
            ctx.CopyResource(&staging[index], &src);
            ctx.Flush();
            drop(src);
            drop(frame);
            if let Some(stamp) = previous {
                submit(&staging[1 - index], stamp, d.Width, d.Height)?;
            }
            previous = Some(time);
            count += 1;
        }
        session.Close()?;
        pool.Close()?;
        if let (Some(stamp), Some((w, h))) = (previous, dims) {
            submit(&staging[(count - 1) % 2], stamp, w, h)?;
        }
        if timings {
            let mut csv = b"timestamp_100ns\n".to_vec();
            for t in stamps {
                writeln!(csv, "{t}")?;
            }
            send.send(csv).map_err(|_| "writer failed")?;
        }
        drop(send);
        writer.join().map_err(|_| "writer panicked")??;
        println!("recorded={count}");
    }
    Ok(())
}
