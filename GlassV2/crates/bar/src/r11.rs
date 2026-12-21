//! Guarded, own-window navigation and visual checks, never a live command backend.
use super::*;
use control_center::{fixtures, render::render as page};
use glass_ui::diagnostics::menu_key;
use std::io::Write;

fn key(p: &mut Popup, key: u16, guard: &proof::Guard) -> Result<Event> {
    guard.check()?;
    menu_key(&p.host, key)?;
    let start = Instant::now();
    loop {
        guard.check()?;
        if let Some(event @ (Event::Focus(_) | Event::Activate(_) | Event::Close)) =
            p.input.poll(&mut p.host, &p.keys)?
        {
            return Ok(event);
        }
        if start.elapsed() > Duration::from_millis(400) {
            return Err("keyboard timeout".into());
        }
        Input::wait(&p.host, Duration::from_millis(8))?;
    }
}

pub fn run() -> Result<()> {
    let display = preview::display();
    let guard = proof::Guard::start(display)?;
    let mut out = std::fs::File::create("review11.txt")?;
    writeln!(
        out,
        "INCOMPLETE until END. Fixture only, no system controls."
    )?;
    let ui = Ui::new()?;
    let started = Instant::now();
    let available = preview::wallpaper_tone().is_some();
    writeln!(
        out,
        "4 wallpaper sample available={available} duration_us={}",
        started.elapsed().as_micros()
    )?;
    let s = Settings::default();
    let d = Data::fixture(true);
    let h = Interaction::default();
    let (layout, tree) = render(&ui, display.width, &s, &d, Time::SAMPLE, &h, 0)?;
    let y = display.preview_y(32);
    let mut bar = Window::new(&ui, display, y, layout, tree, false)?;
    guard.check()?;
    bar.host.show_inactive()?;
    guard.delay(&mut bar, 90)?;
    for scale in [100, 125, 150, 175, 200] {
        for ac in [false, true] {
            guard.check()?;
            let gaps = draw::check_gaps(&ui, scale, ac)?;
            writeln!(out, "2 fixture raster gaps={gaps:?} dpi={scale} ac={ac}")?;
            if gaps.len() != 3
                || gaps.windows(2).any(|w| w[0] != w[1])
                || gaps.iter().any(|&n| (9. - n).abs() > 0.5)
            {
                return Err("icon spacing".into());
            }
        }
    }
    for rgb in [0xeefafa, 0x111627, 0x758299] {
        guard.check()?;
        let look = Settings {
            wallpaper: rgb,
            ..s.clone()
        };
        let (fill, ink) = draw::auto_tone(&look).ok_or("no tone")?;
        let (_, tree) = render(&ui, display.width, &look, &d, Time::SAMPLE, &h, 0)?;
        bar.host.set_tree(tree)?;
        guard.delay(&mut bar, 90)?;
        let alpha = fill >> 24;
        let channel = |shift: u32| {
            (((fill >> shift) & 255) * alpha / 255
                + if ink == 0xffffffff { 255 - alpha } else { 0 })
                << shift
        };
        let worst = channel(16) | channel(8) | channel(0);
        let a = config::luminance(worst) + 0.05;
        let b = config::luminance(ink) + 0.05;
        let ratio = a.max(b) / a.min(b);
        writeln!(
            out,
            "4 visible auto plate={fill:x} ink={ink:x} calculated extreme contrast={ratio:.2}"
        )?;
        if ratio < 4.5 {
            return Err("contrast".into());
        }
    }
    let mut state = fixtures::sample();
    state.open(Page::Center);
    let theme = panels::theme(&s, Route::Center);
    let frame = page(&ui, &state, theme, 760)?;
    let at = [
        (display.pixels - 400 * display.percent as i32 / 100).max(0),
        y + (36 * display.percent / 100) as i32,
    ];
    let motion = resolve(&s, &d, Preset::Snappy, "menus");
    let mut p = Popup::new(
        &ui,
        Panel::Menu(Route::Center),
        frame.tree.clone(),
        at,
        0.8,
        0,
    )?;
    p.keys = frame.install(&p.host)?;
    p.keys.truncate(frame.hits.len());
    guard.check()?;
    p.open(motion, false)?;
    if !p.focus.as_ref().is_some_and(glass_ui::MenuFocus::active) {
        return Err("activation denied".into());
    }
    let first = key(&mut p, 9, &guard)?;
    let second = key(&mut p, 40, &guard)?;
    if first != Event::Focus(p.keys[0]) || second != Event::Focus(p.keys[1]) {
        return Err("keyboard order".into());
    }
    panels::input(&frame, &p.host, 0., &second, &mut state, motion, |_| false)?;
    p.host.set_tree(page(&ui, &state, theme, 760)?.tree)?;
    p.host.layer(998)?;
    if key(&mut p, 13, &guard)? != Event::Activate(p.keys[1])
        || key(&mut p, 27, &guard)? != Event::Close
    {
        return Err("navigation".into());
    }
    writeln!(out, "1 Tab Down focus ring Enter Escape received")?;
    guard.check()?;
    let other = ui.host(Kind::Popup, &frame.tree, 0, false)?;
    let transfer = other.show_menu()?;
    if !transfer.active() || !p.focus.as_ref().is_some_and(glass_ui::MenuFocus::lost) {
        return Err("deactivation missed".into());
    }
    drop(transfer);
    drop(other);
    if !p.focus.as_ref().is_some_and(glass_ui::MenuFocus::active) {
        return Err("focus restoration".into());
    }
    writeln!(
        out,
        "8 immediate activation transfer and restoration passed"
    )?;
    fixtures::review(&ui, &mut p.host, &mut || guard.check())?;
    writeln!(out, "3 5 6 7 10 11 panel fixtures passed")?;
    state.open(Page::Center);
    let frame = page(&ui, &state, theme, 290)?;
    if frame.max_scroll < 50 {
        return Err("scroll fixture not tall".into());
    }
    p.host.set_tree(frame.tree.clone())?;
    p.install(&frame)?;
    let scale = p.host.scale();
    let scroll = p.input.scroller().ok_or("missing viewport")?;
    let limit = scroll.limit();
    guard.delay(&mut bar, 100)?;
    scroll.wheel(-10, true, scale, motion)?;
    guard.delay(&mut bar, 140)?;
    let fine = scroll.position()?;
    scroll.wheel(-120, false, scale, motion)?;
    guard.delay(&mut bar, 360)?;
    let coarse = scroll.position()?;
    scroll.drag_to(limit)?;
    guard.delay(&mut bar, 120)?;
    scroll.wheel(-40, true, scale, motion)?;
    guard.delay(&mut bar, 55)?;
    let mut pull = scroll.position()?;
    for _ in 0..20 {
        guard.delay(&mut bar, 20)?;
        pull = pull.max(scroll.position()?);
    }
    guard.delay(&mut bar, 120)?;
    let landed = scroll.position()?;
    writeln!(
        out,
        "9 scale={scale} fine={fine} wheel={coarse} limit={limit} edge={pull} landed={landed}"
    )?;
    if (fine / scale - 3.5).abs() > 0.6
        || coarse <= fine
        || coarse > limit + 0.5
        || pull <= limit
        || (landed - limit).abs() > 0.5
    {
        return Err("scroll response".into());
    }

    p.close(motion)?;
    guard.delay(&mut bar, 130)?;
    writeln!(out, "END")?;
    Ok(())
}
