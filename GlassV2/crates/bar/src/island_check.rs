//! Phase 3 budgets. Synthetic inputs only, no live readers or settings.
use super::*;
use glass_sys::memory::Reading;

fn album() -> Image {
    let pixels = (0..256u32 * 256)
        .flat_map(|i| {
            let t = ((i % 256 + i / 256) / 2) as u8;
            [70 + t / 2, 80 + t / 3, 230 - t / 2, 255]
        })
        .collect::<Vec<_>>();
    Image {
        width: 256,
        height: 256,
        pixels: pixels.into(),
    }
}

fn settle(w: &mut Window, duration: Duration) -> Result<()> {
    let start = Instant::now();
    loop {
        Input::pump(&mut [])?;
        let left = duration.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Ok(());
        }
        Input::wait(&w.host, left.min(Duration::from_secs(1)))?;
    }
}

pub fn hidden() -> Result<()> {
    let mut report = File::create("island-budget.txt")?;
    writeln!(report, "INCOMPLETE until END, synthetic hidden host")?;
    let ui = Ui::new()?;
    let display = preview::display();
    let s = Settings::default();
    let mut h = Interaction::default();
    let mut d = Data::fixture(false);
    d.charging = false;
    let (layout, node) = render(&ui, display.width, &s, &d, Time::SAMPLE, &h, 0)?;
    let mut w = Window::new(&ui, display, display.preview_y(32), layout, node, true)?;
    let adapter = w.host.adapter()?;
    let mut readings = Vec::new();
    let mut ok = true;
    for (label, song, playing) in [
        ("idle", false, false),
        ("playing", true, true),
        ("card", true, true),
        ("paused", true, false),
        ("fan", true, true),
        ("closed", false, false),
    ] {
        let mut data = Data::fixture(song);
        data.charging = false;
        data.playing = playing;
        data.artwork = song.then(album);
        h = Interaction::default();
        if label == "fan" {
            use crate::activities::{Deck, Kind::*};
            h.activities = Deck::fixture(&[Timer, Stopwatch, Calendar], 0);
            h.fan = true;
        }
        update(&ui, &mut w, &s, &data, &h, 0)?;
        let mut popup = None;
        if label == "card" {
            let tree = panel(&ui, Panel::Song, &s, &data, &h.player)?;
            let mut card = Popup::new(&ui, Panel::Song, tree, [0, 0], 0.5, display.percent)?;
            card.open(resolve(&s, &data, Preset::Snappy, "popup"), true)?;
            for i in 0..crate::animations::BAR_PERIODS.len() {
                card.host.repeat(
                    draw::EQ + i,
                    glass_ui::Loop::Height,
                    i as f32 * 0.31,
                    s.fps,
                    true,
                )?;
            }
            popup = Some(card);
        }
        settle(&mut w, Duration::from_secs(2))?;
        let before = Reading::capture(&adapter)?;
        let start = Instant::now();
        let counts = ui.counters();
        settle(&mut w, Duration::from_secs(20))?;
        let after = Reading::capture(&adapter)?;
        let elapsed = start.elapsed();
        let cpu = after.cpu_pct(before, elapsed).ok_or("counter reset")?;
        if elapsed.as_secs() > 21
            || w.host.visible()
            || popup.as_ref().is_some_and(|p| p.host.visible())
        {
            return Err("invalid sample".into());
        }
        write!(
            report,
            "stage={label} ms={} cpu_pct={cpu:.4} ",
            elapsed.as_millis()
        )?;
        after.write(&mut report)?;
        writeln!(report)?;
        writeln!(
            report,
            "rasters={} factories={}",
            ui.counters().0 - counts.0,
            ui.counters().1 - counts.1
        )?;
        readings.push(after);
        ok &= if playing { cpu < 1. } else { cpu <= 0.1 };
    }
    let delta = |read: fn(&Reading) -> u64| {
        readings[1..]
            .iter()
            .map(read)
            .max()
            .unwrap_or(0)
            .saturating_sub(read(&readings[0]))
    };
    let ws = delta(|r| r.ws);
    let commit = delta(|r| r.commit);
    ok &= ws <= 10_000_000 && commit <= 10_000_000;
    writeln!(
        report,
        "END ws_added={ws} commit_added={commit} passed={ok}"
    )?;
    if !ok {
        return Err("island budget exceeded".into());
    }
    Ok(())
}

