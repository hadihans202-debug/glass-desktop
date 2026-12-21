//! Release measurements on nonactivating synthetic hosts only.
use super::*;
use glass_ui::diagnostics as diag;
use std::{fs::File, io::Write};
struct Probe {
    file: File,
    base: usize,
    peak: usize,
    input: Option<u32>,
    fullscreen: Fullscreen,
}
impl Probe {
    fn record(&mut self, stage: &str, i: usize) -> Result<()> {
        let s = glass_sys::sample()?;
        self.peak = self.peak.max(s.private_working_set);
        writeln!(
            self.file,
            "{stage} n={i} delta={} peak={} ws={} commit={} peak_commit={} handles={}",
            s.private_working_set as i64 - self.base as i64,
            self.peak - self.base,
            s.resident,
            s.private_commit,
            s.peak_commit,
            glass_sys::handle_count()?
        )?;
        Ok(())
    }
    fn wait(&mut self, end: Instant) -> Result<()> {
        loop {
            Input::pump(&mut [])?;
            if self.input.is_some() && self.input != Some(diag::last_input()?)
                || self.fullscreen.active(&[])?
            {
                return Err("interrupted".into());
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            Input::wait_events(None, &[], left.min(Duration::from_millis(400)))?;
        }
        Ok(())
    }
    fn pause(&mut self, ms: u64) -> Result<()> {
        self.wait(Instant::now() + Duration::from_millis(ms))
    }
}
pub fn budget(short: bool) -> Result<()> {
    let ui = Ui::new()?;
    let plate = diag::plate(&ui, Kind::Bar)?;
    let host = ui.host(Kind::Bar, &plate, 100, false)?;
    let mut p = Probe {
        file: File::create("nc-budget.txt")?,
        base: 0,
        peak: 0,
        input: Some(diag::last_input()?),
        fullscreen: Fullscreen::default(),
    };
    let mut o = Options::default();
    let mut board = widgets::Board::new(false, &o)?;
    let mut a = cue::Agenda::default();
    a.update(cue::sample(feed::now()));
    let source = feed::Source::start(true, || {});
    let mut c = list::Center::default();
    c.sync(feed::fixtures(36, feed::now()), false);
    let mode = diag::display_mode(&host)?.hz;
    writeln!(
        p.file,
        "mode={mode} dwm={} scale={} fade={}",
        diag::timing()?.0,
        preview::display().percent,
        o.motion("nc_open").fade
    )?;
    p.pause(2000)?;
    p.base = glass_sys::sample()?.private_working_set;
    p.record("base", 0)?;
    for i in 0..5 {
        let start = Instant::now();
        c.show(&ui, &o)?;
        let us = start.elapsed().as_micros();
        if c.surface
            .as_ref()
            .is_some_and(|s| diag::owns_focus(&s.host))
        {
            return Err("focus".into());
        }
        glass_ui::flush_frame()?;
        writeln!(
            p.file,
            "open={i} handler_us={us} flush_us={}",
            start.elapsed().as_micros()
        )?;
        p.pause(550)?;
        if i < 4 {
            c.hide();
            p.pause(120)?;
        }
    }
    if !c.surface.as_ref().ok_or("panel")?.host.capture_excluded()? {
        return Err("panel capture".into());
    }
    writeln!(p.file, "panel_excluded=true")?;
    if short {
        let panel = c.surface.as_ref().ok_or("panel")?.host.hwnd();
        let mut queue = VecDeque::from([c.cards[0].clone()]);
        protect_pending(&o, &mut c, &mut queue, &mut None);
        c.tick(&ui, &o)?;
        if !c.showing || c.surface.as_ref().ok_or("panel")?.host.hwnd() != panel || queue.len() != 1
        {
            return Err("reload".into());
        }
        c.event(Event::Hover(Some(100)), &source, &mut o, false)?;
        c.event(Event::Hover(None), &source, &mut o, false)?;
        writeln!(p.file, "reload=retained queue=1 hover=reversed")?;
    }
    p.record("center", 0)?;
    if let Err(e) = board.tick(&ui, &o, &a, false) {
        writeln!(
            p.file,
            "failed_host={} code={:?}",
            board.hosts.len(),
            glass_ui::diagnostics::failure_code(&*e)
        )?;
        return Err(e);
    }
    writeln!(p.file, "hosts={}", board.hosts.len())?;
    p.pause(650)?;
    if board.hosts.iter().any(|s| diag::owns_focus(&s.host)) {
        return Err("focus".into());
    }
    if board.hosts.len() != 6 {
        return Err("six widgets required".into());
    }
    p.record("six", 0)?;
    if short {
        let affinity = board.hosts[0].host.capture_excluded().ok();
        writeln!(p.file, "capture_exclusion={affinity:?}")?;
    }
    for fan in [false, true] {
        let before = diag::presentation_counts()?;
        let mut worst = 0;
        let mut moved = false;
        for i in 0..if fan { 6 } else { 60 } {
            let t = Instant::now();
            let event = if fan {
                Event::Activate(103)
            } else {
                Event::Wheel(1, if i < 30 { -24 } else { 24 })
            };
            c.event(event, &source, &mut o, false)?;
            c.tick(&ui, &o)?;
            worst = worst.max(t.elapsed().as_micros());
            p.pause(if fan { 620 } else { 10 })?;
            if let Some(scroll) = c.surface.as_mut().and_then(|s| s.input.scroller()) {
                moved |= scroll.position()?.abs() > 1.;
            }
        }
        p.pause(800)?;
        c.tick(&ui, &o)?;
        let after = diag::presentation_counts()?;
        writeln!(
            p.file,
            "fan={fan} moved={moved} max_us={worst} missed={} dropped={}",
            after.0.saturating_sub(before.0),
            after.1.saturating_sub(before.1)
        )?;
    }
    c.hide();
    if short {
        writeln!(p.file, "edit start")?;
        gallery::exercise(&ui, &mut board, &a, &o)?;
        writeln!(p.file, "edit resize refresh share restored")?;
        o.values.insert("reduce_motion".into(), "1".into());
        c.show(&ui, &o)?;
        p.pause(170)?;
        c.hide();
        let mut cue = cue::Cue::default();
        cue.update(&ui, &o, 1, a.next(feed::now()), true)?;
        p.pause(180)?;
        o.values.remove("reduce_motion");
        cue.update(&ui, &o, 2, None, true)?;
        p.pause(250)?;
        cue.update(&ui, &o, 3, a.next(feed::now()), true)?;
        p.pause(400)?;
        writeln!(p.file, "cue reduced and normal")?;
    }
    p.record("warm", 0)?;
    let cpu = glass_sys::sample()?.cpu;
    let idle = Instant::now();
    let secs = if short { 2 } else { 30 };
    for _ in 0..secs {
        p.pause(1000)?;
        board.tick(&ui, &o, &a, false)?
    }
    writeln!(
        p.file,
        "idle_s={secs} cpu_pct={:.4}",
        (glass_sys::sample()?.cpu - cpu).as_secs_f64() * 100. / idle.elapsed().as_secs_f64()
    )?;
    let start = Instant::now();
    let n = if short { 3 } else { 200 };
    for i in 0..n {
        let at = start + Duration::from_secs(i as u64 * 3);
        let mut b = Banner::new(&ui, feed::fixtures(1, feed::now()).remove(0), &o)?;
        board.add(6 + i % 4, i % 3, [600, 240]);
        board.tick(&ui, &o, &a, false)?;
        if board.hosts.len() != 7 {
            return Err("add".into());
        }
        p.wait(at + Duration::from_millis(500))?;
        if i == 0 {
            b.hover(&ui, true, &o)?;
            p.pause(180)?;
            b.hover(&ui, false, &o)?;
        }
        if diag::owns_focus(&b.surface.host) {
            return Err("focus".into());
        }
        p.record("banner", i)?;
        p.wait(at + Duration::from_millis(1400))?;
        drop(b);
        board.edit = true;
        board.event(6, Event::Activate(40), &a);
        board.edit = false;
        board.tick(&ui, &o, &a, false)?;
        c.show(&ui, &o)?;
        p.wait(at + Duration::from_millis(2300))?;
        p.record("cycle", i)?;
        c.hide();
        p.wait(at + Duration::from_secs(3))?;
    }
    writeln!(
        p.file,
        "banners={n} elapsed_ms={}",
        start.elapsed().as_millis()
    )?;
    p.record("end", n)?;
    if short {
        // A disposable local editor stands in for the prior app. No real
        // keyboard input, notification delivery or third-party window.
        {
            p.pause(100)?;
            let mut prior = ui.host(Kind::Popup, &plate, 0, false)?;
            prior.place(origin(WIDTH), 22., 0)?;
            let _guard = prior.show_menu()?;
            if diag::owns_focus(&prior) {
                let mut b = Banner::new(&ui, feed::fixtures(1, feed::now()).remove(0), &o)?;
                let _old = b.edit(&ui, 0, &o)?;
                if !diag::owns_focus(&b.surface.host) {
                    return Err("reply focus".into());
                }
                let (_, _, draft) = b.reply.as_mut().ok_or("editor")?;
                for unit in "test 🎵".encode_utf16() {
                    type_unit(draft, &mut b.high, unit)
                }
                b.surface.host.set_tree(reply_tree(&ui, &b.card, draft)?)?;
                drop(b);
                if !diag::owns_focus(&prior) {
                    return Err("restore focus".into());
                }
                writeln!(p.file, "reply_focus=restored")?;
            } else {
                writeln!(p.file, "reply_focus=unavailable")?
            }
        }
        drop(c);
        opens(&ui, &o, &mut p, false)?;
    }
    Ok(())
}
pub fn offscreen_frames() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut p = Probe {
        file: File::create("nc-frames.txt")?,
        base: 0,
        peak: 0,
        input: None,
        fullscreen: Fullscreen::default(),
    };
    p.pause(1)?;
    writeln!(
        p.file,
        "hidden=true dwm={} scale={}",
        diag::timing()?.0,
        preview::display().percent
    )?;
    opens(&ui, &Options::default(), &mut p, true)
}
fn opens(ui: &Ui, o: &Options, p: &mut Probe, hidden: bool) -> Result<()> {
    let mut c = list::Center::timing_fixture(if hidden {
        preview::display().percent
    } else {
        0
    });
    c.sync(feed::fixtures(36, feed::now()), false);
    c.show(ui, o)?;
    p.pause(500)?;
    let h = &c.surface.as_ref().ok_or("panel")?.host;
    if hidden && h.visible() {
        return Err("fixture visibility".into());
    }
    let mut observer = if hidden {
        diag::Observer::proof(h)?
    } else {
        diag::Observer::new(h)?
    };
    let scale = h.scale();
    p.pause(500)?;
    writeln!(
        p.file,
        "visibility={}",
        if hidden {
            "opacity-proxy"
        } else {
            "window-uncloak"
        }
    )?;
    for i in 0..20 {
        for _ in 0..8 {
            if observer.coverage(scale)?.is_none() {
                break;
            }
        }
        c.hide();
        p.pause(150)?;
        let mut cleared = false;
        for _ in 0..8 {
            match observer.coverage(scale)? {
                Some((_, width)) => cleared = width == 0,
                None => break,
            }
        }
        if hidden && !cleared {
            return Err("hidden frame did not clear".into());
        }
        let (vblank, period, count) = diag::refresh_grid()?;
        let stamp = diag::clock()?;
        c.show(ui, o)?;
        let end = diag::clock()?;
        let handler = (end - stamp) / 10;
        let next = period - (end - vblank).rem_euclid(period);
        let mut first = None;
        for _ in 0..80 {
            p.pause(2)?;
            if let Some((t, w)) = observer.coverage(scale)?
                && t >= stamp
                && w > 1
            {
                // cRefresh may advance by one while qpcVBlank moves by several
                // periods on an idle compositor. Keep both raw deltas and count
                // against the QPC refresh grid, never the number of callbacks.
                let (blank2, period2, count2) = diag::refresh_grid()?;
                let frames = 1 + ((t - end - next + period / 2).div_euclid(period)).max(0);
                writeln!(
                    p.file,
                    "period_end_us={} refresh_delta={} blank_delta_us={}",
                    period2 / 10,
                    count2 as i64 - count as i64,
                    (blank2 - vblank) / 10
                )?;
                writeln!(
                    p.file,
                    "refresh={frames} next_us={} period_us={} captured_after_handler_us={}",
                    next / 10,
                    period / 10,
                    (t - end) / 10
                )?;
                first = Some(((t - stamp) / 10, w));
                break;
            }
        }
        writeln!(
            p.file,
            "wgc={i} handler_us={handler} first_us_width={first:?}"
        )?;
        if first.is_none() {
            return Err("missing opening frame".into());
        }
        p.pause(550)?;
    }
    Ok(())
}

