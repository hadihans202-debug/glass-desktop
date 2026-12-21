use crate::Result;
use glass_sys::memory::*;
// One renderer part on its own keeps the stricter pre-shell limits; the
// 90/150 MB budgets in glass_sys::memory are for the whole shell.
const WS_LIMIT: u64 = 60_000_000;
const COMMIT_SOFT: u64 = 60_000_000;
use glass_ui::{diagnostics::*, *};
use std::{
    fs::File,
    io::Write,
    time::{Duration, Instant},
};

fn sample(host: &Host) -> Result<Reading> {
    Ok(Reading::capture(&host.adapter()?)?)
}

fn wait(host: &mut Host, deadline: Instant) -> Result<()> {
    loop {
        Input::pump(&mut [])?;
        host.sync_dpi()?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(());
        }
        Input::wait(host, remaining.min(Duration::from_secs(2)))?;
    }
}

fn idle(host: &mut Host, report: &mut File, label: &str) -> Result<(Reading, f64)> {
    let start = Instant::now();
    let before = sample(host)?;
    write!(report, "stage={label} ")?;
    before.write(report)?;
    writeln!(report)?;
    wait(host, start + Duration::from_secs(120))?;
    let after = sample(host)?;
    let elapsed = start.elapsed();
    if elapsed.as_secs() > 125 {
        return Err("sampling gap".into());
    }
    let cpu = after.cpu_pct(before, elapsed).ok_or("counter reset")?;
    write!(
        report,
        "stage={label} seconds={} cpu_pct={cpu:.4} ",
        elapsed.as_secs()
    )?;
    after.write(report)?;
    writeln!(report)?;
    Ok((after, cpu))
}

