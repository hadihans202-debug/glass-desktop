//! One bounded sample before reveal. Never toggle display affinity, flush DWM,
//! retain a raw desktop bitmap, or use the general image cache.
use super::*;
use windows::Win32::{
    Graphics::{Dwm::*, Gdi::*},
    UI::WindowsAndMessaging::*,
};

// An external acceptance check can distinguish a sampled panel from
// native frost without capturing any window. Publish only a boolean.
const ATTACHED: windows::core::PCWSTR = windows::core::w!("GlassV2.LensAttached");
pub(super) struct Attached(HWND);
impl Drop for Attached {
    fn drop(&mut self) {
        // SAFETY: only clear our own non-owning, boolean window property.
        unsafe {
            let _ = RemovePropW(self.0, ATTACHED);
        }
    }
}
impl Tune {
    pub(super) fn clear_sample(&self) {
        self.attachment.take();
        if let Some(s) = self.sample.take() {
            let _ = s.SetIsVisible(false);
            if let Some(root) = &self.root {
                let _ = root.Children().and_then(|v| v.Remove(&s));
            }
        }
    }
}
impl Lighting {
    pub(crate) fn clear_sample(&self) {
        if let Some(t) = &self.tune {
            t.clear_sample();
        }
    }
}
use std::time::{Duration, Instant};
thread_local! {static CHECK: Cell<Option<Instant>> = const{Cell::new(None)};}
const INTERVAL: Duration = Duration::from_millis(300);
/// Check retained surfaces even when the menu thread would otherwise sleep.
pub(crate) fn guard_wait(timeout: Duration) -> Duration {
    let Some(next) = CHECK.get() else {
        return timeout;
    };
    if !tint::lens_sample() || Instant::now() >= next {
        let live = PLATES.with_borrow(|p| {
            p.iter()
                .filter_map(Weak::upgrade)
                .any(|t| t.sample.borrow().is_some())
        });
        if !live || !allowed() {
            CHECK.set(None);
            PLATES.with_borrow(|p| {
                for t in p.iter().filter_map(Weak::upgrade) {
                    t.clear_sample();
                }
            });
            return timeout;
        }
        CHECK.set(Some(Instant::now() + INTERVAL));
    }
    // A wake just before the deadline must not restart the whole interval.
    CHECK.get().map_or(timeout, |deadline| {
        timeout.min(deadline.saturating_duration_since(Instant::now()))
    })
}
// Poll slow Windows capture flags off the animation thread. A missing,
// stale or failed check never grants a read. The worker sleeps while disabled.
use std::sync::{Mutex, OnceLock};
struct Clearance {
    checked: (Instant, bool),
    games: Vec<String>,
}
static PRIVACY: Mutex<Option<Clearance>> = Mutex::new(None);
thread_local! {
    static FULLSCREEN: RefCell<glass_sys::desktop::Fullscreen> = RefCell::default();
}
// A failed subscription must deny sampling, but should not disable the
// lens for the rest of the session after a transient Windows failure.
fn retry_due(last_failure: Option<Instant>, now: Instant) -> bool {
    last_failure.is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(30))
}
#[test]
fn lens_watch_backoff_is_bounded() {
    let now = Instant::now();
    assert!(retry_due(None, now));
    assert!(!retry_due(Some(now), now + INTERVAL));
    assert!(retry_due(Some(now), now + Duration::from_secs(30)));
}
pub(crate) fn warm() {
    if !tint::lens_sample() {
        return;
    }
    static START: OnceLock<()> = OnceLock::new();
    START.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("lens-privacy".into())
            .spawn(|| {
                let Ok(_com) = glass_sys::status::Worker::new() else {
                    return;
                };
                let mut watch = None;
                let mut failed = None;
                loop {
                    let enabled = tint::lens_sample();
                    if !enabled {
                        watch = None;
                        failed = None;
                    } else if watch.is_none() && retry_due(failed, Instant::now()) {
                        watch = glass_sys::pilot_data::CameraWatch::subscribe().ok();
                        failed = watch.is_none().then(Instant::now);
                    }
                    let camera_clear = watch.as_ref().is_some_and(|s| s.idle());
                    let value = enabled.then(|| {
                        let settings = glass_sys::settings_text();
                        Clearance {
                            checked: (
                                Instant::now(),
                                camera_clear
                                    && tint::saved_lens_consent(&settings)
                                    && !glass_sys::pilot_data::capture_in_use(),
                            ),
                            games: glass_sys::desktop::manual_games(&settings),
                        }
                    });
                    let Ok(mut state) = PRIVACY.lock() else {
                        return;
                    };
                    *state = value;
                    drop(state);
                    std::thread::sleep(if enabled {
                        INTERVAL
                    } else {
                        Duration::from_secs(1)
                    });
                }
            });
    });
}
fn fresh(check: Option<(Instant, bool)>) -> bool {
    check.is_some_and(|(time, clear)| clear && time.elapsed() < INTERVAL * 2)
}
#[test]
fn lens_sample_fails_closed_without_recent_clearance() {
    assert!(!fresh(None));
    assert!(!fresh(Some((Instant::now(), false))));
    assert!(!fresh(Some((
        Instant::now() - Duration::from_secs(1),
        true
    ))));
    assert!(fresh(Some((Instant::now(), true))));
}
fn allowed() -> bool {
    tint::lens_sample() && on_mains()
        // SAFETY: read-only check. Refuse if Windows cannot identify a foreground window.
        && !unsafe {GetForegroundWindow()}.is_invalid()
        && PRIVACY.try_lock().is_ok_and(|value| value.as_ref().is_some_and(|v| {
            fresh(Some(v.checked))
                && !glass_sys::desktop::game_foreground_with(&v.games)
                && FULLSCREEN.with_borrow_mut(|guard| !guard.active(&v.games).unwrap_or(true))
        }))
        && !glass_sys::desktop::capture_overlay() && !glass_sys::notifications::sharing()
        // SAFETY: read-only remote session indicator.
        && unsafe {GetSystemMetrics(SM_REMOTESESSION)}==0
}

