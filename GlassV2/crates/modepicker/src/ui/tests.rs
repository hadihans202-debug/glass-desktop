//! Window-free checks: the tray guard, click -> request routing on core::Fake, preview refusing,
//! unavailable stats, and offscreen pictures of every panel page and popup (hidden, no window).
use super::look::{self, Frame, Theme};
use super::*;
use crate::core::{BALANCED, ECO, Fake, Fault, SILENT, STANDARD, State, TURBO};
use crate::planner::{
    ai::Source as Link,
    check::{CheckResult, Finding, FixId, Snapshot},
    plan::{Plan as Steps, Source, Step, Suggestion},
};
use crate::stats::{
    Apps, Battery, BatteryPoint, BatteryRun, Hog, Memory, Report, RunEnd, Stats, Timed,
};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime};

type R = std::result::Result<(), Box<dyn std::error::Error>>;

fn fake_picker(mode: i32) -> Picker<Fake> {
    Picker::new(
        Fake::new(mode, STANDARD),
        State::memory(),
        Arc::default(),
        1,
    )
}

fn hog(name: &str, label: &str, cpu: f64, mb: u64) -> Hog {
    Hog {
        name: name.into(),
        label: label.into(),
        path: None,
        cpu,
        bytes: mb * 1_048_576,
        closable: true,
        background: false,
    }
}

#[test]
fn battery_log_shows_seven_completed_plus_current_and_elapsed_time() {
    let mut m = model(false);
    let runs = Arc::make_mut(&mut m.stats.runs);
    runs.insert(0, runs[0].clone());
    let slept = &runs[3];
    assert_eq!(run_time(slept), core::duration(150.));
    assert_eq!(slept.lasted(), Duration::from_secs(108 * 60));
    assert_eq!(m.visible_runs(), 0..8);
    m.run_pick = Some(0);
    Arc::make_mut(&mut m.stats.runs)[7].end = Some(RunEnd::Plugged);
    assert_eq!(m.visible_runs(), 1..8);
    assert_eq!(m.run().map(|(i, _)| i), Some(7));
    m.stats.runs = Arc::default();
    assert!(m.visible_runs().is_empty());
    assert!(m.run().is_none());
}

fn sample_stats(ac: bool) -> Stats {
    fn at<T>(value: T) -> Option<Timed<T>> {
        Some(Timed {
            value,
            at: Instant::now(),
        })
    }
    let now = SystemTime::now();
    let t0 = now - Duration::from_secs(95 * 60);
    let session: Vec<BatteryPoint> = (0..20)
        .map(|i| BatteryPoint {
            when: t0 + Duration::from_secs(i * 300),
            percent: 96 - (i as u8) * 2 - if i > 12 { 3 } else { 0 },
            mode: if i < 8 {
                2
            } else if i < 14 {
                0
            } else {
                2
            },
        })
        .collect();
    let day = Duration::from_secs(86_400);
    let done = |ago: Duration, from: u8, to: u8, mins: u64, asleep: u64, end| {
        let start = now - ago;
        let p = |s: u64, percent: u8| BatteryPoint {
            when: start + Duration::from_secs(s),
            percent,
            mode: 2,
        };
        BatteryRun {
            points: vec![p(0, from), p(mins * 30, (from + to) / 2), p(mins * 60, to)],
            seen: start + Duration::from_secs(mins * 60),
            asleep: Duration::from_secs(asleep * 60),
            end: Some(end),
        }
    };
    let mut runs = vec![
        done(day * 6, 100, 3, 412, 0, RunEnd::Died),
        done(day * 4, 80, 41, 190, 0, RunEnd::Plugged),
        done(day * 3, 95, 60, 150, 42, RunEnd::Unknown),
        done(day * 2, 80, 22, 305, 0, RunEnd::Plugged),
        done(
            day + Duration::from_secs(3600),
            79,
            50,
            118,
            0,
            RunEnd::Plugged,
        ),
        done(
            Duration::from_secs(5 * 3600),
            100,
            64,
            166,
            35,
            RunEnd::Plugged,
        ),
    ];
    let last = session.last().copied();
    runs.push(BatteryRun {
        seen: last.map_or(now, |p| p.when),
        points: session,
        asleep: Duration::ZERO,
        end: if ac { Some(RunEnd::Plugged) } else { None },
    });
    Stats {
        battery: at(Battery {
            percent: Some(if ac { 82 } else { 57 }),
            ac: Some(ac),
            charging: Some(ac),
            rate_mw: Some(if ac { 24_000 } else { -11_000 }),
            remaining_mwh: Some(if ac { 62_000 } else { 43_000 }),
            full_mwh: Some(76_000),
        }),
        report: at(Report {
            design_mwh: 80_000,
            cycles: Some(112),
        }),
        cpu_temp_c: at(48),
        memory: at(Memory {
            load_pct: 62,
            avail_bytes: 6 << 30,
            total_bytes: 16 << 30,
        }),
        apps: at(Arc::new(Apps {
            cpu_total: 23.,
            cpu: vec![
                hog("chrome", "Google Chrome", 9.4, 1900),
                hog("teams", "Microsoft Teams", 4.2, 820),
                hog("code", "Visual Studio Code", 2.8, 760),
                hog("spotify", "Spotify", 1.1, 310),
            ],
            memory: vec![
                hog("chrome", "Google Chrome", 9.4, 1900),
                hog("teams", "Microsoft Teams", 4.2, 820),
                hog("code", "Visual Studio Code", 2.8, 760),
                hog("spotify", "Spotify", 1.1, 310),
            ],
            gpu: Some(vec![hog("chrome", "Google Chrome", 0., 240)]),
        })),
        temps: Arc::new(vec![44, 46, 51, 49, 47, 55, 61, 52, 48, 47, 50, 48]),
        runs: Arc::new(runs),
        summary: None,
        watts: [(2, 9.5), (0, 24.)].into_iter().collect(),
    }
}

fn model(ac: bool) -> Model {
    let mut p = fake_picker(if ac { 3 } else { 2 });
    p.backend.battery.ac = Some(ac);
    let now = crate::hw::now_ms();
    let mut m = Model::new(Status::of(&mut p), sample_stats(ac), now, false);
    m.status.ac = Some(ac);
    m.status.history = vec![
        Change {
            mode: 3,
            reason: Reason::Selected,
            at_ms: now - 120_000,
        },
        Change {
            mode: BALANCED,
            reason: Reason::External,
            at_ms: now - 3_900_000,
        },
    ];
    m.status.last_session = Some(format!("1h 35m{DOT}38% used{DOT}11 W avg"));
    m
}

fn tuned(mut m: Model) -> Model {
    let step = |title: &str, why: &str, action: Option<Action>, selected| Step {
        title: title.into(),
        why: why.into(),
        action,
        selected,
    };
    let plan = Steps {
        steps: vec![
            step(
                "Power mode: Work → Silent",
                "Nothing heavy is running: saves battery",
                Some(Action::Mode(2)),
                true,
            ),
            step(
                "GPU mode: keep Standard",
                "Plugged in: the RTX 4070 is free to help",
                None,
                true,
            ),
            step(
                "Charge limit: 100% → 80%",
                "Charging to 100% every day wears the battery faster",
                Some(Action::Charge(80)),
                true,
            ),
            step(
                "Ask 2 background apps to close",
                "Spotify, Microsoft Teams · Memory is 82% full",
                Some(Action::Close(Vec::new())),
                false,
            ),
        ],
    };
    m.tune.key_saved = true;
    m.tune.suggestion = Some(Some(Suggestion {
        plan: plan.clone(),
        source: Source::Rules(Some(crate::planner::ai::Problem::Offline)),
    }));
    m.tune.review = Some(plan);
    m.tune.kept = vec!["teams".into()];
    m.tune.check.snap = Some(Snapshot {
        text: String::new(),
        summary: vec![
            ("Windows".into(), "11 Pro 24H2 · up 3 days".into()),
            ("Errors (24 h)".into(), "12 kinds, 41 events".into()),
            ("Drivers".into(), "2 with problems".into()),
            ("Disks".into(), "C: 61% used · healthy".into()),
        ],
        ..Snapshot::default()
    });
    m.tune.check.result = Some(CheckResult {
        summary: Some("Mostly healthy; one driver keeps failing".into()),
        findings: vec![
            Finding {
                problem: "Bluetooth service stops after sleep".into(),
                why: Some("The Bluetooth Support Service is set to start automatically but is stopped, so devices don't reconnect after the laptop wakes up.".into()),
                advice: Some("Update the Intel wireless driver from ASUS support.".into()),
                fix: Some(FixId::BluetoothRestart),
                target: None,
                source_hints: vec![],
            },
            Finding {
                problem: "Old temp files take 3 GB".into(),
                why: Some("Files older than a week in the temp folder.".into()),
                advice: None,
                fix: Some(FixId::TempClear),
                target: None,
                source_hints: vec![],
            },
        ],
        sources: vec![Link { uri: "https://support.microsoft.com/".into(), title: "Microsoft Support".into() }],
        searched: true,
    });
    m.tune.check.pick = Some(0);
    m
}

#[test]
fn tray_click_always_toggles_except_true_repeats() {
    use TrayClick::*;
    let mut g = TrayGuard::default();
    assert_eq!(g.click(5_000, false), Open, "a first click opens");
    assert_eq!(g.click(5_200, true), Ignore, "a double-click's second half");
    assert_eq!(g.click(6_000, true), Close, "a later click closes");
    // The old 400 ms lock-out after any close swallowed this quick reopen.
    assert_eq!(
        g.click(6_380, false),
        Open,
        "closing by the icon never blocks reopening"
    );
    assert_eq!(g.click(9_000, true), Close);
    // Focus left the panel because the icon itself was pressed: its click must not reopen.
    g.blurred(20_000);
    assert_eq!(g.click(20_150, false), Ignore);
    assert_eq!(g.click(20_700, false), Open, "the next click opens");
    // A click elsewhere closed it long ago: the icon opens at once.
    g.blurred(30_000);
    assert_eq!(g.click(31_000, false), Open);
    // A blur is used once, and a stale one never blocks.
    g.blurred(40_000);
    assert_eq!(
        g.click(40_100, true),
        Close,
        "still open: the click closes it"
    );
    assert_eq!(g.click(41_000, false), Open);
}

#[test]
fn taskbar_focus_is_the_tray_not_a_click_outside() {
    for c in [
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "TopLevelWindowForOverflowXamlIsland",
    ] {
        assert!(super::app::is_taskbar(c), "{c}");
    }
    for c in ["Windows.UI.Core.CoreWindow", "Chrome_WidgetWin_1", ""] {
        assert!(!super::app::is_taskbar(c), "{c}");
    }
}

fn render_home(m: &Model) -> std::result::Result<Frame, Box<dyn std::error::Error>> {
    let ui = glass_ui::Ui::new()?;
    panel::render(&ui, Theme::new(false), m, None, 0)
}

/// Clicks on the panel reach core as the right requests (Fake backend: nothing real).
#[test]
fn clicks_route_to_requests_on_fake() -> R {
    let ui = glass_ui::Ui::new()?;
    let mut p = fake_picker(BALANCED);
    let mut m = Model::new(Status::of(&mut p), sample_stats(true), 1, false);
    let click = |m: &Model, act: Act| -> std::result::Result<Act, Box<dyn std::error::Error>> {
        let f = panel::render(&ui, Theme::new(true), m, None, 0)?;
        let h = f.find(&act).ok_or("no target for the click")?;
        Ok(f.act(h.id).ok_or("target without an action")?)
    };
    // Home: the Turbo cell in the hero's track.
    let a = click(&m, Act::Plan(Plan::Turbo))?;
    let cmd = command(&a, &m).ok_or("not routed")?;
    let r = handle(&mut p, cmd, 2);
    let Some(Reply::Queued { id, .. }) = r.first().cloned() else {
        return Err("plan not queued".into());
    };
    let done = p.work(Duration::ZERO, 3).ok_or("no work")?;
    assert_eq!((done.id, done.outcome), (id, Outcome::Confirmed));
    assert_eq!(p.backend.modes_sent, vec![TURBO]);

    // GPU page: Eco with nothing on the RTX switches straight away.
    m.view = View::Gpu;
    m.status = Status::of(&mut p);
    let a = click(&m, Act::Gpu(ECO))?;
    let r = handle(&mut p, command(&a, &m).ok_or("not routed")?, 4);
    assert!(matches!(
        r.first(),
        Some(Reply::Gpu {
            step: GpuStep::Switch,
            ..
        })
    ));
    p.work(Duration::ZERO, 5).ok_or("no gpu work")?;
    assert_eq!(p.backend.gpus_sent, vec![ECO]);

    // Charge limit page: 85 %.
    m.view = View::Limit;
    let a = click(&m, Act::Limit(85))?;
    let r = handle(&mut p, command(&a, &m).ok_or("not routed")?, 6);
    assert_eq!(r, vec![Reply::Limit(Ok(85))]);
    assert_eq!(p.backend.charges_set, vec![85]);

    // A planner step goes through the same queue.
    let (tx, rx) = mpsc::channel();
    handle(&mut p, Cmd::Act(Action::Mode(2), tx), 7);
    assert!(rx.recv()?);
    assert_eq!(p.backend.modes_sent, vec![TURBO, 2]);
    Ok(())
}

