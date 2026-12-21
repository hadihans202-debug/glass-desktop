use crate::Result;
use glass_ui::{diagnostics::*, *};
use std::{
    fs::File,
    io::{BufWriter, Write},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Frames {
    times: Vec<i64>,
    delays: Vec<i64>,
    missing: u64,
    longest: u64,
    large: u64,
    flat: u64,
    other: u64,
}
impl Frames {
    fn pair(&mut self, dt: i64, step: i32, prev: i32, period: f64) {
        // Require movement on the preceding interval. Exclude resumption after a quiet hold.
        if prev < 2 || dt <= 0 {
            return;
        }
        self.times.push(dt);
        let skipped = (dt as f64 / period).round() as u64;
        let lost = skipped.saturating_sub(1);
        self.missing += lost;
        self.longest = self.longest.max(lost);
        if lost > 0 {
            if step == 0 {
                self.flat += 1
            } else if step as f64 >= 1.5 * prev as f64 {
                self.large += 1
            } else {
                self.other += 1
            }
        }
    }
}
fn p99(v: &mut [i64]) -> Result<f64> {
    v.sort_unstable();
    Ok(*v
        .get((v.len() * 99).div_ceil(100).saturating_sub(1))
        .ok_or("no samples")? as f64
        / 10000.)
}
pub fn run(stress: bool) -> Result<()> {
    let name = if stress { "v2-stress" } else { "v2-perf" };
    let mut log = File::create(format!("{name}.txt"))?;
    writeln!(log, "INCOMPLETE until END")?;
    with_load(stress, || measure(name, &mut log))
}
fn with_load(stress: bool, test: impl FnOnce() -> Result<()>) -> Result<()> {
    if stress {
        crate::require_v1_absent(glass_sys::desktop::glass_running())?;
        if glass_sys::desktop::Fullscreen::default()
            .active(&[])
            .unwrap_or(true)
        {
            return Err("game or fullscreen".into());
        }
    }
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        if stress {
            for _ in 0..thread::available_parallelism()?.get() {
                scope.spawn(|| {
                    let start = Instant::now();
                    while !stop.load(Ordering::Relaxed) && start.elapsed().as_secs() < 135 {
                        for _ in 0..4096 {
                            std::hint::spin_loop()
                        }
                    }
                });
            }
        }
        let result = test();
        stop.store(true, Ordering::Relaxed);
        result
    })
}
fn measure(name: &str, log: &mut File) -> Result<()> {
    let opening = clock()?;
    if !windows_motion()? {
        return Err("motion off".into());
    }
    let ui = Ui::new()?;
    let mut host = ui.host(Kind::Panel, &layout(&ui)?, 100, true)?;
    let mut markers = vec![];
    for i in 0..4 {
        markers.push(Transform::new(host.layer(9 + i * 7)?)?)
    }
    let scale = host.scale();
    let gpu = show(&host)?;
    let initial_device = host.device();
    let mut obs = Observer::new(&host)?;
    let mut input = Input::default();
    let mut trace = BufWriter::new(File::create(format!("{name}.csv"))?);
    writeln!(trace, "ticks,default,snappy,bouncy,gentle,command_mask")?;
    let mode = display_mode(&host)?;
    let period = 10_000_000. / f64::from(mode.hz);
    let (hz, drops, idle, total, initial_period) = timing()?;
    let first_counts = glass_sys::desktop::frame_counts()?;
    let mut observed_period = initial_period;
    let mut observed = Frames::default();
    let (mut shortest, mut longest) = (initial_period, initial_period);
    let mut changes = 0;
    let mut prev = None;
    let mut step = 0;
    let warm = Instant::now();
    while warm.elapsed().as_secs() < 3 {
        input.poll(&mut host, &[])?;
        if let Some((t, m)) = obs.sample(scale)?
            && m.iter().all(|p| p.0 >= 0)
        {
            prev = Some((t, m.map(|p| p.0)));
            writeln!(
                log,
                "scale={scale} Hz={hz} first_valid_capture_ms={}",
                (t - opening) as f64 / 10000.
            )?;
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
    let (mut last, mut xs) = prev.ok_or("capture failed")?;
    let mut stats = Frames::default();
    let mut prior_poll = clock()?;
    let mut prior_age = prior_poll - last;
    let mut poll_gap = 0;
    let mut max_age = prior_age;
    let mut max_poll = 0;
    writeln!(log, "capture_buffers={CAPTURE_BUFFERS}")?;
    let mut response = None;
    let mut reversals = [0usize; 4];
    let mut next = [0u128; 4];
    let mut phases = [0usize; 4];
    let mut reversed = [0; 4];
    let mut sec = 0;
    let start = Instant::now();
    while start.elapsed().as_secs() < 120 {
        if matches!(input.poll(&mut host, &[])?, Some(Event::Close)) || host.scale() != scale {
            return Err("interrupted".into());
        }
        let elapsed = start.elapsed().as_micros();
        if elapsed >= next.into_iter().min().ok_or("schedule")? {
            let now = clock()?;
            let mut mask = 0;
            for (i, p) in PRESETS.into_iter().enumerate() {
                if elapsed < next[i] {
                    continue;
                }
                let phase = phases[i] % 4;
                let cycle = phases[i] / 4;
                let target = if phase.is_multiple_of(2) {
                    226. * scale
                } else {
                    0.
                };
                if phase == 0 && i == 0 {
                    response = Some((now, xs[0]))
                }
                if phase == 1 {
                    reversed[i] = now
                }
                if phase == 2 && now - reversed[i] <= 500000 {
                    reversals[i] += 1
                }
                markers[i].target(
                    [target, 0.],
                    [1., 1.],
                    Motion::resolve(p, "test", |_| None, true, false, false),
                )?;
                mask |= 1 << i;
                next[i] = elapsed
                    + match phase {
                        0 => (p.params().0 * 250000. * (cycle % 3 + 1) as f32).round() as u128,
                        1 => 33000,
                        2 => 610000,
                        _ => 720000,
                    };
                phases[i] += 1;
            }
            writeln!(trace, "{now},,,,,{mask}")?;
        }
        let poll = clock()?;
        poll_gap = poll_gap.max(poll - prior_poll);
        prior_poll = poll;
        if poll - last > 20_000_000 {
            return Err("capture stalled".into());
        }
        if let Some((t, m)) = obs.sample(scale)? {
            let x = m.map(|p| p.0);
            if x.contains(&-1) {
                return Err("lost marker".into());
            }
            writeln!(trace, "{t},{},{},{},{},0", x[0], x[1], x[2], x[3])?;
            if let Some((sent, origin)) = response
                && t > sent
                && x[0] != origin
            {
                stats.delays.push(t - sent);
                response = None;
            }
            let delta = (0..4)
                .map(|i| (xs[i] - x[i]).abs())
                .max()
                .unwrap_or_default();
            let age = clock()? - t;
            let prior_missing = stats.missing;
            stats.pair(t - last, delta, step, period);
            if stats.missing != prior_missing {
                writeln!(
                    log,
                    "gap_end_ticks={t} gap_ms={} missing={} max_poll_ms={} previous_receipt_minus_frame_ms={} receipt_minus_frame_ms={}",
                    (t - last) as f64 / 10000.,
                    stats.missing - prior_missing,
                    poll_gap as f64 / 10000.,
                    prior_age as f64 / 10000.,
                    age as f64 / 10000.
                )?;
            }
            max_age = max_age.max(age);
            max_poll = max_poll.max(poll_gap);
            prior_age = age;
            poll_gap = 0;
            observed.pair(t - last, delta, step, observed_period);
            step = delta;
            last = t;
            xs = x;
        } else {
            thread::sleep(Duration::from_millis(1))
        }
        if start.elapsed().as_secs() >= sec {
            let (rate, _, _, _, current) = timing()?;
            if display_mode(&host)? != mode || host.device() != initial_device {
                return Err("refresh changed".into());
            }
            changes += usize::from(!stable(observed_period, current));
            observed_period = current;
            shortest = shortest.min(current);
            longest = longest.max(current);
            let p = glass_sys::sample()?;
            let (local, shared) = glass_sys::gpu_bytes(&gpu)?;
            writeln!(
                log,
                "s={sec} {} gpu_local={local} gpu_nonlocal={shared}",
                process_line(&p, rate, observed_period)
            )?;
            sec += 1;
        }
    }
    let (end_hz, end_drops, end_idle, end_total, end_period) = timing()?;
    let last_counts = glass_sys::desktop::frame_counts()?;
    let (missed, _) = counts(first_counts, last_counts)?;
    writeln!(
        log,
        "DWM_global_missed={missed} before={first_counts:?} after={last_counts:?}"
    )?;
    trace.flush()?;
    writeln!(
        log,
        "configured_hz={} qpc_start_ms={} qpc_end_ms={} qpc_min_ms={} qpc_max_ms={} changes_1pct={changes} sampled_qpc_missing={}",
        mode.hz,
        initial_period / 10000.,
        end_period / 10000.,
        shortest.min(end_period) / 10000.,
        longest.max(end_period) / 10000.,
        observed.missing
    )?;
    writeln!(
        log,
        "max_receipt_minus_frame_ms={} max_poll_ms={}",
        max_age as f64 / 10000.,
        max_poll as f64 / 10000.
    )?;
    let busy = utilization(idle, total, end_idle, end_total)?;
    if display_mode(&host)? != mode
        || host.device() != initial_device
        || end_drops < drops
        || reversals.contains(&0)
        || last < clock()? - 10_000_000
    {
        return Err("invalid run".into());
    }
    writeln!(
        log,
        "seconds={} cpu_system_pct={busy:.2} end_Hz={end_hz} DWM_global_drops={} double_reversals_50ms={reversals:?} commands={phases:?}",
        start.elapsed().as_secs_f64(),
        end_drops.saturating_sub(drops)
    )?;
    let p99_ms = p99(&mut stats.times)?;
    let missing_pct =
        stats.missing as f64 * 100. / (stats.times.len() as f64 + stats.missing as f64);
    let within = pacing(
        name == "v2-stress",
        p99_ms,
        period / 10000.,
        missing_pct,
        stats.longest,
    );
    writeln!(
        log,
        "configured_budget_met={within} estimated_missing_pct={missing_pct:.5}"
    )?;
    writeln!(
        log,
        "moving_pairs={} p99_ms={} interval_ms={} estimated_missing={} max_gap_missing={} large={} flat={} ambiguous={} scripted_responses={} scripted_p99_ms={} END (diagnostic only, physical input unmeasured)",
        stats.times.len(),
        p99_ms,
        period / 10000.,
        stats.missing,
        stats.longest,
        stats.large,
        stats.flat,
        stats.other,
        stats.delays.len(),
        p99(&mut stats.delays)?
    )?;
    Ok(())
}

fn pacing(stress: bool, p99: f64, interval: f64, missing_pct: f64, longest: u64) -> bool {
    if stress {
        missing_pct <= 1. && longest <= 1
    } else {
        p99 <= interval && longest == 0
    }
}
#[test]
fn configured_budget_survives_variable_dwm() {
    let interval = 1000. / 120.;
    assert!(!pacing(false, 8.37, interval, 0., 0));
    assert!(pacing(false, interval, interval, 0., 0));
    assert!(!pacing(false, 8., interval, 0.01, 1));
    assert!(pacing(true, 8., interval, 1., 1));
    assert!(!pacing(true, 8., interval, 1.001, 1));
    assert!(!pacing(true, 8., interval, 0.9, 2));
}
fn stable(hz: f64, other: f64) -> bool {
    (hz - other).abs() / hz < 0.01
}
fn utilization(idle: u64, total: u64, end_idle: u64, end_total: u64) -> Result<f64> {
    let elapsed = end_total
        .checked_sub(total)
        .filter(|t| *t > 0)
        .ok_or("counter reset")?;
    let free = end_idle
        .checked_sub(idle)
        .filter(|t| *t <= elapsed)
        .ok_or("invalid idle")?;
    Ok(100. * (elapsed - free) as f64 / elapsed as f64)
}
#[test]
fn counters() -> Result<()> {
    assert!(stable(120., 119.48));
    assert!(!stable(120., 60.));
    assert_eq!(utilization(10, 30, 20, 50)?, 50.);
    for (i, t) in [(10, 30), (5, 40), (25, 40), (10, 25)] {
        assert!(utilization(10, 30, i, t).is_err())
    }
    Ok(())
}
#[test]
fn gaps() -> Result<()> {
    let mut f = Frames::default();
    for (dt, d, p) in [
        (500, 2, 0),
        (149, 4, 3),
        (150, 6, 3),
        (300, 0, 3),
        (200, 2, 3),
        (0, 4, 3),
    ] {
        f.pair(dt, d, p, 100.)
    }
    assert_eq!(
        (f.large, f.flat, f.other, f.missing, f.longest),
        (1, 1, 1, 4, 2)
    );
    assert_eq!(f.times.len(), 4);
    assert_eq!(p99(&mut f.times)?, 0.03);
    assert!(p99(&mut []).is_err());
    let mut values = [1; 100];
    values[0] = 100;
    assert_eq!(p99(&mut values)?, 0.0001);
    Ok(())
}

fn process_line(sample: &glass_sys::ProcessSample, rate: f64, period: f64) -> String {
    let private_ws = sample.private_working_set;
    let commit = sample.private_commit;
    let cpu_ms = sample.cpu.as_millis();
    let qpc_ms = period / 10000.;
    format!(
        "private_ws={private_ws} commit={commit} cpu_ms={cpu_ms} dwm_hz={rate:.4} qpc_ms={qpc_ms:.4}"
    )
}

#[test]
fn sample_fields_keep_their_units() {
    let sample = glass_sys::ProcessSample {
        private_working_set: 15360,
        resident: 99999,
        private_commit: 32768,
        peak_commit: 40960,
        cpu: Duration::from_millis(27),
    };
    assert_eq!(
        process_line(&sample, 119.4772, 83698.),
        "private_ws=15360 commit=32768 cpu_ms=27 dwm_hz=119.4772 qpc_ms=8.3698"
    );
}

fn counts(a: (u64, u64), b: (u64, u64)) -> Result<(u64, u64)> {
    Ok((
        b.0.checked_sub(a.0).ok_or("counter reset")?,
        b.1.checked_sub(a.1).ok_or("counter reset")?,
    ))
}
#[test]
fn distinguish_missed_and_dropped() {
    assert_eq!(counts((4, 9), (6, 10)).expect("deltas"), (2, 1));
    assert!(counts((4, 9), (3, 9)).is_err());
    assert!(counts((4, 9), (4, 8)).is_err());
}

pub fn compare(visible: bool, stress: bool) -> Result<()> {
    let mut log = File::create("v2-compare.txt")?;
    writeln!(
        log,
        "INCOMPLETE until END visible={visible} stress={stress}"
    )?;
    with_load(stress, || {
        if !windows_motion()? {
            return Err("motion off".into());
        }
        let ui = Ui::new()?;
        let mut host = ui.host(Kind::Panel, &layout(&ui)?, 100, visible)?;
        if visible {
            show(&host)?;
        }
        let mode = display_mode(&host)?;
        let mut markers = Vec::new();
        for i in 0..4 {
            markers.push(Transform::new(host.layer(9 + i * 7)?)?)
        }
        let mut baseline = (0, 0);
        for active in [false, true] {
            let (_, _, idle, total, _) = timing()?;
            let a = glass_sys::desktop::frame_counts()?;
            let start = Instant::now();
            let mut turn = 0;
            while start.elapsed() < Duration::from_secs(20) {
                Input::pump(&mut [])?;
                host.sync_dpi()?;
                if visible && !host.visible() {
                    return Err("interrupted".into());
                }
                let now = start.elapsed().as_millis() / 400;
                if now >= turn {
                    if active {
                        for (m, p) in markers.iter_mut().zip(PRESETS) {
                            let x = if now.is_multiple_of(2) {
                                226. * host.scale()
                            } else {
                                0.
                            };
                            m.target(
                                [x, 0.],
                                [1., 1.],
                                Motion::resolve(p, "test", |_| None, true, false, false),
                            )?;
                        }
                    }
                    turn = now + 1;
                }
                let wait =
                    Duration::from_millis((turn * 400) as u64).saturating_sub(start.elapsed());
                Input::wait(&host, wait)?;
            }
            let b = glass_sys::desktop::frame_counts()?;
            let (_, _, end_idle, end_total, _) = timing()?;
            let cpu = utilization(idle, total, end_idle, end_total)?;
            if display_mode(&host)? != mode || start.elapsed() > Duration::from_secs(21) {
                return Err("invalid run".into());
            }
            let d = counts(a, b)?;
            writeln!(
                log,
                "active={active} cpu={cpu:.2} missed_before={} dropped_before={} missed_after={} dropped_after={} missed={} dropped={}",
                a.0, a.1, b.0, b.1, d.0, d.1
            )?;
            if !active {
                baseline = d
            } else {
                let ok = if stress {
                    d.0 <= baseline.0 && d.1 <= baseline.1
                } else {
                    d == (0, 0)
                };
                writeln!(log, "counters_within_budget={ok} presented={visible} END")?;
            }
        }
        Ok(())
    })
}
