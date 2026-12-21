use glass_ui::{diagnostics::*, *};
use std::time::{Duration, Instant};
use windows::{
    Win32::{Foundation::*, Graphics::Dwm::*, UI::WindowsAndMessaging::*},
    core::Result,
};
fn main() -> Result<()> {
    let interactive = match std::env::args().nth(1).as_deref() {
        Some("--observe") => false,
        Some("--interactive") => true,
        _ => return Err(E_INVALIDARG.into()),
    };
    let ui = Ui::new()?;
    let tree = layout(&ui)?;
    let mut host = ui.host(
        Kind::Panel,
        &tree,
        if interactive { 0 } else { 100 },
        !interactive,
    )?;
    let mut markers = Vec::new();
    for i in 0..4 {
        let v = host.layer(9 + i * 7)?;
        assert_eq!(v.Size()?.X, (40. * host.scale()).ceil());
        markers.push(Transform::new(v)?)
    }
    println!(
        "scale {} Windows motion {}",
        host.scale(),
        windows_motion()?
    );
    // SAFETY: show only this test panel without taking focus.
    unsafe {
        let _ = ShowWindow(host.hwnd(), SW_SHOWNOACTIVATE);
    }
    if interactive {
        return interact(&mut host, &mut markers);
    }
    observe(&mut host, &mut markers)
}
fn row_action(event: &Event, pos: f32, s: f32) -> f32 {
    let end = 226. * s;
    match event {
        Event::Activate(_) => {
            if pos < end / 2. {
                end
            } else {
                0.
            }
        }
        Event::Context(_) => end / 2.,
        Event::Wheel(_, d) => (pos + f32::from(*d) * s * 0.35).clamp(0., end),
        _ => pos,
    }
}
#[test]
fn row_commands() {
    assert_eq!(row_action(&Event::Context(10), 0., 2.), 226.);
    assert_eq!(row_action(&Event::Wheel(3, 120), 0., 2.), 84.);
    assert_eq!(row_action(&Event::Wheel(3, -120), 84., 2.), 0.);
    assert_eq!(row_action(&Event::Wheel(3, 120), 450., 2.), 452.);
}
fn drag_x(origin: f32, dx: i32, scale: f32) -> f32 {
    let raw = origin + dx as f32;
    let bound = raw.clamp(0., 226. * scale);
    bound + ((raw - bound) / (80. * scale)).tanh() * 12. * scale
}
#[test]
fn drag_does_not_accumulate_total_displacement() {
    for s in [1., 1.25, 1.5, 2.] {
        for dx in [-15, 5, 6, 15, 0] {
            assert_eq!(drag_x(51., dx, s), 51. + dx as f32);
        }
        assert!(drag_x(0., -900, s) >= -12. * s);
        assert!(drag_x(226. * s, 900, s) <= 238. * s);
    }
}
fn interact(host: &mut Host, markers: &mut [Transform]) -> Result<()> {
    let targets = [3, 10, 17, 24];
    let mut input = Input::default();
    let mut pos = [0f32; 4];
    let mut pressed = None;
    let mut highlight = None;
    let s = host.scale();
    let enabled = windows_motion()?;
    let policies = PRESETS.map(|p| Motion::resolve(p, "test", |_| None, enabled, false, false));
    let deadline = Instant::now() + Duration::from_secs(180);
    let (mut wheels, mut drags, mut activations, mut cancels, mut focuses) =
        (0u64, 0u64, 0u64, 0u64, 0u64);
    println!("ready");
    'run: while Instant::now() < deadline {
        let prior = highlight;
        let mut updates = [None; 4];
        let mut drained = false;
        // Aggregate a burst of wheel/drag input into one compositor update per row.
        // Keep a bounded batch so a busy mouse cannot starve unrelated UI work.
        for _ in 0..64 {
            let Some(event) = input.poll(host, &targets)? else {
                drained = true;
                break;
            };
            let index = |id: usize| (id - 3) / 7;
            let i = match event {
                Event::Close => break 'run,
                Event::Hover(id) => {
                    highlight = id;
                    continue;
                }
                Event::Focus(id) => {
                    focuses += 1;
                    highlight = Some(id);
                    continue;
                }
                Event::Press(id) => {
                    let i = index(id);
                    // Preserve the click destination while holding the grabbed
                    // visual still, even when the first drag arrives much later.
                    let x = markers[i].moving_origin().map_or(pos[i], |p| p[0]);
                    pressed = Some((i, x));
                    highlight = Some(id);
                    updates[i] = Some((0.88, (x - pos[i]).abs() > 0.5));
                    continue;
                }
                Event::Cancel => {
                    cancels += 1;
                    let Some((i, _)) = pressed.take() else {
                        continue;
                    };
                    pos[i] = pos[i].clamp(0., 226. * s);
                    i
                }
                Event::Drag(id, dx, _) => {
                    let Some((i, origin)) = pressed else { continue };
                    if index(id) != i {
                        continue;
                    }
                    drags += 1;
                    pos[i] = drag_x(origin, dx, s);
                    updates[i] = Some((1., true));
                    continue;
                }
                Event::Release(id) => {
                    pressed = None;
                    let i = index(id);
                    pos[i] = pos[i].clamp(0., 226. * s);
                    i
                }
                Event::Activate(id) => {
                    activations += 1;
                    pressed = None;
                    let i = index(id);
                    pos[i] = row_action(&event, pos[i], s);
                    i
                }
                Event::Context(id) | Event::Wheel(id, _) if pressed.is_none() => {
                    let i = index(id);
                    if let Event::Wheel(_, d) = event {
                        wheels += 1;
                        if d % 120 != 0 {
                            if updates[i].is_none() {
                                pos[i] = markers[i].moving_origin().map_or(pos[i], |p| p[0]);
                            }
                            pos[i] = row_action(&event, pos[i], s);
                            updates[i] = Some((1., true));
                            continue;
                        }
                    }
                    pos[i] = row_action(&event, pos[i], s);
                    i
                }
                _ => continue,
            };
            updates[i] = Some((1., false));
        }
        if host.scale() != s {
            break;
        }
        if prior != highlight {
            for (i, id) in targets.iter().enumerate() {
                if Some(*id) == prior || Some(*id) == highlight {
                    host.tint(
                        id + 2,
                        if Some(*id) == highlight {
                            0xff156c74
                        } else {
                            0xff334056
                        },
                        policies[i],
                    )?;
                }
            }
        }
        for (i, update) in updates.into_iter().enumerate() {
            if let Some((size, instant)) = update {
                let mut policy = policies[i];
                policy.instant |= instant;
                let x = match pressed {
                    Some((row, held)) if i == row && size < 1. => held,
                    _ => pos[i],
                };
                markers[i].target([x, 0.], [size, size], policy)?;
            }
        }
        if drained {
            Input::wait(host, deadline.saturating_duration_since(Instant::now()))?;
        }
    }
    println!(
        "closed wheels={wheels} drags={drags} activations={activations} cancels={cancels} focuses={focuses}"
    );
    Ok(())
}
fn observe(host: &mut Host, markers: &mut [Transform]) -> Result<()> {
    let mut o = Observer::new(host)?;
    let mut input = Input::default();
    let mut timing = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    // SAFETY: DWM requires a null window and initialized timing record.
    unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut timing)? }
    println!(
        "Hz {:.2}",
        timing.rateRefresh.uiNumerator as f64 / timing.rateRefresh.uiDenominator as f64
    );
    let s = host.scale();
    let mut samples = String::new();
    for (phase, ms, target, shrink, fade) in [
        ("warm", 400, 0., false, false),
        ("out", 950, 226., false, false),
        ("back", 900, 0., false, false),
        ("25", 125, 226., false, false),
        ("r25", 900, 0., false, false),
        ("50", 250, 226., false, false),
        ("r50", 900, 0., false, false),
        ("75", 375, 226., false, false),
        ("r75", 900, 0., false, false),
        ("inverse", 650, 98., true, false),
        ("identity", 850, 0., false, false),
        ("reduced", 400, 226., false, true),
        ("disabled", 400, 0., false, true),
    ] {
        for (m, p) in markers.iter_mut().zip(PRESETS) {
            let motion = Motion::resolve(
                p,
                "test",
                |key| (phase == "disabled" && key == "anim_test").then_some("0"),
                !fade || phase == "disabled",
                false,
                false,
            );
            if phase == "inverse" || phase == "identity" {
                m.opacity(if shrink { 0.76 } else { 1. }, motion)?;
            }
            if phase == "identity" {
                m.flip(
                    Bounds {
                        origin: [98. * s, 0.],
                        size: [26. * s, 32. * s],
                    },
                    Bounds {
                        origin: [0., 0.],
                        size: [40. * s, 40. * s],
                    },
                    motion,
                )?;
                continue;
            }
            m.target(
                [target * s, 0.],
                if shrink { [0.65, 0.8] } else { [1., 1.] },
                motion,
            )?;
        }
        if phase == "inverse" || phase == "identity" {
            for (i, preset) in PRESETS.into_iter().enumerate() {
                host.tint(
                    9 + i * 7,
                    if shrink { 0xff31b8fb } else { 0xff37ebc3 },
                    Motion::resolve(preset, "test", |_| None, true, false, false),
                )?;
            }
        }
        let start = Instant::now();
        let mut n = 0;
        while start.elapsed() < Duration::from_millis(ms) {
            if matches!(input.poll(host, &[3, 10, 17, 24])?, Some(Event::Close)) {
                return Err(E_FAIL.into());
            }
            if let Some((t, marks)) = o.sample(s)? {
                samples.push_str(&format!("{phase} {t}"));
                for (x, w) in marks {
                    samples.push_str(&format!(" {x} {w}"))
                }
                samples.push('\n');
                n += 1;
            } else {
                std::thread::yield_now()
            }
        }
        println!("{phase} {n}");
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui");
    std::fs::create_dir_all(&dir).map_err(|_| E_FAIL)?;
    std::fs::write(dir.join("motion.txt"), samples).map_err(|_| E_FAIL)?;
    Ok(())
}