/// The worker loop answers, publishes status and ends on Exit.
#[test]
fn worker_serves_until_exit() -> R {
    let (tx, rx) = mpsc::channel();
    let (out_tx, out_rx) = mpsc::channel();
    let p = fake_picker(BALANCED);
    let t = std::thread::spawn(move || {
        serve(p, rx, move |r, s| drop(out_tx.send((r, s))), || 1_000);
    });
    tx.send(Cmd::Plan(Plan::Turbo, None))?;
    tx.send(Cmd::Event(Event::Exit))?;
    t.join().map_err(|_| "worker panicked")?;
    let all: Vec<(Vec<Reply>, Status)> = out_rx.iter().collect();
    assert!(all.iter().any(|(replies, status)| matches!(
        replies.as_slice(),
        [Reply::Queued { id, .. }, Reply::Done(d)] if *id == d.id && status.mode() == Some(TURBO)
    )), "a single pick should not publish the previous plan between input and readback");
    assert!(
        all.iter()
            .flat_map(|a| &a.0)
            .any(|r| matches!(r, Reply::Queued { .. }))
    );
    assert!(
        all.iter()
            .flat_map(|a| &a.0)
            .any(|r| matches!(r, Reply::Done(d) if d.outcome == Outcome::Confirmed))
    );
    assert_eq!(all.last().and_then(|a| a.1.mode()), Some(TURBO));
    Ok(())
}

/// Picks already waiting reach core before its queue runs, so only the newest is sent.
#[test]
fn worker_runs_only_the_newest_waiting_pick() -> R {
    let (tx, rx) = mpsc::channel();
    let (out_tx, out_rx) = mpsc::channel();
    tx.send(Cmd::Mode(TURBO))?;
    tx.send(Cmd::Mode(SILENT))?;
    let p = fake_picker(BALANCED);
    let t = std::thread::spawn(move || {
        serve(p, rx, move |r, s| drop(out_tx.send((r, s))), || 1_000);
    });
    let mut done = Vec::new();
    while !done.iter().any(|d: &Done| d.request.mode == Some(SILENT)) {
        let (r, _) = out_rx.recv_timeout(Duration::from_secs(10))?;
        done.extend(r.into_iter().filter_map(|r| match r {
            Reply::Done(d) => Some(d),
            _ => None,
        }));
    }
    tx.send(Cmd::Event(Event::Exit))?;
    t.join().map_err(|_| "worker panicked")?;
    assert!(
        !done
            .iter()
            .any(|d| d.request.mode == Some(TURBO) && d.outcome == Outcome::Confirmed),
        "{done:?}"
    );
    Ok(())
}

/// Preview: Hw::preview refuses every write; the UI reports it and nothing is sent.
#[test]
fn preview_never_writes() {
    let mut p = Picker::new(crate::hw::Hw::preview(), State::memory(), Arc::default(), 1);
    assert_eq!(
        handle(&mut p, Cmd::Limit(80), 2),
        vec![Reply::Limit(Err(LimitError::Device(Fault::Preview)))]
    );
    let (tx, rx) = mpsc::channel();
    handle(&mut p, Cmd::Act(Action::Charge(80), tx), 3);
    assert_eq!(rx.recv().ok(), Some(false));
    handle(&mut p, Cmd::Mode(TURBO), 4);
    if let Some(d) = p.work(Duration::ZERO, 5) {
        assert!(
            matches!(d.outcome, Outcome::Failed(_) | Outcome::Already),
            "{:?}",
            d.outcome
        );
    }
    let r = handle(&mut p, Cmd::Trip(true), 6);
    assert_eq!(
        r,
        vec![Reply::Trip {
            on: true,
            ok: false
        }]
    );
}

/// Missing or stale readings show as "—" / unavailable, never as zero.
#[test]
fn unavailable_stats_render_as_unavailable() -> R {
    let mut p = fake_picker(BALANCED);
    p.backend.config = None;
    p.refresh(2);
    let m = Model::new(Status::of(&mut p), Stats::default(), 1, false);
    let cells = stat_cells(&m);
    for (v, _) in &cells {
        assert_eq!(v, "—");
    }
    let empty = Model::new(Status::default(), Stats::default(), 1, false);
    assert_eq!(stat_cells(&empty)[3].1, "LIMIT —", "no reading is not 0%");
    assert_eq!(battery_line(&m), "Battery unavailable");
    assert_eq!(m.friendly(), "G-Helper unavailable");
    assert_eq!(m.estimate(BALANCED), None);
    let f = render_home(&m)?;
    assert!(
        f.find(&Act::Plan(Plan::Turbo)).is_none(),
        "no plans without G-Helper"
    );
    assert!(f.find(&Act::Open(View::Cpu)).is_some());
    let mut m = m;
    m.view = View::Cpu;
    assert_eq!(panel::page(&m, View::Cpu).rows[0].title, "Looking…");
    Ok(())
}

#[test]
fn warnings_held_for_a_game_show_only_if_still_true() {
    assert_eq!(
        after_game(Notice::BatteryLow(19), false, Some(12)),
        Some(Notice::BatteryLow(12))
    );
    assert_eq!(after_game(Notice::BatteryCritical(9), true, Some(9)), None);
    assert_eq!(after_game(Notice::WeakCharger(50), false, None), None);
    assert_eq!(
        after_game(Notice::Calibration(2), true, None),
        Some(Notice::Calibration(2))
    );
}

#[test]
fn back_follows_v1() {
    assert_eq!(
        View::Session.back(),
        View::Home,
        "opened from the battery module"
    );
    assert_eq!(View::Review.back(), View::Plan);
    assert_eq!(View::Finding.back(), View::Check);
    assert_eq!(View::Key.back(), View::Tune);
    assert_eq!(View::Cpu.back(), View::Home);
}

/// A hidden host (never shown) takes every page: sizes and keys are valid for a real window.
#[test]
fn pages_fit_a_hidden_host() -> R {
    let ui = glass_ui::Ui::new()?;
    let m = tuned(model(true));
    let f = panel::render(&ui, Theme::new(false), &m, None, 0)?;
    let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
    assert!(!host.visible());
    for v in [
        View::Gpu,
        View::Limit,
        View::Tune,
        View::Review,
        View::Check,
        View::Home,
    ] {
        let mut m = m.clone();
        m.view = v;
        host.set_tree(panel::render(&ui, Theme::new(false), &m, None, 0)?.tree)?;
    }
    // A long page on a short screen: the band binds to the input and scrolls its full overflow.
    let mut m = m.clone();
    m.more = extras_shown();
    m.view = View::Hardware;
    m.max_h = 520;
    let f = panel::render(&ui, Theme::new(false), &m, None, 0)?;
    let (top, vp, rows) = f.scroll.ok_or("no scrolling band")?;
    host.set_tree(f.tree.clone())?;
    let mut input = glass_ui::Input::default();
    input.viewport(&host, top, Some((vp, rows)))?;
    let sc = input.scroller().ok_or("no scroller")?;
    let over = (host.layer(rows)?.Size()?.Y - host.layer(vp)?.Size()?.Y) / host.scale();
    assert!(over > 100. && (sc.limit() / host.scale() - over).abs() < 1.);
    assert!(f.card[3] + 24 <= 520);
    assert!(!host.visible());
    Ok(())
}

// ---- Pictures ----

fn wallpaper(
    w: u32,
    h: u32,
    light: bool,
) -> std::result::Result<glass_ui::Node, Box<dyn std::error::Error>> {
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    let (a, b) = if light {
        ([0xc8u32, 0xd8, 0xf0], [0xf0u32, 0xd8, 0xe0])
    } else {
        ([0x31, 0x4b, 0x93], [0x91, 0x53, 0x9e])
    };
    for y in 0..h {
        for x in 0..w {
            let t = (x + y) as f32 / (w + h) as f32;
            let c = |i: usize| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t) as u8;
            bgra.extend([c(2), c(1), c(0), 255]);
        }
    }
    Ok(glass_ui::Node::leaf(
        w,
        h,
        glass_ui::Paint::Image {
            width: w,
            height: h,
            bgra: bgra.into(),
        },
    )?)
}

fn shoot(ui: &glass_ui::Ui, dir: &std::path::Path, name: &str, f: &Frame, light: bool) -> R {
    let (w, h) = f.tree.size();
    let root = glass_ui::Node::leaf(w, h, glass_ui::Paint::Empty)?.with_children(vec![
        (0, 0, wallpaper(w, h, light)?),
        (0, 0, f.tree.clone()),
    ])?;
    for scale in [100u32, 150] {
        let file = dir.join(format!(
            "{name}-{}-{scale}.png",
            if light { "light" } else { "dark" }
        ));
        glass_ui::diagnostics::png(
            &file,
            (w * scale + 50) / 100,
            (h * scale + 50) / 100,
            ui.offscreen(&root, scale)?,
        )?;
    }
    Ok(())
}