fn capture(x: i32, y: i32, w: i32, h: i32, sw: i32, sh: i32) -> Option<Vec<u8>> {
    if !allowed() {
        return None;
    }
    // SAFETY: owned top-down 32-bit DIB, with dimensions checked by prepare.
    // Restore the selected bitmap before destruction on every branch.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let result = read_dc(screen, [x, y, w, h], [sw, sh]);
        ReleaseDC(None, screen);
        result
    }
}
fn read_dc(screen: HDC, [x, y, w, h]: [i32; 4], [sw, sh]: [i32; 2]) -> Option<Vec<u8>> {
    if sw < 2 || sh < 2 || sw.checked_mul(sh)? > 1_048_576 || w < sw || h < sh {
        return None;
    }
    // SAFETY: bounded top-down 32-bit DIB. The source DC remains borrowed.
    unsafe {
        let mem = CreateCompatibleDC(Some(screen));
        let result = (|| {
            if mem.is_invalid() {
                return None;
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: sw,
                    biHeight: -sh,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp =
                CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let old = SelectObject(mem, bmp.into());
            let mut out = None;
            if !old.is_invalid() {
                if !bits.is_null()
                    && SetStretchBltMode(mem, HALFTONE) != 0
                    && StretchBlt(mem, 0, 0, sw, sh, Some(screen), x, y, w, h, SRCCOPY).as_bool()
                    && GdiFlush().as_bool()
                {
                    let data =
                        std::slice::from_raw_parts_mut(bits.cast::<u8>(), (sw * sh * 4) as usize);
                    out = Some(data.to_vec());
                    data.fill(0);
                }
                SelectObject(mem, old);
            }
            let _ = DeleteObject(bmp.into());
            out
        })();
        if !mem.is_invalid() {
            let _ = DeleteDC(mem);
        }
        result
    }
}
fn panel(n: &Node, x: u32, y: u32) -> Option<(&Node, u32, u32)> {
    let (x, y) = (x + n.x, y + n.y);
    if n.material.is_some() && n.width >= 96 && n.height >= 28 {
        return Some((n, x, y));
    }
    n.children
        .iter()
        .filter_map(|child| panel(child, x, y))
        .max_by_key(|(n, ..)| u64::from(n.width) * u64::from(n.height))
}
pub(crate) fn prepare(
    ui: &Ui,
    hwnd: HWND,
    tree: &Node,
    lights: &HashMap<usize, Lighting>,
    s: f32,
    margin: i32,
) -> Result<()> {
    let Some((node, x, y)) = panel(tree, 0, 0) else {
        return Ok(());
    };
    let Some(t) = node
        .key
        .and_then(|k| lights.get(&k))
        .and_then(|l| l.tune.as_ref())
    else {
        return Ok(());
    };
    t.clear_sample();
    let Some(root) = &t.root else { return Ok(()) };
    let depth = tint::lens_strength();
    let amount = plate_amount(t.surface, depth, t.t.get());
    if amount <= 0. || t.body.is_none() || !plate_fits(root.Size()?, s) {
        return Ok(());
    }
    let mut rect = RECT::default();
    // SAFETY: only the owning host's HWND. Never sample a visible copy of itself.
    unsafe {
        if IsWindowVisible(hwnd).as_bool() {
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4)?;
            if cloaked == 0 {
                return Ok(());
            }
        }
        GetWindowRect(hwnd, &mut rect)?;
    }
    let (x, y) = (
        rect.left + margin + (x as f32 * s).round() as i32,
        rect.top + margin + (y as f32 * s).round() as i32,
    );
    let (w, h) = (
        (node.width as f32 * s).round() as i32,
        (node.height as f32 * s).round() as i32,
    );
    if w < 2
        || h < 2
        || w > rect.right - x
        || h > rect.bottom - y
        || i64::from(w) * i64::from(h) > 4_194_304
    {
        return Ok(());
    }
    let step = (s * 2.).ceil().max(2.) as i32;
    let (sw, sh) = ((w / step).max(2), (h / step).max(2));
    let Some(pixels) = capture(x, y, w, h, sw, sh) else {
        return Ok(());
    };
    let light = matches!(&node.paint, Paint::Rect{argb,..} if (argb >> 8) & 255 >= 128);
    upload(
        ui,
        t,
        root,
        pixels,
        [sw, sh],
        step as f32,
        (26. * s / step as f32, light),
    )?;
    if t.sample.borrow().is_some() {
        // SAFETY: our panel owns hwnd. The sentinel is never dereferenced.
        if unsafe {
            SetPropW(
                hwnd,
                ATTACHED,
                Some(windows::Win32::Foundation::HANDLE(std::ptr::dangling_mut())),
            )
        }
        .is_ok()
        {
            t.attachment.set(Some(Attached(hwnd)));
        }
    }
    Ok(())
}
pub(super) fn upload(
    ui: &Ui,
    t: &Tune,
    root: &ContainerVisual,
    mut pixels: Vec<u8>,
    [sw, sh]: [i32; 2],
    step: f32,
    (rim, light): (f32, bool),
) -> Result<()> {
    let depth = tint::lens_strength();
    let amount = plate_amount(t.surface, depth, t.t.get());
    let (radius, continuous) = t.corner;
    let light = (t.surface != Some(tint::Surface::Dock)).then_some(light);
    let field = bend::Body::new(&pixels, sw as usize, sh as usize, light, amount);
    bend::bend(
        &mut pixels,
        sw as usize,
        sh as usize,
        radius as f32 / step,
        rim,
        amount,
        continuous,
    );
    field.blend(
        &mut pixels,
        sw as usize,
        sh as usize,
        radius as f32 / step,
        continuous,
    );
    let image = Node::leaf(
        sw as u32,
        sh as u32,
        Paint::Image {
            width: sw as u32,
            height: sh as u32,
            bgra: pixels.into(),
        },
    )?;
    let source =
        ui.c.CreateSurfaceBrushWithSurface(&ui.raster(&image, 1.)?)?;
    source.SetStretch(CompositionStretch::Fill)?;
    if !tint::lens_sample() {
        return Ok(());
    }
    let sprite = ui.c.CreateSpriteVisual()?;
    sprite.SetRelativeSizeAdjustment(Vector2::new(1., 1.))?;
    sprite.SetBrush(&source)?;
    // Mount between the tint and the specular line, below all controls.
    // Inserting below the tint loses most of the bend at high contrast.
    let Some(line) = t.line.as_ref() else {
        return Ok(());
    };
    let children = root.Children()?;
    if !ui.proof_materials() && !allowed() {
        return Ok(());
    }
    children.InsertBelow(&sprite, line)?;
    if !ui.proof_materials() {
        CHECK.set(Some(Instant::now() + INTERVAL));
    }
    t.sampled_at.set(amount);
    t.sample.replace(Some(sprite));
    Ok(())
}