// Opt-in only. The caller checks the quiet period and game list before launch.
// The moving window and all twelve tiles belong to this test.
#[test]
#[ignore = "visible synthetic windows, requires quiet desktop"]
fn panel_and_overlap() -> Result<()> {
    let ui = Ui::new()?;
    let mut p = Probe {
        file: File::create("nc-overlap.txt")?,
        base: 0,
        peak: 0,
        input: Some(diag::last_input()?),
        fullscreen: Fullscreen::default(),
    };
    let o = Options::default();
    let mark = |stage: &str| println!("stage={stage} stamp={:?}", std::time::SystemTime::now());
    p.pause(100)?;
    writeln!(
        p.file,
        "dwm={} scale={}",
        diag::timing()?.0,
        preview::display().percent
    )?;
    mark("panel");
    opens(&ui, &o, &mut p, false)?;
    mark("prepare");
    let data = widgets::Data::fixture();
    let mut agenda = cue::Agenda::default();
    agenda.update(cue::sample(feed::now()));
    let mut hosts = vec![];
    let s = preview::display().percent as f32 / 100.;
    for kind in 0..12 {
        p.pause(1)?;
        let t = grid::Tile {
            kind,
            size: 0,
            x: 0,
            y: 0,
        };
        let n = widgets::tile(&ui, t, &data, &agenda, false, false)?;
        let mut h = ui.host(Kind::Bar, &n, 0, false)?;
        h.place(
            [
                ((20 + kind % 4 * 234) as f32 * s) as i32,
                ((60 + kind / 4 * 162) as f32 * s) as i32,
            ],
            22.,
            0,
        )?;
        h.show_inactive()?;
        hosts.push(h);
    }
    let n = rect(320, 260, 0xff234562, 12.)?.keyed(1);
    let mut mover = ui.host(Kind::Bar, &n, 0, false)?;
    mover.place([0, 100], 12., 0)?;
    mover.show_inactive()?;
    p.pause(700)?;
    mark("overlap");
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        let t = start.elapsed().as_secs_f32();
        mover.place(
            [
                ((360. + 335. * (t * 3.).sin()) * s) as i32,
                ((190. + 120. * (t * 4.).cos()) * s) as i32,
            ],
            12.,
            0,
        )?;
        p.pause(9)?;
    }
    mark("done");
    Ok(())
}