/// Offscreen pictures of the panel, every ported page and the popups, light and dark, 1x and 1.5x.
#[test]
fn pictures() -> R {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/modepicker-pictures");
    std::fs::create_dir_all(&dir)?;
    let ui = glass_ui::Ui::new()?;
    let ac = tuned(model(true));
    let bat = tuned(model(false));
    let pages = [
        (View::Cpu, "cpu"),
        (View::Mem, "mem"),
        (View::Gpu, "gpu"),
        (View::Limit, "limit"),
        (View::Session, "session"),
        (View::History, "history"),
        (View::Tune, "tune"),
        (View::Perf, "perf"),
        (View::Batt, "batt"),
        (View::Plan, "plan"),
        (View::Review, "review"),
        (View::Key, "key"),
        (View::Check, "check"),
        (View::Finding, "finding"),
        (View::Snap, "snap"),
    ];
    let plugged = card::notice(
        &Notice::Plugged {
            limit_back: false,
            session: Some(core::SessionStats {
                minutes: 95,
                used_pct: 38,
                watts: 11.2,
            }),
        },
        &ac,
    );
    let mut low = bat.clone();
    low.stats.battery = low.stats.battery.map(|mut b| {
        b.value.percent = Some(14);
        b
    });
    let cards = [
        ("popup-plugged", plugged, &ac),
        (
            "popup-unplugged",
            card::notice(&Notice::Unplugged, &bat),
            &bat,
        ),
        (
            "popup-low",
            card::notice(&Notice::BatteryLow(14), &low),
            &low,
        ),
        (
            "popup-weak",
            card::notice(&Notice::WeakCharger(41), &ac),
            &ac,
        ),
        ("popup-calibration", card::calibration(&bat, 2), &bat),
        (
            "popup-gpu-restart",
            card::gpu(GpuStep::ConfirmRestart, core::ULTIMATE, &[]).ok_or("no card")?,
            &ac,
        ),
        (
            "popup-gpu-eco",
            card::gpu(GpuStep::ConfirmEco, ECO, &["Google Chrome".into()]).ok_or("no card")?,
            &ac,
        ),
        ("popup-limit", card::limit(&Ok(85)), &ac),
        ("popup-trip", card::trip(&ac, true, true), &ac),
        (
            "popup-close",
            card::confirm_close(
                "PERFORMANCE",
                "Free memory and go fast?",
                &["Google Chrome".into(), "Spotify".into()],
                "Do it",
                "Turbo",
                Act::TuneRun(true),
            ),
            &ac,
        ),
        (
            "popup-fix",
            card::fix_confirm(
                "Restart the Bluetooth service",
                "Bluetooth devices disconnect for a moment",
            ),
            &ac,
        ),
    ];
    for light in [false, true] {
        let t = Theme::new(light);
        shoot(
            &ui,
            &dir,
            "home-ac",
            &panel::render(&ui, t, &ac, None, 0)?,
            light,
        )?;
        shoot(
            &ui,
            &dir,
            "home-battery",
            &panel::render(&ui, t, &bat, None, 0)?,
            light,
        )?;
        let mut busy = ac.clone();
        busy.switching = Some(Switching {
            plan: Plan::Turbo,
            id: Some(1),
            line: pending_line("Turbo", Some("Work")),
            done: false,
            ok: false,
        });
        busy.status.trip = true;
        shoot(
            &ui,
            &dir,
            "home-switching",
            &panel::render(&ui, t, &busy, None, 0)?,
            light,
        )?;
        let empty = Model::new(Status::default(), Stats::default(), 1, false);
        shoot(
            &ui,
            &dir,
            "home-unavailable",
            &panel::render(&ui, t, &empty, None, 0)?,
            light,
        )?;
        for (v, name) in pages {
            let mut m = ac.clone();
            m.view = v;
            shoot(
                &ui,
                &dir,
                &format!("page-{name}"),
                &panel::render(&ui, t, &m, None, 0)?,
                light,
            )?;
        }
        // The battery log: on battery now, an older run picked, nothing logged yet.
        let mut now_on = bat.clone();
        now_on.view = View::Session;
        let mut picked = now_on.clone();
        picked.run_pick = Some(0);
        let mut none = ac.clone();
        none.view = View::Session;
        none.stats.runs = Arc::default();
        for (name, m) in [
            ("page-session-battery", &now_on),
            ("page-session-picked", &picked),
            ("page-session-empty", &none),
        ] {
            shoot(&ui, &dir, name, &panel::render(&ui, t, m, None, 0)?, light)?;
        }
        for (name, c, m) in &cards {
            shoot(
                &ui,
                &dir,
                name,
                &card::render(&ui, t, c, m, None, None, 0.6, 9)?,
                light,
            )?;
        }
        // The V1 extras: the fuller home, Settings' tabs, Sound and their popups.
        let mut x = ac.clone();
        x.more = extras_shown();
        let f = panel::render(&ui, t, &x, None, 0)?;
        shoot(&ui, &dir, "home-extras", &f, light)?;
        for (v, name) in [
            (View::Alerts, "alerts"),
            (View::System, "system"),
            (View::Animations, "animations"),
            (View::Hardware, "hardware"),
            (View::Fans, "fans"),
            (View::Admin, "admin"),
            (View::Sound, "sound"),
        ] {
            let mut m = x.clone();
            m.view = v;
            let f = panel::render(&ui, t, &m, None, 0)?;
            shoot(&ui, &dir, &format!("page-{name}"), &f, light)?;
        }
        for (name, c) in extra_cards() {
            let f = card::render(&ui, t, &c, &x, None, None, 0.6, 9)?;
            shoot(&ui, &dir, name, &f, light)?;
        }
        // Extras v2: the Tools grid, every new page and its popups.
        for (v, name) in [
            (View::Tools, "tools"),
            (View::Awake, "awake"),
            (View::Cleanup, "cleanup"),
            (View::Notes, "notes"),
            (View::Snippets, "snippets"),
            (View::AlertLog, "alert-log"),
            (View::Refresh, "refresh"),
            (View::Bluetooth, "bluetooth"),
            (View::Apps, "apps"),
            (View::Wifi, "wifi"),
            (View::Hotkeys, "hotkeys"),
            (View::Clips, "clips30"),
            (View::Layouts, "layouts"),
            (View::Outputs, "outputs"),
        ] {
            let mut m = x.clone();
            m.view = v;
            let f = panel::render(&ui, t, &m, None, 0)?;
            shoot(&ui, &dir, &format!("page-{name}"), &f, light)?;
        }
        for (name, c) in v2_cards(&x) {
            let f = card::render(&ui, t, &c, &x, None, None, 0.6, 9)?;
            shoot(&ui, &dir, name, &f, light)?;
        }
        let mut m = x.clone();
        m.view = View::Notes;
        m.more.v2.notes.clear();
        let f = panel::render(&ui, t, &m, None, 0)?;
        shoot(&ui, &dir, "page-notes-empty", &f, light)?;
        // The tray icon's right-click menu, the second row hovered.
        let f = super::tray_menu::render(&ui, t, "Balanced · 87%", None)?;
        let hovered = f.keys().get(1).copied();
        let f = super::tray_menu::render(&ui, t, "Balanced · 87%", hovered)?;
        shoot(&ui, &dir, "tray-menu", &f, light)?;
    }
    Ok(())
}

fn extras_shown() -> Extras {
    let mut s = crate::extras::Settings::default();
    s.values.insert("feature_gpu".into(), "0".into());
    s.values.insert("anim_popups_speed".into(), "1.35".into());
    s.tweaks = Some(
        [
            ("gamebar", true),
            ("windowed", false),
            ("mouse", true),
            ("transparency", false),
            ("hibernate", true),
            ("screenoff", true),
            ("dark", true),
            ("helper", true),
        ]
        .into_iter()
        .collect(),
    );
    s.values.insert("kb_level".into(), "2".into());
    s.values.insert("kb_2".into(), "0".into());
    s.values.insert("kb_1".into(), "3".into());
    Extras {
        settings: s,
        awake: Some(2.4),
        shaders: Some(1_288_490_189),
        clips: Some(0),
        snippets: 3,
        pinned: 1,
        sound: Some(Sound {
            output: "Speakers (Realtek(R) Audio)".into(),
            volume: 64,
            muted: false,
            apps: vec![(11, "Spotify".into(), 80), (12, "Discord".into(), 45)],
        }),
        // Spotify's icon (a green square); Discord has none yet: its row shows the app glyph.
        sound_icons: vec![(11, 8, 8, [0x54, 0xb9, 0x1d, 0xff].repeat(64).into())],
        bt: vec![("WH-1000XM5".into(), 80)],
        count: None,
        panel: None,
        fans: Some(crate::ui::Fans {
            rpm: [Some(3400), Some(0)],
            curves: [
                Some([30, 50, 60, 65, 70, 75, 80, 85, 0, 0, 12, 18, 25, 35, 50, 75]),
                None,
            ],
            clocks: Some((1410, 2835)),
        }),
        helper: (true, true),
        admin_scan: 0,
        admin_rows: None,
        allowed: vec![r"C:\Program Files\Wireshark\Wireshark.exe".into()],
        v2: v2_shown(),
    }
}

/// Extras v2's pages with made-up data (no real notes or snippets).
fn v2_shown() -> crate::extras::v2::Shown {
    use crate::extras::v2::{self, AwakeRun, Clean, Hotkey, Until};
    let now = crate::hw::now_ms();
    let notes = "2026-12-19 09:12  [pin] Bring the charger\r\n\
                 2026-12-19 09:30  [ ] Renew the domain\r\n\
                 2026-12-19 09:31  [x] Update the GPU driver\r\n\
                 2026-12-19 10:02  Call the garage, remind me in 2 h\r\n";
    let snippets = "[Work]\r\n;sig = Kind regards,\\nSam\r\n;addr = 1 Example Street\r\n\
                    [Games]\r\n;gg = good game, {time}\r\n";
    v2::Shown {
        awake: Some(AwakeRun {
            until: Until::Minutes(60),
            since: now - 12 * 60_000,
        }),
        cleanup: Clean::ALL
            .iter()
            .zip([1_288_490_189, 0, 734_003_200, 2_147_483_648, 351_272_960])
            .map(|(c, b)| (*c, b))
            .collect(),
        freed: vec![
            (now - 3 * 86_400_000, 1_073_741_824),
            (now - 3_600_000, 524_288_000),
        ],
        notes: v2::parse_notes(notes),
        snippets: v2::parse_snippets(snippets),
        alert_log: vec![
            (now - 7_200_000, "Memory is almost full".into()),
            (now - 600_000, "WH-1000XM5 is low".into()),
        ],
        bt: vec![
            ("bt1".into(), "WH-1000XM5".into(), Some(18)),
            ("bt2".into(), "MX Master 3S".into(), None),
        ],
        bt_hist: [("WH-1000XM5".to_owned(), vec![64, 40, 18])].into(),
        paused: vec!["Discord".into()],
        net: Some([Some(true), Some(true), Some(true), Some(false), None]),
        signal: vec![80, 80, 60, 60, 40, 60, 80, 80, 100, 80],
        hotkeys: v2::HOTKEYS
            .iter()
            .map(|(h, _, _, d)| (*h, (*d).to_owned(), *h != Hotkey::Search))
            .collect(),
        outputs: vec![
            ("o1".into(), "Speakers (Realtek(R) Audio)".into(), true),
            ("o2".into(), "Headphones (WH-1000XM5)".into(), false),
        ],
        mic_muted: Some(true),
        eq: Some(1),
        eq_installed: true,
        hz_rules: [("chrome".to_owned(), 60)].into(),
        clips30: Some(true),
        ..Default::default()
    }
}

fn v2_cards(m: &Model) -> Vec<(&'static str, card::Card)> {
    use super::pages2 as p;
    use crate::extras::v2::{self, Clean, Net};
    vec![
        (
            "popup-v2-clean-bin",
            p::clean_ask(Clean::RecycleBin, Some(2_147_483_648)),
        ),
        ("popup-v2-cleaned", p::cleaned(Clean::Browsers, 734_003_200)),
        (
            "popup-v2-reminder",
            p::reminder("Call the garage, remind me in 2 h"),
        ),
        ("popup-v2-bt-low", p::bt_low("WH-1000XM5", 18)),
        ("popup-v2-health", p::health(78)),
        ("popup-v2-app", p::app_ask("Discord", "Discord", false)),
        ("popup-v2-trim", p::trimmed(5_120, 6_830)),
        ("popup-v2-wifi", p::wifi_fixed(Net::Dns, true, None)),
        (
            "popup-v2-cheats",
            p::cheats(&v2::cheat_sheet(&m.more.v2.hotkeys)),
        ),
        ("popup-v2-eq", p::eq_done("Bass boost", true)),
        ("popup-v2-awake", p::awake_for("1 hour · 48 min left")),
    ]
}

fn extra_cards() -> Vec<(&'static str, card::Card)> {
    let rtx = crate::extras::RtxApp {
        name: "Discord".into(),
        label: "Discord".into(),
        path: Some(r"C:\Apps\Discord.exe".into()),
        preference: false,
    };
    let hot = card::HeatApp {
        name: "chrome".into(),
        label: "Google Chrome".into(),
        cpu: 41,
        closable: true,
        background: false,
    };
    vec![
        ("popup-heat", card::heat(94, Some(hot), true)),
        ("popup-heat-none", card::heat(94, None, false)),
        (
            "popup-memory",
            card::memory(93, &[("chrome".into(), "Google Chrome".into(), 3 << 30)]),
        ),
        ("popup-rtx", card::rtx_watch(&rtx)),
        ("popup-sleep", card::sleep_drain(12, 150.)),
        ("popup-break", card::break_reminder(125.)),
        ("popup-disk", card::disk(14 << 30)),
        ("popup-restart", card::restart_reminder(5, true)),
        ("popup-awake", card::awake_start()),
        ("popup-hibernate", card::awake_away()),
        ("popup-optimized", card::optimized(734_003_200, 2)),
        (
            "popup-shaders",
            card::shaders_offer(1_288_490_189, Some("32.0.15.6094")),
        ),
        ("popup-wifi", card::wifi_done(false, true, None)),
        ("popup-end", card::end_task("Google Chrome", "chrome", true)),
        ("popup-force", card::force_ask("Notepad", 42)),
        ("popup-audio-fixing", card::audio_fixing()),
        (
            "popup-audio-done",
            card::audio_done(Some("Speakers (Realtek(R) Audio)"), None),
        ),
        (
            "popup-audio-declined",
            card::audio_done(None, Some("declined")),
        ),
        (
            "popup-admin-ask",
            card::admin_ask(&crate::helper::Action::NetReset),
        ),
        (
            "popup-admin-done",
            card::admin_done(
                &crate::helper::Action::CleanWindowsTemp,
                &Ok("ok 734003200".into()),
            ),
        ),
        ("popup-fans-max", card::fans_max_ask()),
        ("popup-helper-install", card::helper_install()),
        ("popup-headphones", card::headphones_gone(false)),
        ("popup-quiet-wake", card::quiet_wake(Some("Cafe Wi-Fi"))),
    ]
}

/// Frame budget: a render plus a hidden host's re-layout for hover, data and page changes.
#[test]
fn frame_time() -> R {
    let ui = glass_ui::Ui::new()?;
    let t = Theme::new(false);
    let m = tuned(model(false));
    let f = panel::render(&ui, t, &m, None, 0)?;
    let mut host = ui.host(glass_ui::Kind::Popup, &f.tree, 0, false)?;
    let motion = glass_ui::Motion::resolve(
        glass_ui::Preset::Default,
        "menus",
        |_| None,
        true,
        false,
        false,
    );
    let mut worst = Duration::ZERO;
    let mut total = Duration::ZERO;
    let mut n = 0;
    for v in [View::Home, View::Session, View::Limit, View::Home] {
        let mut m = m.clone();
        m.view = v;
        for hover in [None, Some(1000 * (v as usize + 1) + 5), None] {
            let t0 = Instant::now();
            let f = panel::render(&ui, t, &m, hover, 0)?;
            host.animate_tree(f.tree, motion)?;
            let d = t0.elapsed();
            worst = worst.max(d);
            total += d;
            n += 1;
        }
    }
    let close = Instant::now();
    host.stagger(super::look::ROOT, 0, true, motion)?;
    let close = close.elapsed();
    eprintln!(
        "frame_time: avg {:?}, worst {worst:?}, close {close:?}",
        total / n
    );
    // A 60 Hz frame in a release build; debug builds are far slower.
    let budget = Duration::from_millis(if cfg!(debug_assertions) { 200 } else { 16 });
    assert!(total / n < budget && close < Duration::from_millis(5));
    assert!(!host.visible());
    Ok(())
}