#[test]
fn bend_gdi_crop_and_cleanup() -> Result<()> {
    // SAFETY: The source is an offscreen GDI bitmap we own. No desktop pixels are read.
    unsafe {
        let dc = CreateCompatibleDC(None);
        assert!(!dc.is_invalid());
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 720,
                biHeight: -1420,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let old = SelectObject(dc, bmp.into());
        assert!(!old.is_invalid());
        assert!(PatBlt(dc, 0, 0, 720, 1420, BLACKNESS).as_bool());
        assert!(PatBlt(dc, 40, 0, 16, 1420, WHITENESS).as_bool());
        let mut times = Vec::new();
        for _ in 0..24 {
            let start = std::time::Instant::now();
            let mut pixels = read_dc(dc, [8, 0, 704, 1420], [176, 355]).ok_or(E_FAIL)?;
            assert_eq!(pixels[(8 * 4)..(8 * 4 + 3)], [255; 3]);
            bend::bend(&mut pixels, 176, 355, 17.5, 13., 1., true);
            times.push(start.elapsed().as_micros());
        }
        SelectObject(dc, old);
        assert!(DeleteObject(bmp.into()).as_bool());
        assert!(DeleteDC(dc).as_bool());
        times.sort_unstable();
        eprintln!(
            "GDI owned crop + bend median_us={} p95_us={}",
            times[12], times[22]
        );
    }
    Ok(())
}