// Exercise the retained bar on the actual display. No foreground transfer,
// capture of other windows or input injection is needed.
pub fn visible() -> Result<()> {
    let display = preview::display();
    let guard = Guard::start(display)?;
    let mut report = File::create("island-timing.txt")?;
    writeln!(report, "INCOMPLETE until END")?;
    let ui = Ui::new()?;
    let s = Settings::default();
    let mut d = Data::fixture(true);
    d.artwork = Some(album());
    d.charging = false;
    let h = Interaction::default();
    let (layout, node) = render(&ui, display.width, &s, &d, Time::SAMPLE, &h, 0)?;
    let mut w = Window::new(&ui, display, display.preview_y(32), layout, node, false)?;
    let mode = dx::display_mode(&w.host)?;
    if mode.hz != 120 || !resolve(&s, &d, Preset::Default, "layout").live {
        return Err("motion off".into());
    }
    guard.check()?;
    w.host.show_inactive()?;
    update(&ui, &mut w, &s, &d, &h, 0)?;
    guard.delay(&mut w, 300)?;
    let adapter = w.host.adapter()?;
    let before = Reading::capture(&adapter)?;
    let steady = Instant::now();
    guard.delay(&mut w, 2500)?;
    let cpu = Reading::capture(&adapter)?
        .cpu_pct(before, steady.elapsed())
        .ok_or("counter reset")?;
    writeln!(report, "visible_compact_cpu_pct={cpu:.4}")?;
    let mut passed = cpu < 1.;
    for active in [false, true] {
        let mut interaction = Interaction::default();
        d.playing = active;
        update(&ui, &mut w, &s, &d, &interaction, 0)?;
        guard.delay(&mut w, 600)?;
        let (missed, dropped) = dx::presentation_counts()?;
        let start = Instant::now();
        let mut events = 0;
        let mut mini = w.layout.music.w;
        for cycle in 0u64..3 {
            for offset in [0, 510, 830, 1140, 1560, 1930, 2070, 2390] {
                let now = cycle * 2750 + offset;
                let remaining = now.saturating_sub(start.elapsed().as_millis() as u64);
                guard.delay(&mut w, remaining)?;
                if active {
                    use crate::activities::{Deck, Kind as Activity};
                    use Activity::{Calendar, Stopwatch, Timer};
                    match offset {
                        0 => interaction.peek_until = now + 500,
                        830 => interaction.activities = Deck::fixture(&[Timer], now),
                        1140 => {
                            interaction.activities =
                                Deck::fixture(&[Timer, Stopwatch, Calendar], now)
                        }
                        1560 | 2070 => interaction.fan = true,
                        1930 => interaction.fan = false,
                        2390 => interaction = Interaction::default(),
                        _ => {}
                    }
                    update(&ui, &mut w, &s, &d, &interaction, now)?;
                    match offset {
                        0 if w.layout.music.w <= mini => return Err("title did not expand".into()),
                        510 if w.layout.music.w > mini => {
                            return Err("title did not collapse".into());
                        }
                        830 => {
                            if w.layout.spread != 1 {
                                return Err("second activity absent".into());
                            }
                            w.host.layer(Route::SIDE[0].key())?;
                        }
                        1560 | 2070 => {
                            if w.layout.spread < 3 {
                                return Err("fan absent".into());
                            }
                            w.host.layer(Route::SIDE[2].key())?;
                        }
                        1140 | 1930 if w.layout.badge.is_none() => {
                            return Err("count absent".into());
                        }
                        2390 => mini = w.layout.music.w,
                        _ => {}
                    }
                    events += 1;
                }
            }
        }
        guard.delay(
            &mut w,
            8250u64.saturating_sub(start.elapsed().as_millis() as u64),
        )?;
        let (m, drops) = dx::presentation_counts()?;
        let m = m.checked_sub(missed).ok_or("counter reset")?;
        let drops = drops.checked_sub(dropped).ok_or("counter reset")?;
        writeln!(
            report,
            "active={active} hz={} events={events} elapsed_ms={} missed={m} dropped={drops}",
            mode.hz,
            start.elapsed().as_millis()
        )?;
        passed &= m == 0 && drops == 0 && mode == dx::display_mode(&w.host)?;
    }
    // Keep the hover card non-activating throughout the proof.
    let mut interaction = Interaction::default();
    let key = Route::Song.key();
    w.event((0, Event::Hover(Some(key))), &s, &mut interaction, 0);
    update(&ui, &mut w, &s, &d, &interaction, 0)?;
    guard.delay(&mut w, 430)?;
    if current(&interaction, &d, 419).is_some()
        || current(&interaction, &d, 430) != Some(Panel::Song)
    {
        return Err("hover timing".into());
    }
    let node = panel(&ui, Panel::Song, &s, &d, &interaction.player)?;
    let (xy, pivot) = place(display, w.y, w.layout.music, w.layout.height, node.size().0);
    let mut popup = Popup::new(&ui, Panel::Song, node, xy, pivot, 0)?;
    let motion = resolve(&s, &d, Preset::Snappy, "popup");
    popup.open(motion, false)?;
    for i in 0..crate::animations::BAR_PERIODS.len() {
        popup.host.repeat(
            draw::EQ + i,
            glass_ui::Loop::Height,
            i as f32 * 0.31,
            s.fps,
            true,
        )?;
    }
    guard.delay(&mut w, 450)?;
    w.event((0, Event::Hover(None)), &s, &mut interaction, 880);
    guard.delay(&mut w, 100)?;
    w.event((0, Event::Hover(Some(key))), &s, &mut interaction, 980);
    if current(&interaction, &d, 980) != Some(Panel::Song) {
        return Err("card flicker".into());
    }
    w.event((0, Event::Hover(None)), &s, &mut interaction, 1000);
    guard.delay(&mut w, 370)?;
    if current(&interaction, &d, 1370).is_some() {
        return Err("card stuck".into());
    }
    popup.close(motion)?;
    update(&ui, &mut w, &s, &d, &interaction, 1370)?;
    guard.delay(&mut w, 180)?;
    drop(popup);
    writeln!(report, "hover=true reenter=true collapse=true")?;
    let event = Data {
        toast: Some(glass_sys::system_toasts::Toast::ChargeLimit(80)),
        ..Default::default()
    };
    interaction.activities.update(&d, &event, 1600);
    update(&ui, &mut w, &s, &d, &interaction, 1600)?;
    if w.layout.toast.is_none() {
        return Err("toast hidden".into());
    }
    guard.delay(&mut w, 1510)?;
    update(&ui, &mut w, &s, &d, &interaction, 3110)?;
    if w.layout.toast.is_some() {
        return Err("toast lingered".into());
    }
    guard.delay(&mut w, 200)?;
    writeln!(report, "toast_appeared=true toast_expired=true")?;
    writeln!(report, "END passed={passed}")?;
    if !passed {
        return Err("presentation missed".into());
    }
    Ok(())
}