// ---- Motion ----

fn sizes(n: &glass_ui::Node, out: &mut Vec<(u32, u32)>) {
    out.push(n.size());
    for c in n.children() {
        sizes(c, out);
    }
}

/// The card's content (look::BODY): the last child of the window's tree, at its origin.
fn body(f: &Frame) -> &[glass_ui::Node] {
    let body = f.tree.children().last().expect("body");
    assert_eq!((body.origin(), body.size()), ((0, 0), f.tree.size()));
    body.children()
}

/// Page change Home -> Sound -> Home: every row sits in the card, inside BODY (never beside the
/// plate), padding never moves BODY (its rows don't ride a FLIP), and BODY is clipped to SHELL's
/// own animated geometry, so nothing draws outside the plate while it resizes.
#[test]
fn page_change_stays_inside_plate() -> R {
    use windows::UI::Composition::{CompositionGeometricClip, CompositionRoundedRectangleGeometry};
    use windows_core::Interface;
    let ui = glass_ui::Ui::new()?;
    let t = Theme::new(false);
    let mut m = tuned(model(true));
    let home = panel::render(&ui, t, &m, None, 0)?;
    m.view = View::Sound;
    let sound = panel::render(&ui, t, &m, None, 0)?;
    let pad = home.tree.size().1 - sound.tree.size().1;
    for f in [&home, &sound, &sound.padded(pad)?] {
        // Shadows and SHELL, then BODY: no row is a sibling of the plate.
        assert_eq!(f.tree.children().len(), 5);
        let [cx, cy, cw, ch] = f.card;
        for n in body(f) {
            let ((x, y), (w, h)) = (n.origin(), n.size());
            assert!(x >= cx && y >= cy && x + w <= cx + cw && y + h <= cy + ch);
        }
    }
    let mut host = ui.host(glass_ui::Kind::Popup, &home.tree, 0, false)?;
    let motion = glass_ui::Motion::resolve(
        glass_ui::Preset::Default,
        "menus",
        |_| None,
        true,
        false,
        false,
    );
    host.animate_tree(sound.padded(pad)?.tree, motion)?;
    look::clip_to_plate(&host)?;
    let geo = |h: &glass_ui::Host,
               id|
     -> Result<CompositionRoundedRectangleGeometry, Box<dyn std::error::Error>> {
        let clip: CompositionGeometricClip = h.layer(id)?.Clip()?.cast()?;
        Ok(clip.Geometry()?.cast()?)
    };
    let (plate, mask) = (geo(&host, look::SHELL)?, geo(&host, look::BODY)?);
    assert_eq!(mask.CornerRadius()?, plate.CornerRadius()?);
    // Growing back keeps the same binding (rebinding is idempotent).
    host.animate_tree(home.tree.clone(), motion)?;
    look::clip_to_plate(&host)?;
    assert_eq!(geo(&host, look::BODY)?, mask);
    Ok(())
}

/// What the app animates without re-rendering is marked, press targets carry their parts,
/// hover fills tint, a padded frame keeps its hits, Liquid stretches the blob, a held toggle
/// stretches its knob.
#[test]
fn motion_marks_groups_and_shapes() -> R {
    let ui = glass_ui::Ui::new()?;
    let t = Theme::new(false);
    let m = tuned(model(true));
    let f = panel::render(&ui, t, &m, None, 0)?;
    let k = &f.marks;
    assert_eq!(
        (
            k.counts.len(),
            k.sliders.len(),
            k.names.len(),
            k.tints.len()
        ),
        (4, 1, 2, 2)
    );
    assert!(k.blob.is_some() && k.plan == k.blob);
    let close = f.find(&Act::Close).ok_or("close")?;
    let plan = f
        .hits
        .iter()
        .find(|h| matches!(h.act, Act::Plan(_)))
        .ok_or("plan")?;
    // A plan icon's hover is a fill plus the named label (no re-render).
    assert!(f.fill_only(None, Some(close.id)) && f.fill_only(Some(close.id), Some(plan.id)));
    assert!(k.plan_icons.contains(&plan.id));
    let (label, w, rest) = k.plan_label.ok_or("plan label")?;
    let named = panel::render(&ui, t, &m, Some(plan.id), 0)?;
    assert_eq!(named.marks.plan_label.map(|l| l.0), Some(label));
    let Act::Plan(p) = plan.act else {
        return Err("plan act".into());
    };
    // Every text the label shows has the same size, so `replace` swaps only its sprite.
    assert_eq!(
        panel::plan_label(&ui, t, rest, w)?.size(),
        panel::plan_label(&ui, t, plan_title(p), w)?.size()
    );
    // No Home target re-renders on hover any more.
    assert!(f.hits.iter().all(|h| f.fill_only(None, Some(h.id))));
    // First open: every content node cascades in, 30 ms per 48 DIP band, at most 8 steps.
    assert!(k.rows.len() > 20 && k.rows.iter().any(|r| r.0 == label));
    let (a, b, c) = (look::row_in(0), look::row_in(100), look::row_in(5000));
    assert_eq!((a.delay, b.delay, c.delay), (0., 60., 240.));
    assert!((8. ..=14.).contains(&a.offset[1]) && a.scale == 1.);
    // The close button's fill and glyph ride inside its target (a press scales them as one).
    let [x, y, w, h] = close.r;
    let grouped = body(&f)
        .iter()
        .any(|n| n.origin() == (x, y) && n.size() == (w, h) && n.children().len() == 2);
    assert!(grouped, "press group");
    let g = f.padded(30)?;
    assert_eq!(g.tree.size().1, f.tree.size().1 + 30);
    assert_eq!(
        (g.card[1], g.hits[0].r[1]),
        (f.card[1] + 30, f.hits[0].r[1] + 30)
    );
    // Liquid: with the tail one cell behind, the blob covers both cells.
    let mut stretched = m.clone();
    let i = k.blob.ok_or("blob")?;
    stretched.motion.blob_tail = Some(if i > 0 { i - 1 } else { i + 1 });
    let mut all = Vec::new();
    sizes(&panel::render(&ui, t, &stretched, None, 0)?.tree, &mut all);
    assert!(all.contains(&(88, 32)), "stretched blob");
    // A held toggle's knob stretches 20 -> 25 (x1.25).
    let mut s = m.clone();
    s.view = View::Animations;
    let f = panel::render(&ui, t, &s, None, 0)?;
    let (row, _) = *f.marks.knobs.first().ok_or("knob")?;
    s.motion.pressed = Some(row);
    let mut all = Vec::new();
    sizes(&panel::render(&ui, t, &s, None, 0)?.tree, &mut all);
    assert!(all.contains(&(25, 20)), "stretched knob");
    // Volume: the fill's share keeps the glyph room; the knob sits on the fill's end.
    let sl = f.marks.sliders.first().copied().unwrap_or(k.sliders[0]);
    assert!(sl.share(0) >= sl.min as f32 / sl.w as f32 && (sl.share(100) - 1.).abs() < 1e-6);
    assert_eq!(sl.knob_x(50), (sl.w / 2).saturating_sub(7));
    Ok(())
}

/// Fixed-width numbers: a count-up's number and a volume "42%" keep one size whatever their
/// digits, so a frame repaints only that sprite and the page never re-lays out.
#[test]
fn count_up_and_levels_keep_one_size() -> R {
    let ui = glass_ui::Ui::new()?;
    let t = Theme::new(false);
    for (from, to) in [("0", "54°C"), ("80%", "9%"), ("0", "100%"), ("12%", "87%")] {
        let mut sizes = Vec::new();
        for i in 0..=48 {
            let s = crate::extras::count_text(from, to, i as f32 / 48.);
            let size = panel::count_label(&ui, t, &s)?.size();
            if sizes.last() != Some(&size) {
                sizes.push(size);
            }
        }
        assert_eq!(sizes.len(), 1, "{from}->{to}: {sizes:?}");
    }
    let one = panel::level_label(&ui, t, 0)?.size();
    for level in [5, 42, 100] {
        assert_eq!(panel::level_label(&ui, t, level)?.size(), one);
    }
    Ok(())
}

fn spread(mut v: Vec<Duration>) -> String {
    v.sort();
    let n = v.len().max(1);
    let ms = |d: Duration| d.as_secs_f64() * 1000.;
    format!(
        "avg {:.3} ms, p99 {:.3} ms, max {:.3} ms (n={})",
        v.iter().map(|d| ms(*d)).sum::<f64>() / n as f64,
        ms(v[(n * 99 / 100).min(n - 1)]),
        ms(v[n - 1]),
        v.len()
    )
}

/// Hidden proof (no window shown): UI-thread work per frame for the count-up, a volume drag
/// and the Liquid plan switch, and the frame pacing of the count-up loop on `flush_frame`.
/// `cargo test --release -p modepicker motion_frames -- --ignored --nocapture`
#[test]
#[ignore = "hidden timing proof: paces on DwmFlush for about 2 s"]
fn motion_frames() -> R {
    let ui = glass_ui::Ui::new()?;
    let t = Theme::new(false);
    let mut m = tuned(model(true));
    let f = panel::render(&ui, t, &m, None, 0)?;
    let mut host = ui.host(glass_ui::Kind::Popup, &f.tree, 0, false)?;
    let motion = glass_ui::Motion::resolve(
        glass_ui::Preset::Default,
        "plan",
        |_| None,
        true,
        false,
        false,
    );
    // Count-up: 400 ms from zero, one frame per DwmFlush, only changed numbers repaint.
    let to: Vec<String> = stat_cells(&m).iter().map(|c| c.0.clone()).collect();
    let (mut work, mut gaps, mut shown) = (Vec::new(), Vec::new(), vec![String::new(); 4]);
    let mut relayouts = 0;
    let start = Instant::now();
    glass_ui::flush_frame()?;
    let mut last = Instant::now();
    loop {
        glass_ui::flush_frame()?;
        let now = Instant::now();
        gaps.push(now - last);
        last = now;
        let p = ((now - start).as_secs_f32() / 0.4).min(1.);
        for (i, key) in f.marks.counts.iter().enumerate() {
            let s = crate::extras::count_text("0", &to[i], p);
            if shown[i] != s {
                if host.replace(*key, panel::count_label(&ui, t, &s)?).is_err() {
                    m.more.count = Some((p, std::array::from_fn(|_| "0".to_owned())));
                    host.set_tree(panel::render(&ui, t, &m, None, 0)?.tree)?;
                    relayouts += 1;
                }
                shown[i] = s;
            }
        }
        work.push(now.elapsed());
        if p >= 1. {
            break;
        }
    }
    m.more.count = None;
    eprintln!("count-up work: {} ({relayouts} re-layouts)", spread(work));
    eprintln!("count-up frame interval: {}", spread(gaps));
    // A volume drag: fill, knob offset and label, 120 pointer moves.
    let mut v = m.clone();
    v.view = View::Sound;
    v.more.sound = Some(Sound {
        output: "Speakers".into(),
        volume: 40,
        muted: false,
        apps: vec![(1, "Music".into(), 50)],
    });
    let f = panel::render(&ui, t, &v, None, 0)?;
    host.set_tree(f.tree.clone())?;
    let sl = f
        .marks
        .sliders
        .iter()
        .find(|s| s.knob.is_some())
        .ok_or("slider")?;
    let mut work = Vec::new();
    for i in 0..120u32 {
        let level = (i * 5 % 101) as u8;
        let t0 = Instant::now();
        host.fill_track(sl.fill, sl.share(level))?;
        if let Some(k) = sl.knob {
            let x = (look::OUTER + sl.x + sl.knob_x(level)) as f32 * host.scale();
            host.ease(
                k,
                "Offset.X",
                x.round(),
                0.,
                glass_ui::Curve::Linear,
                motion,
            )?;
        }
        if let Some(k) = sl.label {
            // A width change falls back to one re-render in the app; count it as such here.
            if host.replace(k, panel::level_label(&ui, t, level)?).is_err() {
                host.set_tree(panel::render(&ui, t, &v, None, 0)?.tree)?;
            }
        }
        work.push(t0.elapsed());
    }
    eprintln!("volume drag work: {}", spread(work));
    // Liquid plan switch: the stretched render, then the tail's.
    let f = panel::render(&ui, t, &m, None, 0)?;
    host.set_tree(f.tree.clone())?;
    let plans = m.plans();
    let mut work = Vec::new();
    for i in 0..10 {
        let to = plans[i % plans.len()].0;
        let was = panel::render(&ui, t, &m, None, 0)?.marks.blob;
        m.switching = Some(Switching {
            plan: to,
            id: None,
            line: String::new(),
            done: false,
            ok: false,
        });
        let t0 = Instant::now();
        m.motion.blob_tail = was;
        host.animate_tree(panel::render(&ui, t, &m, None, 0)?.tree, motion)?;
        m.motion.blob_tail = None;
        work.push(t0.elapsed());
        let t0 = Instant::now();
        host.animate_tree(panel::render(&ui, t, &m, None, 0)?.tree, motion)?;
        work.push(t0.elapsed());
    }
    eprintln!("plan switch work (per update): {}", spread(work));
    assert!(!host.visible());
    Ok(())
}