fn list(rows: u32) -> Result<Node> {
    let children = (0..rows)
        .map(|row| {
            Node::leaf(
                if row == 0 && rows == 8 { 92 } else { 128 },
                20,
                Paint::Rect {
                    argb: 0xff156670,
                    radius: 4.,
                    border: None,
                },
            )
            .map(|node| node.keyed(2000 + row as usize))
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(Node::group(Flow::Column, 0, 2, Align::Start, children)?
        .keyed(CONTENT)
        .viewport(80)?
        .keyed(VIEW))
}
fn cycle(
    ui: &Ui,
    host: &mut Host,
    kind: Kind,
    tree: &Node,
    index: u64,
    until: Instant,
) -> Result<()> {
    let mut window = ui.host(kind, tree, 100, false)?;
    Input::pump(&mut [])?;
    let motion = Motion::resolve(
        PRESETS[index as usize % 4],
        "churn",
        |_| None,
        true,
        false,
        false,
    );
    window.set_tree(list(8)?)?;
    let mut scroll = Scroll::attach(&window, VIEW, CONTENT)?;
    scroll.scroll_by(64., motion)?;
    window.animate_tree(list(10)?, motion)?;
    if index.is_multiple_of(20) {
        let mut edit = TextBox::new(&mut window, "Field", [0, 0, 92, 20])?;
        edit.begin_motion(2000)?;
        if index.is_multiple_of(40) {
            edit.end_motion()?;
        }
        // The alternate path drops the edit while its snapshot is still attached.
    }
    if index.is_multiple_of(1000) {
        ui.simulate_replacement()?;
        host.sync_dpi()?;
        window.sync_dpi()?;
    }
    wait(&mut window, until)?;
    Ok(())
}
pub fn bar_idle() -> Result<()> {
    let mut report = File::create("v2-bar-idle.txt")?;
    let ui = Ui::new()?;
    let (_workload, mut anchor) = bar::fixture::Fixture::start(&ui)?;
    wait(&mut anchor, Instant::now() + Duration::from_secs(2))?;
    let (last, cpu) = idle(&mut anchor, &mut report, "bar_idle")?;
    writeln!(report, "END review={}", cpu > 0.1 || last.ws > WS_PREFERRED)?;
    Ok(())
}
pub fn run(active_only: bool, bar: bool) -> Result<()> {
    let mut report = File::create(if bar {
        "v2-bar-churn.txt"
    } else {
        "v2-churn.txt"
    })?;
    writeln!(report, "INCOMPLETE until END")?;
    let ui = Ui::new()?;
    let kinds = [Kind::Bar, Kind::Popup, Kind::Panel, Kind::Overlay];
    let fixtures = kinds
        .map(|kind| plate(&ui, kind))
        .into_iter()
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let (mut workload, mut anchor) = if bar {
        let (workload, host) = bar::fixture::Fixture::start(&ui)?;
        (Some(workload), host)
    } else {
        (None, ui.host(Kind::Bar, &fixtures[0], 100, false)?)
    };

    let initial = sample(&anchor)?;

    let (before, idle_start) = if active_only {
        write!(report, "stage=cold ")?;
        counters(&ui, &mut report)?;
        initial.write(&mut report)?;
        writeln!(report, " idle_measured=false")?;
        (initial, 0.)
    } else {
        idle(&mut anchor, &mut report, "idle_before")?
    };
    let mut warmed = None;
    let mut windows = Vec::with_capacity(5);
    let start = Instant::now();
    let deadline = start + Duration::from_secs(600);
    let mut count = 0u64;
    let mut prior = before;
    let mut last = 0;
    let mut prior_ws_peak = initial.ws;
    let mut prior_commit_peak = initial.commit;
    let mut steps = [0usize; 3];
    while Instant::now() < deadline {
        let until = (Instant::now() + Duration::from_millis(100)).min(deadline);
        let i = count as usize % 4;
        count += 1;
        // Sample with only the anchor alive on both sides of the reset cycle.
        if count.is_multiple_of(1000) {
            let r = sample(&anchor)?;
            prior_ws_peak = prior_ws_peak.max(r.ws);
            prior_commit_peak = prior_commit_peak.max(r.commit);
            counters(&ui, &mut report)?;
            write!(report, "before_reset_cycle={count} ")?;
            r.write(&mut report)?;
            writeln!(report)?;
        }
        if let Some(workload) = &mut workload {
            workload.step(&ui, &mut anchor, count)?;
        }
        cycle(&ui, &mut anchor, kinds[i], &fixtures[i], count, until)?;
        if count.is_multiple_of(10) || Instant::now() >= deadline {
            let r = sample(&anchor)?;
            prior_ws_peak = prior_ws_peak.max(r.ws);
            prior_commit_peak = prior_commit_peak.max(r.commit);
            if count == 200 {
                warmed = Some(r);
                write!(report, "stage=warmed cycles={count} ")?;
                r.write(&mut report)?;
                writeln!(report)?;
            }
            if count % 1000 == 900 {
                if count >= 2900 {
                    windows.push((
                        count,
                        [
                            r.ws,
                            r.commit,
                            r.local + r.shared,
                            glass_sys::rust_bytes() as u64,
                        ],
                    ))
                }
                counters(&ui, &mut report)?;
                write!(
                    report,
                    "stage=between_resets cycles={count} handles={} ",
                    glass_sys::handle_count()?
                )?;
                r.write(&mut report)?;
                writeln!(report)?;
            }
            if !count.is_multiple_of(1000) && Instant::now() < deadline {
                continue;
            }
            counters(&ui, &mut report)?;
            let n = count - last;
            write!(
                report,
                "cycles={count} seconds={} ",
                start.elapsed().as_secs()
            )?;
            r.write(&mut report)?;
            for (k, (name, value, base)) in [
                ("ws", r.ws, prior.ws),
                ("commit", r.commit, prior.commit),
                ("gpu", r.local + r.shared, prior.local + prior.shared),
            ]
            .into_iter()
            .enumerate()
            {
                let change = value as i64 - base as i64;
                if change >= STEP {
                    steps[k] += 1;
                }
                write!(
                    report,
                    " {name}_per_1000={:.0}",
                    change as f64 * 1000. / n as f64
                )?;
            }
            writeln!(report)?;
            prior = r;
            last = count;
        }
    }
    if count < 2000 || start.elapsed().as_secs() > 605 {
        return Err("sampling gap".into());
    }
    let (after, idle_end) = if active_only {
        point(&anchor, &mut report, start, count, "last")?;
        wait(&mut anchor, Instant::now() + Duration::from_secs(5))?;
        point(&anchor, &mut report, start, count, "settled")?;
        (sample(&anchor)?, 0.)
    } else {
        idle(&mut anchor, &mut report, "idle_after")?
    };
    let warm = warmed.ok_or("sampling gap")?;
    let warm_rate = (after.commit as f64 - warm.commit as f64) * 1000. / (count - 200) as f64;
    writeln!(report, "warm_commit_per_1000={warm_rate:.0}")?;
    let ws_peak = prior_ws_peak.max(before.ws).max(after.ws);
    // PrivateUsage snapshots miss brief old/new graphics-device overlap.
    let sampled_peak = prior_commit_peak.max(before.commit).max(after.commit);
    let commit_peak = sampled_peak.max(glass_sys::sample()?.peak_commit as u64);
    const BAR_LIMIT: u64 = 74_000_000;
    let per = |x: u64, y: u64| (x as f64 - y as f64) * 1000. / count as f64;
    let deltas = [
        per(after.ws, before.ws),
        per(after.commit, before.commit),
        per(after.local + after.shared, before.local + before.shared),
    ];
    let cpu_growth = idle_end > idle_start + 0.1;
    let mut repeated = false;
    for (i, name) in ["ws", "commit", "gpu", "rust"].into_iter().enumerate() {
        if let Some((slope, rising)) = trend(&windows, i) {
            repeated |= rising;
            writeln!(
                report,
                "post2900={name} points={} slope_per_1000={slope:.1} consecutive={rising}",
                windows.len()
            )?;
        } else {
            repeated = true;
            writeln!(report, "post2900={name} insufficient_points")?;
        }
    }
    counters(&ui, &mut report)?;
    writeln!(
        report,
        "settled_commit={} reference_40mb={} reference_50mb={} sampled_peak={sampled_peak} ceiling={BAR_LIMIT} within_ceiling={}",
        after.commit,
        after.commit <= 40_000_000,
        commit_peak <= 50_000_000,
        commit_peak <= BAR_LIMIT && ws_peak <= BAR_LIMIT
    )?;
    let review = if bar {
        repeated || commit_peak > BAR_LIMIT || ws_peak > BAR_LIMIT
    } else {
        warm_rate > GROWTH as f64
            || steps.iter().any(|s| *s >= 2)
            || deltas.iter().any(|d| *d > GROWTH as f64)
            || cpu_growth
            || ws_peak > WS_LIMIT
            || commit_peak > COMMIT_SOFT
    };
    let cpu_result = if active_only {
        "unmeasured"
    } else if cpu_growth {
        "true"
    } else {
        "false"
    };
    writeln!(
        report,
        "END cycles={count} replacements={} ws_peak={ws_peak} preferred={} resident_over={} commit_peak={commit_peak} commit_advisory={} cpu_growth={cpu_result} steps={steps:?} net_per_1000={deltas:?} review={review}",
        count / 1000,
        ws_peak <= WS_PREFERRED,
        ws_peak > if bar { BAR_LIMIT } else { WS_LIMIT },
        commit_peak > COMMIT_SOFT
    )?;
    Ok(())
}

/// Accelerated diagnostic only. Compare settled values after warm-up.
/// The regular 100 ms cycle and its budget stay unchanged.
#[test]
#[ignore = "optional hidden churn diagnostic, only on an idle desktop"]
fn warmed_batches() -> Result<()> {
    let ui = Ui::new()?;
    let kinds = [Kind::Bar, Kind::Popup, Kind::Panel, Kind::Overlay];
    let fixtures = kinds
        .map(|kind| plate(&ui, kind))
        .into_iter()
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut anchor = ui.host(Kind::Bar, &fixtures[0], 100, false)?;
    let start = Instant::now();
    let report = |label: &str, host: &Host, count| -> Result<()> {
        let mut line = Vec::new();
        sample(host)?.write(&mut line)?;
        println!(
            "cycle={count} stage={label} elapsed_ms={} handles={} {}",
            start.elapsed().as_millis(),
            glass_sys::handle_count()?,
            String::from_utf8(line)?
        );
        Ok(())
    };
    wait(&mut anchor, Instant::now() + Duration::from_secs(2))?;
    report("initial", &anchor, 0)?;
    for count in 1u64..=4000 {
        if start.elapsed() > Duration::from_secs(120) {
            return Err("sampling gap".into());
        }
        let i = (count - 1) as usize % 4;
        if count.is_multiple_of(1000) {
            report("before_reset_cycle", &anchor, count)?;
        }
        cycle(
            &ui,
            &mut anchor,
            kinds[i],
            &fixtures[i],
            count,
            Instant::now() + Duration::from_millis(10),
        )?;
        if count.is_multiple_of(1000) {
            report("after_reset_cycle", &anchor, count)?;
            wait(&mut anchor, Instant::now() + Duration::from_secs(4))?;
            report("settled", &anchor, count)?;
        }
    }
    Ok(())
}

const PARTS: [&str; 6] = ["window", "tree", "animation", "scroll", "edit", "device"];

fn split_period(part: &str) -> Result<Duration> {
    if !PARTS.contains(&part) {
        return Err("unknown option".into());
    }
    Ok(Duration::from_millis(if part == "device" {
        5000
    } else {
        100
    }))
}
fn point(host: &Host, out: &mut File, start: Instant, count: u64, label: &str) -> Result<()> {
    let r = sample(host)?;
    write!(
        out,
        "stage={label} elapsed_ms={} cycles={count} handles={} ",
        start.elapsed().as_millis(),
        glass_sys::handle_count()?
    )?;
    r.write(out)?;
    writeln!(out)?;
    Ok(())
}

/// Isolate one operation in its own process with identical sampling windows.
pub fn split(part: &str) -> Result<()> {
    let period = split_period(part)?;
    let mut out = File::create(format!("v2-split-{part}.txt"))?;
    writeln!(out, "INCOMPLETE until END")?;
    let ui = Ui::new()?;
    let fixture = plate(&ui, Kind::Panel)?;
    let content = if part == "edit" {
        panel(&ui)?
    } else {
        list(8)?
    };
    let mut host = ui.host(Kind::Panel, &content, 100, false)?;
    let mut scroll = if part == "scroll" {
        Some(Scroll::attach(&host, VIEW, CONTENT)?)
    } else {
        None
    };
    let motion = Motion::resolve(Preset::Default, "split", |_| None, true, false, false);
    let start = Instant::now();
    let deadline = start + Duration::from_secs(180);
    let mut next = 0;
    let mut n = 0u64;
    while Instant::now() < deadline {
        if start.elapsed().as_secs() >= next {
            point(&host, &mut out, start, n, "active")?;
            next += 15;
        }
        let until = (Instant::now() + period).min(deadline);
        let even = n.is_multiple_of(2);
        match part {
            "window" => drop(ui.host(Kind::Panel, &fixture, 100, false)?),
            "tree" => {
                host.set_tree(list(if even { 10 } else { 8 })?)?;
            }
            "animation" => {
                host.animate_tree(list(if even { 10 } else { 8 })?, motion)?;
            }
            "scroll" => {
                scroll
                    .as_mut()
                    .ok_or("missing list")?
                    .scroll_by(if even { 64. } else { -64. }, motion)?;
            }
            "edit" => {
                let mut edit = TextBox::new(&mut host, "Field", [16, 48, 368, 32])?;
                edit.begin_motion(1005)?;
                edit.end_motion()?;
            }
            "device" => {
                ui.simulate_replacement()?;
                host.sync_dpi()?;
            }
            _ => return Err("unknown option".into()),
        }
        n += 1;
        wait(&mut host, until)?;
    }
    if n < 20 || start.elapsed().as_secs() > 185 {
        return Err("sampling gap".into());
    }
    point(&host, &mut out, start, n, "last")?;
    wait(&mut host, Instant::now() + Duration::from_secs(5))?;
    point(&host, &mut out, start, n, "settled")?;
    writeln!(out, "END")?;
    Ok(())
}
#[test]
fn isolated_modes() {
    for p in PARTS {
        assert!(split_period(p).is_ok())
    }
    assert!(split_period("../unexpected").is_err());
}

/// Compare identical 128-snapshot sequences without recreating the device or editor.
#[test]
#[ignore = "short, hidden release-only comparison on an idle desktop"]
fn repeated_bar() -> Result<()> {
    let ui = Ui::new()?;
    let (mut model, mut host) = bar::fixture::Fixture::start(&ui)?;
    std::fs::create_dir_all("../../target/p1-bar")?;
    let mut file = File::create("../../target/p1-bar/v2-repeated-bar.txt")?;
    let start = Instant::now();
    for batch in 0..=8 {
        if batch > 0 {
            for i in 1..=128 {
                let until = Instant::now() + Duration::from_millis(16);
                model.step(&ui, &mut host, i)?;
                wait(&mut host, until)?;
            }
        }
        wait(&mut host, Instant::now() + Duration::from_millis(450))?;
        point(&host, &mut file, start, batch * 128, "repeat")?;
    }
    Ok(())
}

fn counters(ui: &Ui, report: &mut File) -> Result<()> {
    let (raster, factories) = ui.counters();
    write!(
        report,
        "rust_bytes={} raster_calls={raster} factory_calls={factories} ",
        glass_sys::rust_bytes()
    )?;
    Ok(())
}
/// Compare equal phases just before each reset. Least squares in bytes per 1000 cycles.
fn trend(samples: &[(u64, [u64; 4])], index: usize) -> Option<(f64, bool)> {
    if samples.len() < 3 {
        return None;
    }
    let n = samples.len() as f64;
    let x = samples.iter().map(|p| p.0 as f64).sum::<f64>() / n;
    let y = samples.iter().map(|p| p.1[index] as f64).sum::<f64>() / n;
    let mut num = 0.;
    let mut den = 0.;
    for &(cycle, values) in samples {
        let dx = cycle as f64 - x;
        num += dx * (values[index] as f64 - y);
        den += dx * dx;
    }
    let repeated = samples
        .windows(3)
        .any(|w| w[0].1[index] < w[1].1[index] && w[1].1[index] < w[2].1[index]);
    (den > 0.).then_some((1000. * num / den, repeated))
}
#[test]
fn windows_must_be_adjacent() {
    let points = [(2900, [100; 4]), (3900, [200; 4]), (4900, [300; 4])];
    assert_eq!(trend(&points, 1), Some((100., true)));
    let points = [
        (2900, [100; 4]),
        (3900, [200; 4]),
        (4900, [100; 4]),
        (5900, [200; 4]),
    ];
    assert_eq!(trend(&points, 1), Some((20., false)));
    assert!(trend(&points[..2], 0).is_none());
}

#[test]
#[ignore = "isolated replacement diagnostic, run serially"]
fn identical_resets() -> Result<()> {
    let ui = Ui::new()?;
    let (mut model, mut host) = bar::fixture::Fixture::start(&ui)?;
    for i in 0..10 {
        model.step(&ui, &mut host, 900)?;
        wait(&mut host, Instant::now() + Duration::from_millis(500))?;
        let before = glass_sys::rust_bytes();
        ui.simulate_replacement()?;
        host.sync_dpi()?;
        wait(&mut host, Instant::now() + Duration::from_millis(500))?;
        let after = glass_sys::rust_bytes();
        println!(
            "reset={i} before={before} after={after} handles={}",
            glass_sys::handle_count()?
        );
    }
    Ok(())
}
