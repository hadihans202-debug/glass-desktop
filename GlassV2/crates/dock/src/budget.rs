use super::*;
use glass_core::dock::FIXED;
use glass_sys::desktop::dock::AppWindow;
use std::{fs::File, io::Write, time::Instant};

fn sample(
    out: &mut File,
    phase: &str,
    elapsed: Duration,
    baseline: usize,
    peak: &mut usize,
) -> Result<()> {
    let p = glass_sys::sample()?;
    *peak = (*peak).max(p.private_working_set);
    writeln!(
        out,
        "stage={phase} ms={} private_ws={} delta={} peak_delta={} resident={} commit={} peak_commit={} handles={}",
        elapsed.as_millis(),
        p.private_working_set,
        p.private_working_set as i64 - baseline as i64,
        peak.saturating_sub(baseline),
        p.resident,
        p.private_commit,
        p.peak_commit,
        glass_sys::handle_count()?
    )?;
    Ok(())
}
fn wait(scene: &mut Scene, end: Instant) -> Result<()> {
    loop {
        if scene.host.visible() {
            Input::pump(&mut [(&mut scene.input, &mut scene.host, &scene.keys)])?;
        } else {
            Input::pump(&mut [])?;
            scene.host.sync_dpi()?;
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        Input::wait(&scene.host, left)?;
    }
}
fn cpu(
    out: &mut File,
    scene: &mut Scene,
    seconds: u64,
    motion: Motion,
    magnify: bool,
) -> Result<f64> {
    let before = glass_sys::sample()?;
    let start = Instant::now();
    let mut n = 0;
    while start.elapsed() < Duration::from_secs(seconds) {
        if magnify {
            scene.fx.hover = Some(scene.keys[n % scene.keys.len()]);
            scene.tick(motion, true, Edge::Bottom)?;
            n += 1;
        }
        wait(
            scene,
            Instant::now() + Duration::from_millis(if magnify { 80 } else { 1000 }),
        )?;
    }
    let elapsed = start.elapsed().as_secs_f64();
    let pct = (glass_sys::sample()?.cpu - before.cpu).as_secs_f64() * 100. / elapsed;
    writeln!(out, "events={n} elapsed={elapsed:.3} cpu_pct={pct:.4}")?;
    scene.fx.hover = None;
    scene.tick(motion, true, Edge::Bottom)?;
    Ok(pct)
}
pub fn run(short: bool, hidden: bool) -> Result<()> {
    let mut out = File::create("dock-budget.txt")?;
    let ui = Ui::new()?;
    writeln!(
        out,
        "hidden={hidden} percent={}",
        preview::display().percent
    )?;
    let plate = glass_ui::diagnostics::plate(&ui, Kind::Bar)?;
    let base_host = ui.host(Kind::Bar, &plate, 100, false)?;
    let motion = Motion::resolve(
        Preset::Snappy,
        "layout",
        |_| None,
        glass_ui::windows_motion()?,
        false,
        false,
    );
    if motion.fade || motion.instant {
        return Err("motion disabled".into());
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        Input::pump(&mut [])?;
        Input::wait(&base_host, Duration::from_millis(100))?;
    }
    let base = glass_sys::sample()?.private_working_set;
    let mut peak = base;
    sample(&mut out, "baseline", start.elapsed(), base, &mut peak)?;
    let (request, rx) = mpsc::sync_channel::<Option<isize>>(1);
    let (tx, results) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let Ok(_com) = status::Worker::new() else {
            return;
        };
        let mut cache = Cache::default();
        let Ok(path) = std::env::current_exe() else {
            return;
        };
        let path = path.to_string_lossy().into_owned();
        while let Ok(window) = rx.recv() {
            let mut items: Vec<_> = FIXED
                .into_iter()
                .map(|k| Item {
                    key: Key::Fixed(k),
                    pinned: true,
                    windows: vec![],
                })
                .collect();
            if let Some(id) = window {
                items.insert(
                    3,
                    Item {
                        key: Key::App(Identity::Exe(path.clone())),
                        pinned: false,
                        windows: vec![AppWindow {
                            id,
                            pid: std::process::id(),
                            path: path.clone(),
                            aumid: None,
                            minimized: false,
                            tucked: false,
                            foreground: false,
                        }],
                    },
                );
            }
            let mut slots = cache.slots(items, &HashMap::new());
            slots[1].badge = 12;
            if tx.send(slots).is_err() {
                break;
            }
        }
    });
    let refresh = |scene, window| {
        request.send(window)?;
        Scene::present(
            &ui,
            scene,
            results.recv_timeout(Duration::from_secs(3))?,
            (48, Default::default(), 0x182233),
            Edge::Bottom,
            motion,
            hidden,
        )
    };
    let mut scene = refresh(None, None)?;
    wait(&mut scene, Instant::now() + Duration::from_secs(2))?;
    sample(&mut out, "dock", start.elapsed(), base, &mut peak)?;
    let seconds = if short { 2 } else { 30 };
    let idle = cpu(&mut out, &mut scene, seconds, motion, false)?;
    let active = cpu(&mut out, &mut scene, seconds, motion, true)?;
    let churn = Instant::now();
    let length = Duration::from_secs(if short { 6 } else { 600 });
    let mut pairs = 0;
    while churn.elapsed() < length {
        let fixture = ui.host(Kind::Popup, &plate, 100, false)?;
        scene = refresh(Some(scene), Some(fixture.hwnd().0 as isize))?;
        wait(&mut scene, Instant::now() + Duration::from_millis(480))?;
        sample(&mut out, "open", churn.elapsed(), base, &mut peak)?;
        drop(fixture);
        scene = refresh(Some(scene), None)?;
        wait(&mut scene, Instant::now() + Duration::from_millis(510))?;
        sample(&mut out, "closed", churn.elapsed(), base, &mut peak)?;
        pairs += 1;
    }
    writeln!(
        out,
        "END pairs={pairs} seconds={} peak_delta={} idle={idle:.4} active={active:.4}",
        churn.elapsed().as_secs(),
        peak.saturating_sub(base)
    )?;
    if peak.saturating_sub(base) > 15_000_000 || active >= 2. || idle > 0.25 {
        return Err("budget".into());
    }
    Ok(())
}