// ---- On-screen proof ----

type Out<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// One watched run: capture intervals (ms, with their end offset from the first frame), the
/// slowest UI step (pump + step, ms) and DWM's missed / dropped counts.
struct Run {
    gaps: Vec<(f64, f64)>,
    work: f64,
    missed: u64,
    dropped: u64,
    refreshes: u64,
    composed: u64,
    ticks: u64,
    elapsed: Duration,
}

/// Steps `f(host, ms since start)` once per composed frame until it returns false (or `max`
/// ms), pumping the window and draining its WGC frames. With `shot` it saves the first frame at
/// or after that time as a PNG instead (that run is then not a measurement).
fn watch(
    host: &mut glass_ui::Host,
    obs: &mut glass_ui::diagnostics::Observer,
    max: f32,
    shots: &[(f32, &std::path::Path)],
    mut f: impl FnMut(&mut glass_ui::Host, f32) -> Out<bool>,
) -> Out<Run> {
    use glass_ui::diagnostics::presentation_counts;
    let (m0, d0) = presentation_counts()?;
    let (r0, c0) = glass_ui::diagnostics::composition_counts()?;
    let mut ticks = 0;
    let (start, mut times, mut input, mut saved, mut work) = (
        Instant::now(),
        Vec::new(),
        glass_ui::Input::default(),
        0,
        Duration::ZERO,
    );
    loop {
        if super::art::running() {
            super::art::wait_frame()?;
        } else {
            glass_ui::flush_frame()?;
        }
        ticks += 1;
        let t0 = Instant::now();
        while glass_ui::Input::pump(&mut [(&mut input, &mut *host, &[][..])])?.is_some() {}
        let ms = start.elapsed().as_secs_f32() * 1000.;
        let more = f(host, ms)?;
        super::art::tick();
        work = work.max(t0.elapsed());
        match shots.get(saved) {
            Some((at, path)) if ms >= *at => saved += usize::from(obs.save_fixture(path)?),
            _ => {
                while let Some(time) = obs.time()? {
                    times.push(time);
                }
            }
        }
        if (!more && saved == shots.len()) || ms >= max {
            break;
        }
    }
    let elapsed = start.elapsed();
    let (r1, c1) = glass_ui::diagnostics::composition_counts()?;
    let (m1, d1) = presentation_counts()?;
    let first = times.first().copied().unwrap_or(0);
    let gaps = times
        .windows(2)
        .map(|w| {
            let ms = |t: i64| t as f64 / 10_000.;
            (ms(w[1] - w[0]), ms(w[1] - first))
        })
        .collect();
    Ok(Run {
        gaps,
        work: work.as_secs_f64() * 1000.,
        missed: m1 - m0,
        dropped: d1 - d0,
        refreshes: r1.saturating_sub(r0),
        composed: c1.saturating_sub(c0),
        ticks,
        elapsed,
    })
}

fn cadence(name: &str, r: Run, refresh: f64) {
    eprintln!(
        "display refreshes={} composed={} flush_rate={:.2} Hz",
        r.refreshes,
        r.composed,
        r.ticks as f64 / r.elapsed.as_secs_f64()
    );
    let late: Vec<String> = r
        .gaps
        .iter()
        .filter(|g| g.0 > refresh * 1.5)
        .map(|g| format!("{:.0}@{:.0}", g.0, g.1))
        .collect();
    let mut gaps: Vec<f64> = r.gaps.iter().map(|g| g.0).collect();
    gaps.sort_by(f64::total_cmp);
    let n = gaps.len().max(1);
    let avg = gaps.iter().sum::<f64>() / n as f64;
    eprintln!(
        "{name:<12} frames {:>4}  avg {avg:.2}  p99 {:.2}  worst {:.2} ms  UI step max {:.2} ms  DWM missed {} dropped {}  gaps>1.5 refresh (ms@ms) {late:?}",
        gaps.len() + 1,
        gaps.get((n * 99 / 100).min(n - 1)).copied().unwrap_or(0.),
        gaps.last().copied().unwrap_or(0.),
        r.work,
        r.missed,
        r.dropped,
    );
}

/// What an open costs, as `open_panel` does it before `show_menu`: a fresh host (render, window,
/// install) vs the parked host reused (render, set_tree, install), each warm and right after the
/// idle `trim_self`. The parked host is cloaked: nothing shows.
#[test]
#[ignore = "hidden timing proof: about 3 s, no window shown"]
fn open_after_trim() -> R {
    type Res<T> = std::result::Result<T, Box<dyn std::error::Error>>;
    let ui = glass_ui::Ui::new()?;
    let t = Theme::new(false);
    let mut m = model(true);
    let fresh = |m: &Model| -> Res<Duration> {
        let t0 = Instant::now();
        let f = panel::render(&ui, t, m, None, 0)?;
        let host = ui.host(glass_ui::Kind::Popup, &f.tree, 0, false)?;
        f.install(&host)?;
        Ok(t0.elapsed())
    };
    let f = panel::render(&ui, t, &m, None, 0)?;
    let mut host = ui.host(glass_ui::Kind::Popup, &f.tree, 0, false)?;
    host.park();
    let mut reuse = |m: &Model| -> Res<Duration> {
        let t0 = Instant::now();
        let f = panel::render(&ui, t, m, None, 0)?;
        host.sync_dpi()?;
        host.set_tree(f.tree.clone())?;
        f.install(&host)?;
        let took = t0.elapsed();
        host.park();
        ui.trim_idle();
        Ok(took)
    };
    eprintln!("first open: {:.3} ms", fresh(&m)?.as_secs_f64() * 1000.);
    // Per round: fresh, parked with the same content, parked after AC flipped (most rows
    // change: the worst case); then the same three right after the idle trim.
    let mut runs: [Vec<Duration>; 6] = Default::default();
    for i in 0..120 {
        let k = i % 6;
        if k % 3 == 2 {
            let ac = m.status.ac != Some(true);
            m.stats = sample_stats(ac);
            m.status.ac = Some(ac);
        }
        if k >= 3 {
            crate::extras::os::trim_self();
        }
        std::thread::sleep(Duration::from_millis(50));
        runs[k].push(if k % 3 == 0 { fresh(&m)? } else { reuse(&m)? });
    }
    let names = ["fresh", "parked same", "parked AC flip"];
    for (i, r) in runs.into_iter().enumerate() {
        let when = if i < 3 { "warm" } else { "after trim" };
        eprintln!("{} {when}: {}", names[i % 3], spread(r));
    }
    Ok(())
}