#[test]
#[ignore = "read-only real guard timing, no screen reads or setting changes"]
fn lens_guard_latency() {
    assert!(!glass_sys::desktop::game_holds_screen());
    tint::load();
    assert!(tint::lens_sample());
    warm();
    // Allow time for the first asynchronous camera status. A denial still blocks. Never
    // enable local sampling on the owner's behalf just to obtain a timing.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) && !allowed() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut times = Vec::new();
    let mut permitted = 0;
    for _ in 0..20 {
        let start = Instant::now();
        permitted += usize::from(allowed());
        times.push(start.elapsed().as_micros());
    }
    eprintln!(
        "ready={} power={} overlay={} sharing={}",
        PRIVACY
            .lock()
            .is_ok_and(|v| v.as_ref().is_some_and(|v| fresh(Some(v.checked)))),
        on_mains(),
        glass_sys::desktop::capture_overlay(),
        glass_sys::notifications::sharing()
    );
    times.sort_unstable();
    eprintln!(
        "guard eligible={permitted} median_us={} p95_us={}",
        times[10], times[18]
    );
}

#[test]
#[ignore = "requires explicit local sampling consent and the real 200% desktop, no pixel output"]
fn live_lens_attachment() -> Result<()> {
    use crate::Kind;
    assert!(!glass_sys::desktop::game_holds_screen());
    tint::load();
    assert!(tint::lens_sample());

    let ui = Ui::new()?;
    assert_eq!(glass_sys::preview::display().percent, 200);
    let start = Instant::now();
    while !allowed() && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(allowed(), "sampling unavailable");
    for (surface, w, h, x, y) in [
        (tint::Surface::Menus, 360, 752, 2100, 100),
        (tint::Surface::Dock, 680, 72, 760, 1620),
    ] {
        tint::draw_as(Some(surface));
        let node = Node::leaf(
            w,
            h,
            Paint::Rect {
                argb: 0x40172648,
                radius: 28.,
                border: None,
            },
        )?
        .keyed(2)
        .material(Style {
            squircle: true,
            ..Default::default()
        });
        let mut host = ui.host(Kind::Bar, &node, 200, true)?;
        host.place([x, y], 28., 0)?;
        assert!(!host.visible());
        let adapter = host.adapter()?;
        let bytes = || -> Result<u64> {
            let (a, b) = glass_sys::gpu_bytes(&adapter)?;
            Ok(a + b)
        };
        let active = || {
            PLATES.with_borrow(|v| {
                v.iter()
                    .filter_map(Weak::upgrade)
                    .any(|t| t.sample.borrow().is_some())
            })
        };
        let before = bytes()?;
        let started = Instant::now();
        host.prepare_lens();
        let elapsed = started.elapsed();
        assert!(active(), "no lens attached");
        std::thread::sleep(Duration::from_millis(60));
        eprintln!(
            "live lens {w}x{h} prepare_us={} gpu_delta={} B",
            elapsed.as_micros(),
            bytes()?.saturating_sub(before)
        );
        let hwnd = host.hwnd();
        // SAFETY: read only the property of this test's own window.
        let attached = || unsafe { !GetPropW(hwnd, ATTACHED).is_invalid() };
        assert!(attached());
        // New HWNDs receive an initial power report on the first message pump.
        crate::Input::pump(&mut [])?;
        host.sync_dpi()?;
        assert!(
            attached() && active(),
            "lost lens after initial power snapshot"
        );
        host.clear_lens();
        assert!(!active() && !attached());
    }
    Ok(())
}