/// On-screen proof of ModePicker V2's own windows (a synthetic model; shown inactive, never
/// focused; nothing else on screen is touched): panel open with the row cascade, hover tints and
/// the plan-label swap, press, count-up, Liquid plan switch, page change, volume press/drag/wheel,
/// close, corner popup in and out. Frame cadence is WGC of these windows only.
/// Set `MODEPICKER_SHOTS` to a folder to also save mid-animation PNGs.
/// `cargo test --release -p modepicker on_screen_motion -- --ignored --nocapture`
#[test]
#[ignore = "on screen: shows ModePicker windows for about 10 s"]
fn on_screen_motion() -> R {
    use super::app::{PANEL_IN, PANEL_OUT, POPUP_IN, POPUP_OUT, panel_origin, plan_change};
    use glass_ui::diagnostics::Observer;
    use glass_ui::{Curve, Kind, Motion, Preset};
    if crate::hw::game_screen() {
        eprintln!("a game holds the screen: nothing shown");
        return Ok(());
    }
    let dir = std::env::var_os("MODEPICKER_SHOTS").map(std::path::PathBuf::from);
    let ui = glass_ui::Ui::new()?;
    let t = Theme::new(false);
    let motion = Motion::resolve(Preset::Default, "popups", |_| None, true, false, false);
    let plan_m = Motion::resolve(Preset::Default, "plan", |_| None, true, false, false);
    let refresh = glass_ui::diagnostics::timing()?.4 / 10_000.;
    eprintln!("refresh {refresh:.2} ms");
    let mut m = tuned(model(true));
    m.more.sound = Some(Sound {
        output: "Speakers".into(),
        volume: 40,
        muted: false,
        apps: vec![(1, "Music".into(), 50)],
    });
    let hidden =
        |h: &mut glass_ui::Host| h.ease(look::ROOT, "Opacity", 0., 0., Curve::Linear, motion);
    for pass in 0..2 {
        // Pass 0 measures; pass 1 saves the mid-animation pictures.
        let shots = pass == 1;
        if shots && dir.is_none() {
            break;
        }
        let at = |name: &str| dir.as_ref().map(|d| d.join(format!("{name}.png")));
        let mut f = panel::render(&ui, t, &m, None, 0)?;
        let mut host = ui.host(Kind::Popup, &f.tree, 0, false)?;
        host.place(panel_origin(&f, host.scale()), 0., 0)?;
        f.install(&host)?;
        hidden(&mut host)?;
        // Shown without activation: the owner's focus stays where it is.
        glass_ui::diagnostics::show(&host)?;
        let mut obs = Observer::new(&host)?;
        watch(&mut host, &mut obs, 150., &[], |_, _| Ok(true))?;
        // Open: 12 px rise, 280 ms Enter, rows 30 ms apart.
        host.transition(look::ROOT, PANEL_IN, false, motion)?;
        for (k, y) in &f.marks.rows {
            host.transition(*k, look::row_in(*y), false, motion)?;
        }
        let shot = at("panel-open-rows").filter(|_| shots);
        let r = watch(
            &mut host,
            &mut obs,
            700.,
            shot.as_deref().map(|p| (120., p)).as_slice(),
            |_, ms| Ok(ms < 560.),
        )?;
        if !shots {
            cadence("open", r, refresh);
        }
        // Count-up from zero (400 ms Out), the open's numbers: one sprite per changed number.
        let to: Vec<String> = stat_cells(&m).iter().map(|c| c.0.clone()).collect();
        let mut shown = vec![String::new(); 4];
        let counts = f.marks.counts.clone();
        let r = watch(&mut host, &mut obs, 700., &[], |h, ms| {
            let p = (ms / 400.).min(1.);
            for (i, key) in counts.iter().enumerate() {
                let s = crate::extras::count_text("0", &to[i], p);
                if shown[i] != s {
                    h.replace(*key, panel::count_label(&ui, t, &s)?)?;
                    shown[i] = s;
                }
            }
            Ok(p < 1.)
        })?;
        if !shots {
            cadence("count-up", r, refresh);
        }
        // Hover down the targets (100 ms in / 200 ms out tints) and across the plan icons (label swap).
        let hovers: Vec<look::Hover> = f.hovers.iter().copied().take(8).collect();
        let (label, lw, rest) = f.marks.plan_label.ok_or("plan label")?;
        let icons = f.marks.plan_icons.clone();
        let mut last: Option<usize> = None;
        let r = watch(&mut host, &mut obs, 1300., &[], |h, ms| {
            let i = (ms / 90.) as usize;
            if last != Some(i) && i < hovers.len() + icons.len() {
                if let Some(o) = last.and_then(|o| hovers.get(o)) {
                    h.tint_to(o.key, o.off, 200., Curve::Out, motion)?;
                }
                if let Some(n) = hovers.get(i) {
                    h.tint_to(n.key, n.on, 100., Curve::Out, motion)?;
                } else if let Some(id) = icons.get(i - hovers.len())
                    && let Some(Act::Plan(p)) = f.act(*id)
                {
                    let text = if i.is_multiple_of(2) {
                        plan_title(p)
                    } else {
                        rest
                    };
                    h.replace(label, panel::plan_label(&ui, t, text, lw)?)?;
                    let swap = glass_ui::Appear {
                        ms: 150.,
                        delay: 0.,
                        offset: [0., 4.],
                        scale: 1.,
                        curve: Curve::Out,
                    };
                    h.transition(label, swap, false, motion)?;
                }
                last = Some(i);
            }
            Ok(ms < 90. * (hovers.len() + icons.len()) as f32 + 250.)
        })?;
        if !shots {
            cadence("hover", r, refresh);
        }
        // Press and release three targets (Press spring, 0.96 / 0.94).
        let pressable: Vec<(usize, f32)> = f
            .hits
            .iter()
            .filter(|h| !matches!(h.act, Act::Volume(_)))
            .take(3)
            .map(|h| (h.id, if h.r[3] >= 70 { 0.94 } else { 0.96 }))
            .collect();
        let mut step = None;
        let r = watch(&mut host, &mut obs, 1300., &[], |h, ms| {
            let i = (ms / 150.) as usize;
            if step != Some(i) && i < pressable.len() * 2 {
                let (id, depth) = pressable[i / 2];
                h.press(id, i.is_multiple_of(2), depth, motion)?;
                step = Some(i);
            }
            Ok(ms < 150. * (pressable.len() * 2) as f32 + 300.)
        })?;
        if !shots {
            cadence("press", r, refresh);
        }
        // Liquid: the plan in force moves one cell: stretched blob, tail 90 ms later, tints
        // 450 ms Standard, icon pop (Bouncy), name slide.
        let plans = m.plans();
        let was = m.current(&plans).ok_or("plan")?;
        let next = (was + 1) % plans.len();
        let mut l = m.clone();
        if let Some(r) = l.status.reading.as_mut() {
            r.mode = Some(plans[next].1);
        }
        l.motion.blob_tail = Some(was);
        let stretched = panel::render(&ui, t, &l, None, 0)?;
        l.motion.blob_tail = None;
        let tail = panel::render(&ui, t, &l, None, 0)?;
        host.animate_tree(stretched.tree.clone(), plan_m)?;
        plan_change(&mut host, &f, &stretched, plan_m);
        let mut tailed = false;
        let shot = at("liquid-mid-stretch").filter(|_| shots);
        let r = watch(
            &mut host,
            &mut obs,
            900.,
            shot.as_deref().map(|p| (150., p)).as_slice(),
            |h, ms| {
                if !tailed && ms >= 90. {
                    h.animate_tree(tail.tree.clone(), plan_m)?;
                    tailed = true;
                }
                Ok(ms < 750.)
            },
        )?;
        if !shots {
            cadence("liquid", r, refresh);
        }
        tail.install(&host)?;
        f = tail;
        // Page change to Sound: old rows leave left 100 ms, new ones come from 16 px right
        // 220 ms, 30 ms apart; the window grows or trims in one step.
        let mut v = l.clone();
        v.motion.page_out = true;
        let leaving = panel::render(&ui, t, &v, None, 0)?;
        v.motion.page_out = false;
        if let Some(pad) = f.tree.size().1.checked_sub(leaving.tree.size().1) {
            host.set_tree(leaving.padded(pad)?.tree)?;
        }
        v.view = View::Sound;
        v.motion.page_in = true;
        let page = panel::render(&ui, t, &v, None, 0)?;
        v.motion.page_in = false;
        let (oh, nh) = (f.tree.size().1, page.tree.size().1);
        eprintln!("page: {oh} -> {nh} DIP");
        let mut done = None;
        if nh > oh {
            host.set_tree_at(f.padded(nh - oh)?.tree, panel_origin(&page, host.scale()))?;
            // A fresh capture for the new size (WGC's frame pool keeps the old one); let it
            // settle first so its start-up is not counted as the page's frames.
            obs = Observer::new(&host)?;
            watch(&mut host, &mut obs, 150., &[], |_, _| Ok(true))?;
            host.animate_tree(page.tree.clone(), motion)?;
        } else {
            let tree = page.padded(oh - nh)?.tree;
            done = Some(host.batched(|h| h.animate_tree(tree, motion))?);
        }
        look::clip_to_plate(&host)?;
        // Early (old rows leaving), mid (the plate's edge crossing rows) and late (new rows settling).
        let page_shots: Vec<_> = [
            (40., "page-crossfade-40ms"),
            (110., "page-crossfade-fixed"),
            (220., "page-crossfade-220ms"),
        ]
        .into_iter()
        .filter_map(|(ms, name)| Some((ms, at(name).filter(|_| shots)?)))
        .collect();
        let page_shots: Vec<_> = page_shots
            .iter()
            .map(|(ms, p)| (*ms, p.as_path()))
            .collect();
        let r = watch(&mut host, &mut obs, 900., &page_shots, |_, ms| {
            Ok(done.as_ref().map_or(ms < 600., |d| !d.finished()))
        })?;
        if !shots {
            cadence("page", r, refresh);
        }
        let page = panel::render(&ui, t, &v, None, 0)?;
        if nh < oh {
            host.set_tree_at(page.tree.clone(), panel_origin(&page, host.scale()))?;
            obs = Observer::new(&host)?;
        }
        page.install(&host)?;
        // Volume: a press glides there (120 ms Out), the drag follows 1:1 each frame.
        let sl = *page
            .marks
            .sliders
            .iter()
            .find(|s| s.knob.is_some())
            .ok_or("slider")?;
        let knob = |h: &mut glass_ui::Host, level: u8, ms: f32| -> Out<()> {
            if let Some(k) = sl.knob {
                let x = (look::OUTER + sl.x + sl.knob_x(level)) as f32 * h.scale();
                h.ease(k, "Offset.X", x.round(), ms, Curve::Out, motion)?;
            }
            Ok(())
        };
        let (mut level, mut pressed) = (40u8, false);
        let r = watch(&mut host, &mut obs, 1500., &[], |h, ms| {
            let first = !pressed;
            pressed = true;
            let next = if first {
                80
            } else if ms < 200. {
                return Ok(true);
            } else {
                level.saturating_sub(1).max(10)
            };
            if next != level {
                if first {
                    h.fill_track_to(sl.fill, sl.share(next), 120., Curve::Out, motion)?;
                    knob(h, next, 120.)?;
                } else {
                    h.fill_track(sl.fill, sl.share(next))?;
                    knob(h, next, 0.)?;
                }
                if let Some(k) = sl.label {
                    h.replace(k, panel::level_label(&ui, t, next)?)?;
                }
                level = next;
            }
            Ok(level > 10)
        })?;
        if !shots {
            cadence("volume-drag", r, refresh);
        }
        // Wheel notches: the fill glides 120 ms while the page re-renders (knob FLIP).
        if let Some(s) = v.more.sound.as_mut() {
            s.volume = level;
        }
        host.set_tree(panel::render(&ui, t, &v, None, 0)?.tree)?;
        let mut notch = 0;
        let r = watch(&mut host, &mut obs, 1000., &[], |h, ms| {
            if notch < 4 && ms >= notch as f32 * 110. {
                level = (level + 5).min(100);
                h.fill_track_to(sl.fill, sl.share(level), 120., Curve::Out, motion)?;
                if let Some(s) = v.more.sound.as_mut() {
                    s.volume = level;
                }
                h.animate_tree(panel::render(&ui, t, &v, None, 0)?.tree, motion)?;
                notch += 1;
            }
            Ok(ms < 4. * 110. + 300.)
        })?;
        if !shots {
            cadence("volume-wheel", r, refresh);
        }
        // Close: 180 ms Leave, dropped on the batch's Completed.
        let done = host.batched(|h| h.transition(look::ROOT, PANEL_OUT, true, motion))?;
        let r = watch(&mut host, &mut obs, 2100., &[], |_, _| Ok(!done.finished()))?;
        if !shots {
            cadence("close", r, refresh);
        }
        drop(obs);
        drop(host);
        // The corner popup drops 12 px in (280 ms Enter) and rises out (180 ms Leave).
        let c = card::notice(&Notice::Unplugged, &m);
        let pf = card::render(&ui, t, &c, &m, None, None, 1., c.timeout_ms / 1000)?;
        let mut host = ui.host(Kind::Bar, &pf.tree, 0, false)?;
        let s = host.scale();
        let wa = glass_sys::desktop::work_area()?;
        let px = |v: u32| (v as f32 * s).round() as i32;
        let (w, _) = pf.tree.size();
        host.place(
            [
                wa.right - px(w - look::OUTER + 16),
                wa.top + px(12) - px(look::OUTER),
            ],
            0.,
            0,
        )?;
        pf.install(&host)?;
        hidden(&mut host)?;
        host.show_inactive()?;
        let mut obs = Observer::new(&host)?;
        watch(&mut host, &mut obs, 150., &[], |_, _| Ok(true))?;
        host.transition(look::ROOT, POPUP_IN, false, motion)?;
        let shot = at("popup-rising").filter(|_| shots);
        let r = watch(
            &mut host,
            &mut obs,
            700.,
            shot.as_deref().map(|p| (90., p)).as_slice(),
            |_, ms| Ok(ms < 450.),
        )?;
        if !shots {
            cadence("popup-in", r, refresh);
        }
        let done = host.batched(|h| h.transition(look::ROOT, POPUP_OUT, true, motion))?;
        let r = watch(&mut host, &mut obs, 2100., &[], |_, _| Ok(!done.finished()))?;
        if !shots {
            cadence("popup-out", r, refresh);
        }
    }
    Ok(())
}

/// Every page (and popup) at the screen heights the owner meets: no text cut to an ellipsis, no
/// node past the page's edges, and the card never taller than the work area less its margins
/// (a long page scrolls under its header instead). Light and dark; pictures at 100 % and 200 %
/// of each page as it opens on a 1440 x 900 screen with the bar on top, into
/// target/live-g-pictures (or $LIVE_G_PICTURES).
#[test]
fn every_page_fits_and_nothing_is_cut() -> R {
    use View::*;
    const ALL: [View; 42] = [
        Home,
        Cpu,
        Mem,
        Gpu,
        Limit,
        Session,
        History,
        Tune,
        Perf,
        Batt,
        Plan,
        Review,
        Key,
        Check,
        Finding,
        Snap,
        Alerts,
        System,
        Animations,
        Hardware,
        Sound,
        Fans,
        Admin,
        Tools,
        Awake,
        Cleanup,
        Notes,
        Snippets,
        AlertLog,
        Refresh,
        Bluetooth,
        Apps,
        Wifi,
        Hotkeys,
        Clips,
        Layouts,
        Outputs,
        Advice,
        Ask,
        Ai,
        AiFeatures,
        AiFeatures2,
    ];
    let dir = std::env::var_os("LIVE_G_PICTURES").map_or_else(
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/live-g-pictures"),
        std::path::PathBuf::from,
    );
    std::fs::create_dir_all(&dir)?;
    let ui = glass_ui::Ui::new()?;
    let mut x = tuned(model(true));
    x.more = extras_shown();
    let mut bat = tuned(model(false));
    bat.more = extras_shown();
    let mut bad = Vec::new();
    let mut check = |name: &str, f: &Frame, max_h: Option<u32>| {
        if !f.cut.is_empty() {
            bad.push(format!("{name}: cut {:?}", f.cut));
        }
        if !f.outside.is_empty() {
            bad.push(format!("{name}: past the edge {:?}", f.outside));
        }
        if let Some(max) = max_h
            && f.card[3] + 24 > max
        {
            bad.push(format!("{name}: card {} for a {max} work area", f.card[3]));
        }
        // A page taller than the screen: the card starts at the window's top and only what is
        // under its header scrolls (live, the header and first rows went missing).
        if f.card[1] != look::OUTER || f.scroll.is_some_and(|s| s.0 <= f.card[1]) {
            bad.push(format!("{name}: header not at the top {:?}", f.card));
        }
    };
    for light in [false, true] {
        let t = Theme::new(light);
        let mode = if light { "light" } else { "dark" };
        for v in ALL.into_iter().chain([AiShared]) {
            for (who, base) in [("ac", &x), ("battery", &bat)] {
                // 1440 x 900 less the 30 DIP bar; a 768 screen; a small one.
                for max_h in [870, 728, 520] {
                    let mut m = base.clone();
                    m.view = v;
                    m.max_h = max_h;
                    let f = panel::render(&ui, t, &m, None, 0)?;
                    check(&format!("{v:?}-{who}-{max_h}-{mode}"), &f, Some(max_h));
                    if max_h == 870 && who == "ac" {
                        shoot_screen(&ui, &dir, &format!("{v:?}-{mode}"), &f, light)?;
                    }
                }
            }
        }
        // More apps than any screen fits: the Sound page scrolls under its header.
        let mut many = x.clone();
        many.view = Sound;
        many.max_h = 520;
        many.more.sound = Some(crate::ui::Sound {
            output: "Speakers".into(),
            volume: 40,
            muted: false,
            apps: (1..=24).map(|i| (i, format!("App {i}"), 100)).collect(),
        });
        let f = panel::render(&ui, t, &many, None, 0)?;
        check(&format!("Sound-24-apps-{mode}"), &f, Some(520));
        assert!(f.scroll.is_some(), "Sound with 24 apps should scroll");
        for (name, c) in extra_cards().into_iter().chain(v2_cards(&x)) {
            let f = card::render(&ui, t, &c, &x, None, None, 0.6, 9)?;
            check(&format!("{name}-{mode}"), &f, None);
        }
    }
    assert!(
        bad.is_empty(),
        "{} problems:\n{}",
        bad.len(),
        bad.join("\n")
    );
    Ok(())
}

/// A picture of the panel as the screen shows it: a scrolling page cut at the card's bottom
/// (the offscreen render does not clip the band, the window does).
fn shoot_screen(ui: &glass_ui::Ui, dir: &std::path::Path, name: &str, f: &Frame, light: bool) -> R {
    let (w, h) = f.tree.size();
    let back = wallpaper(w, h, light)?;
    let root = glass_ui::Node::leaf(w, h, glass_ui::Paint::Empty)?
        .with_children(vec![(0, 0, back.clone()), (0, 0, f.tree.clone())])?;
    for scale in [100u32, 200] {
        let (pw, ph) = ((w * scale + 50) / 100, (h * scale + 50) / 100);
        let mut px = ui.offscreen(&root, scale)?;
        if f.scroll.is_some() {
            let plain = ui.offscreen(&back, scale)?;
            let from = ((f.card[1] + f.card[3]) * scale / 100) as usize * pw as usize * 4;
            let end = px.len().min(plain.len());
            if from < end {
                px[from..end].copy_from_slice(&plain[from..end]);
            }
        }
        let file = dir.join(format!("{name}-{scale}.png"));
        glass_ui::diagnostics::png(&file, pw, ph, px)?;
    }
    Ok(())
}

#[test]
fn close_release_stays_inside_the_same_button() -> R {
    let ui = glass_ui::Ui::new_proof()?;
    let frame = panel::render(&ui, Theme::new(false), &model(true), None, 0)?.padded(64)?;
    let close = frame.find(&Act::Close).ok_or("missing Close")?;
    let [x, y, w, h] = close.r.map(|v| v as f32);
    assert!(frame.close_release(close.id, [x + w / 2. + 3., y + h / 2.]));
    assert!(!frame.close_release(close.id, [x + w, y]));
    assert!(!frame.close_release(close.id, [x, y + h]));
    assert!(!frame.close_release(close.id + 1, [x, y]));
    Ok(())
}

/// Live, after any sub-page only the bottom of the card was drawn (header, Back/Close and the
/// first rows missing), and it stayed so after closing and opening again. This runs the app's
/// own steps (`present`, `trim_panel`, the parked reopen) on a hidden proof compositor at
/// 200 % with a page taller than the screen allows, keeps it presenting the way a shown
/// window does, and reads the window's pixels: the plate must be drawn at the top.
#[test]
fn sub_pages_and_a_reopen_are_drawn_from_the_top() -> R {
    use super::app::{panel_origin, settled};
    use glass_ui::diagnostics::Observer;
    use glass_ui::{Done, Host, Input, Kind, Motion, Preset};
    let dir = std::env::var_os("MP_LIVE_PICTURES").map(std::path::PathBuf::from);
    let ui = glass_ui::Ui::new_proof()?;
    let t = Theme::new(false);
    let motion = Motion::resolve(Preset::Default, "menus", |_| None, true, false, false);
    let mut m = tuned(model(true));
    m.more = extras_shown();
    m.max_h = 870;
    m.more.sound = Some(Sound {
        output: "Speakers".into(),
        volume: 40,
        muted: false,
        apps: (1..=4).map(|i| (i, format!("App {i}"), 100)).collect(),
    });
    // Presents for `ms` (a capture is what makes a hidden window's compositor run), or until
    // `done` lands when given.
    let run = |host: &Host, ms: u64, done: Option<&Done>| -> R {
        let mut obs = Observer::proof(host)?;
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end && !done.is_some_and(Done::finished) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(8))?;
            let _ = obs.time()?;
        }
        Ok(())
    };
    // The top can be present while a stale Sound-size clip hides the bottom third.
    // Check both the plate at 36 px and light text in the bottom quarter of Home.
    let sample = |host: &Host, name: &str| -> Out<(i32, usize)> {
        let path = dir.as_ref().map(|d| d.join(format!("{name}.png")));
        let mut obs = Observer::proof(host)?;
        for _ in 0..200 {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(8))?;
            let mut result = (0, 0);
            if obs.inspect_fixture(path.as_deref(), |w, h, bytes| {
                let px = bytes.as_chunks::<4>().0;
                let w = w as usize;
                result.0 = px[36 * w..37 * w].iter().filter(|p| p[3] > 100).count() as i32;
                result.1 = px[h as usize * 3 / 4 * w..]
                    .iter()
                    .filter(|p| p[0] > 195 && p[1] > 195 && p[2] > 195)
                    .count();
            })? {
                return Ok(result);
            }
        }
        Err(format!("{name}: no frame").into())
    };
    // App::show_view + present: the old page leaves, the new one comes in; a shorter one is
    // padded and trims once settled, a taller one grows the window first.
    let show = |host: &mut Host, f: &mut Frame, m: &mut Model, v: View| -> Out<Option<Done>> {
        m.motion.page_out = true;
        let leaving = panel::render(&ui, t, m, None, 0)?;
        m.motion.page_out = false;
        if let Some(pad) = f.tree.size().1.checked_sub(leaving.tree.size().1) {
            host.set_tree(leaving.padded(pad)?.tree)?;
        }
        m.view = v;
        m.motion.page_in = true;
        let next = panel::render(&ui, t, m, None, 0)?;
        m.motion.page_in = false;
        let (shown, settle) = super::app::animate_page(host, f, next, motion, false)?;
        shown.install(host)?;
        *f = shown;
        Ok(settle)
    };
    let trim = |host: &mut Host, f: &mut Frame, m: &Model| -> R {
        look::unclip_body(host)?;
        assert!(host.layer(look::BODY)?.Clip().is_err());
        let page = panel::render(&ui, t, m, None, 0)?;
        if page.tree.size() != f.tree.size() {
            host.set_tree_at(page.tree.clone(), panel_origin(&page, host.scale()))?;
            page.install(host)?;
            *f = page;
        }
        Ok(())
    };
    let mut bad = Vec::new();
    let mut check = |host: &Host, name: &str, f: &Frame| -> R {
        let (n, text) = sample(host, name)?;
        if f.find(&Act::Close).is_some() && f.find(&Act::Open(View::Sound)).is_some() && text < 500
        {
            bad.push(format!("{name}: only {text} bright pixels near footer"));
        }
        let want = (f.card[2] as f32 * host.scale() * 0.9) as i32;
        if n < want {
            bad.push(format!("{name}: {n} px of the top row drawn, want {want}"));
        }
        Ok(())
    };
    let mut f = panel::render(&ui, t, &m, None, 0)?;
    let mut host = ui.host(Kind::Popup, &f.tree, 200, false)?;
    f.install(&host)?;
    run(&host, 300, None)?;
    check(&host, "mp-home", &f)?;
    for v in [View::Sound, View::Cpu, View::Alerts] {
        // In, settled and trimmed; and in, then Back before it settled.
        let settle = show(&mut host, &mut f, &mut m, v)?;
        run(&host, 2500, settle.as_ref())?;
        if settle.is_some() {
            trim(&mut host, &mut f, &m)?;
        }
        run(&host, 300, None)?;
        check(&host, &format!("mp-{v:?}"), &f)?;
        let settle = show(&mut host, &mut f, &mut m, View::Home)?;
        run(&host, 2500, settle.as_ref())?;
        if settle.is_some() {
            trim(&mut host, &mut f, &m)?;
        }
        run(&host, 300, None)?;
        check(&host, &format!("mp-{v:?}-back"), &f)?;
    }
    // Back before the Sound shrink lands, then the sound worker refreshes Home.
    let shrinking = show(&mut host, &mut f, &mut m, View::Sound)?;
    run(&host, 80, None)?;
    let growing = show(&mut host, &mut f, &mut m, View::Home)?;
    run(&host, 60, None)?;
    assert!(
        growing.as_ref().is_some_and(|d| !d.finished()),
        "do not park a growing Home in a padded window"
    );
    let refresh = panel::render(&ui, t, &m, None, 0)?;
    let (refreshed, joined) = super::app::animate_page(&mut host, &f, refresh, motion, true)?;
    f = refreshed;
    f.install(&host)?;
    let mut waiting: Vec<_> = shrinking.into_iter().chain(growing).chain(joined).collect();
    let end = Instant::now() + Duration::from_secs(3);
    while !settled(&mut waiting) && Instant::now() < end {
        run(&host, 16, None)?;
    }
    assert!(waiting.is_empty(), "interrupted resize never settled");
    trim(&mut host, &mut f, &m)?;
    run(&host, 300, None)?;
    check(&host, "mp-sound-fast-back", &f)?;
    // A hover redraw during the shrink adds an empty batch that lands at once: the trim still
    // waits for the page's own (live, it replaced it and trimmed mid-move).
    let page = show(&mut host, &mut f, &mut m, View::Sound)?;
    let hover = host.batched(|_| Ok(()))?;
    let mut waiting: Vec<Done> = page.into_iter().chain([hover]).collect();
    run(&host, 60, None)?;
    assert!(!settled(&mut waiting), "trimmed while the plate moves");
    let end = Instant::now() + Duration::from_secs(3);
    while !settled(&mut waiting) && Instant::now() < end {
        run(&host, 16, None)?;
    }
    assert!(waiting.is_empty(), "resize never settled");
    trim(&mut host, &mut f, &m)?;
    run(&host, 300, None)?;
    check(&host, "mp-hover-during-shrink", &f)?;
    // Back, close and open again: the parked window shows Home whole.
    let back = show(&mut host, &mut f, &mut m, View::Home)?;
    assert!(
        back.is_some(),
        "a grow from a trimmed page also blocks parking"
    );
    run(&host, 2500, back.as_ref())?;
    trim(&mut host, &mut f, &m)?;
    m.view = View::Home;
    f = panel::render(&ui, t, &m, None, 0)?;
    host.set_tree(f.tree.clone())?;
    f.install(&host)?;
    run(&host, 300, None)?;
    check(&host, "mp-reopen", &f)?;
    // Closed while a sub-page still moved the plate: not parked, so the reopen is a new window.
    let moving = show(&mut host, &mut f, &mut m, View::Sound)?;
    run(&host, 120, None)?;
    assert!(
        moving.is_some_and(|d| !d.finished()),
        "the close must find it moving"
    );
    drop(host);
    m.view = View::Home;
    f = panel::render(&ui, t, &m, None, 0)?;
    let host = ui.host(Kind::Popup, &f.tree, 200, false)?;
    f.install(&host)?;
    run(&host, 300, None)?;
    check(&host, "mp-reopen-after-moving-close", &f)?;
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    Ok(())
}

/// Real, read-only plan and sensors. Rasterize just the two public panels (no desktop,
/// device names, output names, session history or user content).
fn credible_refresh_count(refreshes: u64, elapsed: f64, period: f64) -> bool {
    (refreshes as f64 - elapsed / period).abs() < 5.
}

#[test]
fn reject_query_driven_refresh_counts() {
    let period = 1. / 120.;
    assert!(!credible_refresh_count(2, 3., period));
    assert!(!credible_refresh_count(750, 3.43, period));
    assert!(!credible_refresh_count(80, 2.83, period));
    assert!(credible_refresh_count(360, 3., period));
}

#[test]
#[ignore = "requires a live G-Helper plan and laptop battery"]
fn live_pulse_hero_200() -> R {
    use crate::{hw, stats::Os};
    let mut hw = hw::Hw::preview();
    if hw.game_running() {
        return Err("game or fullscreen active".into());
    }
    let state = hw::state_dir().map_or_else(State::memory, |d| State::open(&d, true));
    let mut picker = Picker::new(hw, state, Arc::default(), hw::now_ms());
    let status = Status::of(&mut picker);
    if status.game {
        return Err("game active".into());
    }
    let mut os = crate::stats::Windows::default();
    let report = os.battery_report().map(|value| Timed {
        at: Instant::now(),
        value,
    });
    let at = Instant::now();
    let stats = Stats {
        battery: os.battery().map(|value| Timed { at, value }),
        memory: os.memory().map(|value| Timed { at, value }),
        cpu_temp_c: os.cpu_temp().map(|value| Timed { at, value }),
        report,
        ..Default::default()
    };
    let mut m = Model::new(status, stats, hw::now_ms(), true);
    assert!(m.current(&m.plans()).is_some(), "no active plan");
    assert!(
        m.percent().is_some() && m.stats.memory.is_some(),
        "no battery or memory reading"
    );
    let live_motion = std::env::var_os("GLASS_LIVE_PULSE_MOTION").is_some();
    let ui = if live_motion {
        glass_ui::Ui::new()?
    } else {
        glass_ui::Ui::new_proof()?
    };
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/live-pulse");
    std::fs::create_dir_all(&dir)?;
    for light in [false, true] {
        look::load_glass();
        let f = panel::render(
            &ui,
            Theme::configured(light, m.more.settings.feature("glass")),
            &m,
            None,
            0,
        )?;
        assert!(
            f.outside.is_empty() && f.cut.is_empty(),
            "unexpected layout overflow"
        );
        assert!(f.marks.art.is_some());
        if live_motion {
            if hw::game_screen() {
                return Err("game active".into());
            }
            let mut host = ui.host(glass_ui::Kind::Popup, &f.tree, 0, false)?;
            host.place(super::app::panel_origin(&f, host.scale()), 0., 0)?;
            f.install(&host)?;
            let key = super::art::KEY;
            host.layer(key)?;
            glass_ui::diagnostics::show(&host)?;
            let transform = std::env::var_os("GLASS_PULSE_TRANSFORM").is_some();
            let record = std::env::var_os("GLASS_PULSE_RECORD").is_some();
            super::art::loops(&host, &f, true);
            assert!(super::art::running(), "ribbon not attached");
            let refresh = glass_ui::diagnostics::timing()?.4 / 10_000.;
            // Keep screen capture and DwmFlush out of the timing pass.
            // Render requests against the real plan list, never invoke a power change.
            if transform {
                let motion = glass_ui::Motion::current(glass_ui::Preset::Default, "plan", |k| {
                    m.more.settings.get(k)
                });
                let plans = m.plans();
                let first = m.current(&plans).ok_or("no plan")?;
                assert!(plans.len() >= 2 && motion.live);
                let identity = host.layer(key)?.clone();
                let mut tail = None;
                let mut previous = f;
                let mut index = 0;
                let times = [140., 800., 955., 1600., 2300.];
                let mut change = |host: &mut glass_ui::Host, ms: f32| -> Out<bool> {
                    let switch = index < times.len() && ms >= times[index];
                    if switch {
                        if hw::game_screen() {
                            return Err("game started".into());
                        }
                        let n = if index == times.len() - 1 {
                            first
                        } else {
                            (first + index + 1) % plans.len()
                        };
                        m.switching = Some(Switching {
                            plan: plans[n].0,
                            id: None,
                            line: String::new(),
                            done: false,
                            ok: false,
                        });
                        m.motion.blob_tail = previous.marks.blob;
                        tail = Some(ms + 90. / motion.speed);
                        index += 1;
                    } else if tail.is_some_and(|due| ms >= due) {
                        tail = None;
                    } else {
                        return Ok(true);
                    }
                    let next = panel::render(
                        &ui,
                        Theme::configured(light, m.more.settings.feature("glass")),
                        &m,
                        None,
                        0,
                    )?;
                    m.motion.blob_tail = None;
                    let (next, _) = super::app::animate_page(host, &previous, next, motion, false)?;
                    next.install(host)?;
                    super::app::plan_change(host, &previous, &next, motion);
                    assert_eq!(host.layer(key)?, &identity);
                    previous = next;
                    Ok(true)
                };
                if !record {
                    use glass_ui::diagnostics::{
                        composition_counts, presentation_counts, refresh_grid,
                    };
                    let (_, period, _) = refresh_grid()?;
                    let step = Duration::from_nanos(period as u64 * 100);
                    let mut input = glass_ui::Input::default();
                    // Initial window creation messages precede the first plan request.
                    // Report their cost separately so it cannot disappear in percentiles.
                    let opened = Instant::now();
                    while glass_ui::Input::pump(&mut [(&mut input, &mut host, &[][..])])?.is_some()
                    {
                    }
                    let first_pump = opened.elapsed().as_micros();
                    let mut worst = Duration::ZERO;
                    let mut peak = (0usize, 0u128, 0u128);
                    let mut over = 0;
                    let mut steps = 0;
                    let start = Instant::now();
                    let (r, c) = composition_counts()?;
                    let (m0, d0) = presentation_counts()?;
                    // Never poll DWM once per scheduled tick. Some desktops
                    // advance the counters once per query and fake a perfect run.
                    while start.elapsed() < Duration::from_secs(3) {
                        super::art::wait_frame()?;
                        let at = Instant::now();
                        while glass_ui::Input::pump(&mut [(&mut input, &mut host, &[][..])])?
                            .is_some()
                        {}
                        let pump = at.elapsed();
                        change(&mut host, start.elapsed().as_secs_f32() * 1000.)?;
                        super::art::tick();
                        let work = at.elapsed();
                        if work > worst {
                            peak = (
                                steps,
                                pump.as_micros(),
                                work.saturating_sub(pump).as_micros(),
                            );
                        }
                        worst = worst.max(work);
                        over += usize::from(work > step);
                        steps += 1;
                    }
                    let counts = composition_counts()?;
                    let elapsed = start.elapsed().as_secs_f64();
                    let (m1, d1) = presentation_counts()?;
                    let refreshes = counts.0.saturating_sub(r);
                    let composed = counts.1.saturating_sub(c);
                    assert_eq!(index, times.len());
                    super::art::loops(&host, &previous, false);
                    eprintln!(
                        "display refreshes={refreshes} composed={composed} open_us={first_pump} peak={peak:?} rate={:.2} ticks={steps} ui_max_ms={:.3} over={over} missed={} dropped={}",
                        refreshes as f64 / elapsed,
                        worst.as_secs_f64() * 1000.,
                        m1.saturating_sub(m0),
                        d1.saturating_sub(d0)
                    );
                    assert!(
                        credible_refresh_count(refreshes, elapsed, step.as_secs_f64()),
                        "unreliable display counters, do not infer frame delivery"
                    );
                    return Ok(());
                }
                let mut obs = glass_ui::diagnostics::Observer::new(&host)?;
                let files: Vec<_> = (0..8).map(|i| dir.join(format!("field-{i}.png"))).collect();
                let shots: Vec<_> = [80., 220., 310., 650., 940., 1100., 1500., 2100.]
                    .into_iter()
                    .zip(files.iter().map(|f| f.as_path()))
                    .collect();

                let run = watch(&mut host, &mut obs, 3000., &shots, &mut change)?;
                assert_eq!(index, times.len());
                assert!(!run.gaps.is_empty());
                cadence("field", run, refresh);
                super::art::loops(&host, &previous, false);
                return Ok(());
            }
            let mut obs = glass_ui::diagnostics::Observer::new(&host)?;
            watch(&mut host, &mut obs, 250., &[], |_, _| Ok(true))?;
            let before = super::art::accepted()?;
            let run = watch(&mut host, &mut obs, 1600., &[], |_, _| Ok(true))?;
            let accepted = super::art::accepted()?.wrapping_sub(before);
            eprintln!("live hero DXGI accepted {accepted} frames in 1600 ms");
            assert!(accepted > 1, "mesh did not submit new frames");
            // Record only this panel, outside the measured interval. Timestamps
            // alone also advance for a static image on some display drivers.
            if std::env::var_os("GLASS_PULSE_RECORD").is_some() {
                let files: Vec<_> = (0..12)
                    .map(|i| dir.join(format!("motion-{}-{i:02}.png", std::process::id())))
                    .collect();
                let shots: Vec<_> = files
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (i as f32 * 200., p.as_path()))
                    .collect();
                watch(&mut host, &mut obs, 3400., &shots, |_, _| Ok(true))?;
                assert_ne!(
                    std::fs::read(&files[0])?,
                    std::fs::read(&files[11])?,
                    "unchanged active panel"
                );
            }
            super::art::loops(&host, &f, false);
            assert!(!super::art::running());
            super::art::release();
            assert!(!run.gaps.is_empty(), "no motion captured");
            eprintln!("display interval {refresh:.2} ms");
            cadence("live hero", run, refresh);
            drop(obs);
            host.park();
            super::app::retire_panel(&ui, &mut host)?;
            assert!(host.layer(key).is_err(), "parked mesh still mounted");
            let reopened = Instant::now();
            host.set_tree(f.tree.clone())?;
            f.install(&host)?;
            host.layer(key)?;
            eprintln!(
                "live hero remount {:.2} ms",
                reopened.elapsed().as_secs_f64() * 1000.
            );
            return Ok(());
        }
        assert_eq!(f.marks.counts.len(), 4);
        for v in [
            View::Session,
            View::Cpu,
            View::Mem,
            View::Gpu,
            View::Limit,
            View::Cleanup,
            View::Clips,
            View::Notes,
            View::Snippets,
        ] {
            assert!(f.find(&Act::Open(v)).is_some());
        }
        assert!(f.find(&Act::CalibAsk).is_some());
        let (w, h) = f.tree.size();
        let root = glass_ui::Node::leaf(w, h, glass_ui::Paint::Empty)?.with_children(vec![
            (0, 0, wallpaper(w, h, light)?),
            (0, 0, f.tree.clone()),
        ])?;
        let px = ui.offscreen(&root, 200)?;
        let stride = (w * 2 * 4) as usize;
        let hero = f.card[1] + 44 + look::FADE;
        let start = f
            .find(&Act::Open(View::Session))
            .ok_or("battery missing")?
            .r[1]
            - 4;
        let end = f.find(&Act::Open(View::Cleanup)).ok_or("tools missing")?.r[1] - 12;
        let mode = if light { "light" } else { "dark" };
        for (part, y, bottom) in [("hero", hero, hero + 160), ("pulse", start, end + 94)] {
            let rows = &px[y as usize * 2 * stride..bottom as usize * 2 * stride];
            glass_ui::diagnostics::png(
                &dir.join(format!("{part}-{mode}.png")),
                w * 2,
                (bottom - y) * 2,
                rows.to_vec(),
            )?;
        }
    }
    Ok(())
}

/// Opt-in only. Read actual Windows inventory without executing any helper action.
/// Pictures stay on this PC and are never uploaded or committed.
#[test]
#[ignore = "needs an idle Windows desktop and real device inventory"]
fn admin_inventory_real_200() -> R {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/admin-inventory");
    std::fs::create_dir_all(&dir)?;
    let ui = glass_ui::Ui::new_proof()?;
    let mut m = model(true);
    m.max_h = 870;
    for (view, label, _) in admin::TABS {
        m.view = view;
        let rows = admin::read(view);
        assert!(!rows.is_empty(), "{label} needs real inventory");
        assert!(
            rows.iter()
                .all(|row| matches!(row.act, Some(Act::AdminAsk(_))))
        );
        if view == View::Dns {
            assert_eq!(rows.len(), 4);
        }
        eprintln!("{label} count {}", rows.len());
        m.more.admin_rows = Some(rows);
        for light in [false, true] {
            let f = panel::render(&ui, Theme::new(light), &m, None, 0)?;
            assert!(f.cut.is_empty() && f.outside.is_empty(), "{label} layout");
            assert!(f.card[3] + 24 <= m.max_h);
            let style = if light { "light" } else { "dark" };
            shoot_screen(&ui, &dir, &format!("{label}-{style}"), &f, light)?;
        }
    }
    Ok(())
}

#[test]
fn review_shows_deltas_and_consumes_only_a_nonempty_selection_once() {
    let mut m = tuned(model(false));
    let rows = panel::page(&m, View::Review).rows;
    assert_eq!(rows[0].title, "Power mode");
    assert_eq!(rows[0].estimate.as_deref(), Some("Work → Silent"));
    assert!(rows[1].act.is_none());
    assert_eq!(rows[2].estimate.as_deref(), Some("100% → 80%"));
    assert_eq!(rows[3].estimate.as_deref(), Some("Optional"));
    assert!(!rows[3].current);
    assert_eq!(rows[4].title, "Apply 2 changes");
    for step in &mut m.tune.review.as_mut().expect("review ready").steps {
        step.selected = false;
    }
    let page = panel::page(&m, View::Review);
    let last = page.rows.last().expect("apply row");
    assert_eq!(last.title, "No changes selected");
    assert!(last.act.is_none());
    assert!(m.tune.take_review().is_none());
    m.tune.review.as_mut().expect("review retained").steps[0].selected = true;
    let plan = m.tune.take_review().expect("selected plan");
    assert_eq!(plan.changes(), 1);
    assert!(plan.closing().is_none());
    assert!(m.tune.take_review().is_none());
    assert_eq!(panel::page(&m, View::Review).heading, "Applying changes");
}
