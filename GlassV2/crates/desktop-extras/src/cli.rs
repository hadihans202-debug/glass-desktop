//! `GlassV2.exe --desktop-preview`: hidden pictures and short on-screen previews for Part D.
//! Preview runs never act: every command is only named on stdout.
use crate::{
    Act, Frame, Look, MARGIN, Result, about::Specs, corners, fx, menu, pictures, sheets, stacks,
};
use glass_ui::{Event, Host, Input, Kind, Motion, Preset, Ui};
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_RETURN, VK_SPACE};

const LIMIT: Duration = Duration::from_secs(55);

fn keep(k: &str) -> bool {
    k.starts_with("corner_")
        || k.starts_with("glass_")
        || k.starts_with("anim")
        || matches!(
            k,
            "reduce_motion"
                | "wallpaper_click"
                | "desktop_menu"
                | "stacks_shortcuts"
                | "desktop_stacks"
        )
}
fn settings() -> Result<glass_core::Settings> {
    let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("no app data")?)
        .join(r"GlassV2\Desktop");
    let v1 =
        std::path::Path::new(r"C:\Program Files\G14 Tools\ModePicker\Glass\glass-settings.txt");
    Ok(glass_core::Settings::open_selected(
        &dir,
        v1.exists().then_some(v1),
        keep,
    )?)
}
// The host owns the mounted tree. Keep only cheap hit metadata in the
// event loop, as Settings already does. Read the plate dimensions first.
fn take_panel_tree(frame: &mut Frame) -> Result<glass_ui::Node> {
    Ok(std::mem::replace(
        &mut frame.tree,
        glass_ui::Node::leaf(1, 1, glass_ui::Paint::Empty)?,
    ))
}

#[test]
fn handing_off_panel_tree_preserves_live_hit_targets() -> Result<()> {
    let mut frame = Frame {
        tree: glass_ui::Node::leaf(472, 716, glass_ui::Paint::Empty)?,
        hits: vec![(4, [12, 12, 100, 32], Act::About)],
    };
    let tree = take_panel_tree(&mut frame)?;
    assert_eq!(tree.size(), (472, 716));
    assert_eq!(frame.tree.size(), (1, 1));
    assert_eq!(frame.act(4), Some(Act::About));
    Ok(())
}

fn plate_px(f: &Frame, scale: f32) -> [i32; 2] {
    let (w, h) = f.tree.size();
    [w - 2 * MARGIN, h - 2 * MARGIN].map(|v| (v as f32 * scale).round() as i32)
}
fn key_down(k: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    // SAFETY: read-only key state.
    unsafe {
        windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(k.0 as i32) as u16 & 0x8000
            != 0
    }
}
fn area() -> [i32; 4] {
    glass_sys::desktop::work_area()
        .map_or(corners::screen(), |r| [r.left, r.top, r.right, r.bottom])
}

/// Name what a worker did; nothing personal (no paths) is printed.
fn report(
    a: Act,
    r: std::result::Result<std::result::Result<bool, String>, std::sync::mpsc::TryRecvError>,
) -> bool {
    match r {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => println!("{a:?}: owned by another part (not run here)"),
        Ok(Err(_)) => println!("{a:?}: failed"),
        Err(_) => println!("{a:?}: still running"),
    }
    false
}
/// One glass popup: springs open from `at` (or centred), hover, activate, Esc/click-away.
fn popup(
    ui: &Ui,
    render: &dyn Fn(Option<usize>) -> Result<Frame>,
    at: Option<[i32; 2]>,
    m: Motion,
    end: Instant,
) -> Result<Option<Act>> {
    sheet(ui, render, at, m, end, true)
}
/// Opened by nobody's click (`asked` false: What's New after an update) it is a no-activate
/// window that never takes the keyboard from the app or game in front; clicks on it still
/// work, and it closes when the front app changes (its click-away).
fn sheet(
    ui: &Ui,
    render: &dyn Fn(Option<usize>) -> Result<Frame>,
    at: Option<[i32; 2]>,
    m: Motion,
    end: Instant,
    asked: bool,
) -> Result<Option<Act>> {
    let mut frame = render(None)?;
    let kind = if asked { Kind::Popup } else { Kind::Bar };
    let mut host = ui.host(kind, &frame.tree, 0, false)?;
    host.animate_close();
    let scale = host.scale();
    let plate = plate_px(&frame, scale);
    drop(take_panel_tree(&mut frame)?);
    let a = area();
    let cursor = at.unwrap_or([(a[0] + a[2] - plate[0]) / 2, (a[1] + a[3] - plate[1]) / 2]);
    let (origin, pivot) = menu::place(cursor, plate, (MARGIN as f32 * scale).round() as i32, a);
    let pivot = if at.is_some() { pivot } else { [0.5, 0.5] };
    host.place(origin, 0., 0)?;
    fx::prepare(&host, if at.is_some() { fx::MENU } else { fx::SHEET })?;
    let focus = if asked {
        Some(host.show_menu()?)
    } else {
        host.show_inactive()?;
        None
    };
    // SAFETY: a plain read of the front window.
    let front = || unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    let first = front();
    let mut t = fx::open(&host, pivot, m)?;
    let keys = menu::nav_order(&frame);
    let mut input = Input::default();
    let mut hover = None;
    // Restart, Shut Down and Log Out fill a ring for 0.6 s, held with the mouse or with
    // Enter/Space; letting go, sliding off, moving focus or Esc cancels.
    let mut hold = menu::Hold::default();
    let mut ring = None;
    let mut keyboard = false;
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let result = loop {
        let away = match &focus {
            Some(f) => f.lost(),
            None => front() != first || !host.visible(),
        };
        if Instant::now() > end || away {
            break None;
        }
        Input::wait(
            &host,
            Duration::from_millis(if ring.is_some() { 16 } else { 100 }),
        )?;
        if keyboard && !key_down(VK_RETURN) && !key_down(VK_SPACE) {
            hold.release();
            (ring, keyboard) = (None, false);
        }
        if let Some(a) = hold.tick(now()) {
            break Some(a);
        }
        let mut picked = None;
        while let Some(ev) = input.poll(&mut host, &keys)? {
            let held = hold.key();
            let moved = match ev {
                Event::Hover(h) => Some(h),
                Event::Focus(id) => Some(Some(id)),
                _ => None,
            };
            let next = match ev {
                // Sliding off the held button, or moving focus away, cancels.
                _ if held.is_some() && moved.is_some_and(|t| t != held) => {
                    hold.release();
                    (ring, keyboard) = (None, false);
                    moved.flatten()
                }
                Event::Hover(h) => h,
                Event::Focus(id) => Some(id),
                Event::Press(id) => {
                    if let Some(a) = frame.act(id)
                        && hold.press(id, a, now())
                    {
                        ring = Some(fx::hold_ring(&host, id + 4, true)?);
                    }
                    Some(id)
                }
                Event::Cancel | Event::Release(_) | Event::Drag(..) => {
                    hold.release();
                    (ring, keyboard) = (None, false);
                    hover
                }
                // A mouse-up before the ring is full cancels.
                Event::Activate(_) if hold.release() => {
                    (ring, keyboard) = (None, false);
                    hover
                }
                // Enter/Space on a power button starts the same ring; held keys keep it going.
                Event::Activate(id) if frame.act(id).is_some_and(|a| hold.press(id, a, now())) => {
                    ring = Some(fx::hold_ring(&host, id + 4, true)?);
                    keyboard = true;
                    Some(id)
                }
                Event::Activate(id) => {
                    picked = Some(frame.act(id));
                    break;
                }
                Event::Close => {
                    picked = Some(None);
                    break;
                }
                _ => hover,
            };
            if next != hover {
                hover = next;
                frame = render(hover)?;
                host.animate_tree(take_panel_tree(&mut frame)?, m)?;
                if hover.and_then(|h| frame.act(h)) == Some(Act::Lock) {
                    fx::shackle(&host, m)?
                }
            }
        }
        if let Some(p) = picked {
            if p == Some(Act::Lock) {
                let done = host.batched(|h| fx::shackle(h, m))?;
                settle(&mut host, &mut input, &done)?;
            }
            break p;
        }
    };
    let done = host.batched(|h| fx::close(h, &mut t, m))?;
    settle(&mut host, &mut input, &done)?;
    drop(focus);
    Ok(result)
}
/// Pump the queue until the compositor reports the batch done (a blocking sleep froze the window and input).
fn settle(host: &mut Host, input: &mut Input, done: &glass_ui::Done) -> Result<()> {
    while !done.finished() {
        while input.poll(host, &[])?.is_some() {}
        Input::wait(host, done.left())?;
    }
    Ok(())
}

/// Keep the fan's springs on the rows on screen: none when its pile emptied, and new
/// row handles (no new entrance) when files came or went under an open fan.
fn sync_fan(
    host: &Host,
    frame: &Frame,
    fan: &mut Option<stacks::Fan>,
    open: Option<usize>,
    height: u32,
    m: Motion,
) -> Result<()> {
    let rows = frame.hits.iter().filter(|h| h.0 >= 1000).count();
    match open {
        None => *fan = None,
        Some(p)
            if fan
                .as_ref()
                .is_some_and(|f| !f.closing() && f.rows() != rows) =>
        {
            let still = Motion { instant: true, ..m };
            *fan = Some(stacks::Fan::open(
                host,
                frame,
                stacks::pile_at(p, height),
                still,
            )?);
        }
        _ => {}
    }
    Ok(())
}
fn stacks_preview(
    ui: &Ui,
    look: Look,
    m: Motion,
    keep: &mut dyn FnMut() -> bool,
    live: bool,
) -> Result<()> {
    use crate::files;
    let a = area();
    let scale = glass_sys::preview::display().percent as f32 / 100.;
    let height = (((a[3] - a[1]) as f32 / scale) as u32).min(760);
    // Live: the owner's Desktop, read and watched on a worker. Otherwise synthetic files.
    let updates =
        live.then(|| stacks::watch((38. * scale).round() as u32, glass_sys::preview::wake()));
    let mut files = if live { vec![] } else { stacks::fixture() };
    // The open pile is remembered by kind: indexes move when files come and go.
    let mut kind: Option<&'static str> = None;
    let mut hover = None;
    let mut note: Option<Instant> = None;
    let mut pending: Option<(std::path::PathBuf, usize, std::sync::mpsc::Receiver<_>)> = None;
    let draw = |files: &[stacks::File], kind: Option<&str>, hover, note: bool| {
        let piles = stacks::group(files, false);
        let open = kind.and_then(|k| piles.iter().position(|p| p.0 == k));
        let f = stacks::render_note(
            ui,
            look,
            files,
            &piles,
            open,
            hover,
            height,
            note.then_some("Couldn't move to Recycle Bin"),
        );
        f.map(|f| (f, open))
    };
    let (mut frame, _) = draw(&files, kind, hover, false)?;
    let mut host = ui.host(Kind::Bar, &frame.tree, 0, false)?;
    drop(take_panel_tree(&mut frame)?);
    let origin = [a[2] - (stacks::WIDTH as f32 * scale).round() as i32, a[1]];
    let install = |host: &mut Host, f: &Frame| -> Result<()> {
        host.regions(&f.hits.iter().map(|h| (h.0, h.1)).collect::<Vec<_>>())?;
        Ok(host.desktop(origin, false)?)
    };
    install(&mut host, &frame)?;
    let open_file = |path: Option<std::path::PathBuf>, reveal: bool| match path {
        Some(p) => drop(files::worker(move || {
            if reveal {
                files::reveal(&p)
            } else {
                files::open(&p)
            }
            .map(|_| true)
        })),
        None => println!("open or reveal (fixture: nothing opened)"),
    };
    let mut input = Input::default();
    let mut fan: Option<stacks::Fan> = None;
    let mut dirty = false;
    while keep() {
        let busy = fan.as_ref().is_some_and(stacks::Fan::closing) || pending.is_some();
        Input::wait(&host, Duration::from_millis(if busy { 20 } else { 100 }))?;
        if let Some(rx) = &updates {
            while let Ok(f) = rx.try_recv() {
                (files, dirty) = (f, true);
            }
        }
        if fan.as_ref().is_some_and(|f| f.folded(m)) {
            (kind, fan, dirty) = (None, None, true);
        }
        if note.is_some_and(|t| t.elapsed() > Duration::from_secs(4)) {
            (note, dirty) = (None, true);
        }
        let done = pending.as_ref().and_then(|p| p.2.try_recv().ok());
        if let Some(r) = done
            && let Some((path, row, _)) = pending.take()
        {
            match r {
                Ok(_) => files.retain(|f| f.path.as_ref() != Some(&path)),
                // The row grows back and a short note says why.
                Err(_) => {
                    fx::unsquash(&host, row, m)?;
                    note = Some(Instant::now());
                }
            }
            dirty = true;
        }
        if dirty {
            dirty = false;
            let (f, open) = draw(&files, kind, hover, note.is_some())?;
            frame = f;
            host.animate_tree(take_panel_tree(&mut frame)?, m)?;
            install(&mut host, &frame)?;
            if open.is_none() {
                kind = None;
            }
            sync_fan(&host, &frame, &mut fan, open, height, m)?;
        }
        let keys = frame.keys();
        while let Some(ev) = input.poll(&mut host, &keys)? {
            let mut start = false;
            match ev {
                Event::Hover(h) => hover = h,
                Event::Activate(id) => match frame.act(id) {
                    Some(Act::Pile(p)) => {
                        let k = stacks::group(&files, false).get(p).map(|p| p.0);
                        if k.is_some() && k == kind {
                            if let Some(f) = &mut fan {
                                if f.closing() {
                                    f.reopen(&host, m)?
                                } else {
                                    f.close(&host, m)?
                                }
                            }
                            continue;
                        }
                        (kind, start) = (k, true);
                    }
                    Some(Act::File(i)) => open_file(files[i].path.clone(), false),
                    Some(Act::More) => println!("show all (fixture: nothing opened)"),
                    _ => {}
                },
                // Right-click a fanned file: a small menu; only "Move to Recycle Bin" squashes it.
                Event::Context(id) => {
                    let Some(Act::File(i)) = frame.act(id) else {
                        continue;
                    };
                    let items = menu::file();
                    let choice = popup(
                        ui,
                        &|h| menu::render(ui, look, &items, menu::DESKTOP_WIDTH, h),
                        Some(corners::cursor()),
                        m,
                        later(),
                    )?;
                    match choice {
                        Some(Act::Open) => open_file(files[i].path.clone(), false),
                        Some(Act::Reveal) => open_file(files[i].path.clone(), true),
                        Some(Act::Recycle) => {
                            fx::squash(&host, id + 1, m)?;
                            if let Some(p) = files[i].path.clone() {
                                // Recycle Bin only, on a worker: a slow or failing move never stalls this screen.
                                let q = p.clone();
                                pending = Some((
                                    p,
                                    id + 1,
                                    files::worker(move || files::recycle(&q).map(|_| true)),
                                ));
                                continue;
                            }
                            let wait = Instant::now() + Duration::from_millis(340);
                            while Instant::now() < wait {
                                Input::wait(&host, Duration::from_millis(20))?;
                                while input.poll(&mut host, &keys)?.is_some() {}
                            }
                            files.remove(i);
                            println!("move to Recycle Bin (fixture: nothing deleted)");
                        }
                        _ => continue,
                    }
                }
                _ => continue,
            }
            let (f, open) = draw(&files, kind, hover, note.is_some())?;
            frame = f;
            host.animate_tree(take_panel_tree(&mut frame)?, m)?;
            install(&mut host, &frame)?;
            if open.is_none() {
                kind = None;
            }
            if start && let Some(p) = open {
                fan = Some(stacks::Fan::open(
                    &host,
                    &frame,
                    stacks::pile_at(p, height),
                    m,
                )?);
            } else {
                sync_fan(&host, &frame, &mut fan, open, height, m)?;
            }
            break;
        }
    }
    Ok(())
}

fn wallpaper_preview(ui: &Ui, m: Motion, end: Instant) -> Result<()> {
    let (w, h) = (480, 300);
    let scene = |dark_on_top: bool| -> Result<glass_ui::Node> {
        let (a, _) = pictures::wallpaper(w, h, !dark_on_top)?;
        let (b, _) = pictures::wallpaper(w, h, dark_on_top)?;
        Ok(glass_ui::Node::leaf(w, h, glass_ui::Paint::Empty)?
            .keyed(1)
            .with_children(vec![(0, 0, a.keyed(10)), (0, 0, b.keyed(11))])?)
    };
    let mut dark = true;
    let mut host = ui.host(Kind::Popup, &scene(dark)?, 0, false)?;
    let focus = host.show_menu()?;
    let mut input = Input::default();
    while Instant::now() < end && !focus.lost() {
        Input::wait(&host, Duration::from_millis(100))?;
        while let Some(ev) = input.poll(&mut host, &[1])? {
            match ev {
                Event::Activate(_) => {
                    fx::crossfade(&host, 11, m)?;
                    let wait = Instant::now() + Duration::from_millis(700);
                    while Instant::now() < wait {
                        Input::wait(&host, Duration::from_millis(30))?;
                    }
                    dark = !dark;
                    host.set_tree(scene(dark)?)?;
                    host.seed(11, 1., 1.)?;
                }
                Event::Close => return Ok(()),
                _ => {}
            }
        }
    }
    Ok(())
}

/// Scripted, click-through, never-focused run of every screen with posted hovers.
/// Prints DWM missed/dropped frame deltas, memory and CPU at rest. No owner window is touched.
fn motion_check(ui: &Ui, look: Look, m: Motion) -> Result<()> {
    use glass_ui::diagnostics::{self as dx, Gesture};
    let pump =
        |host: &mut Host, input: &mut Input, keys: &[usize], ms: u64| -> Result<Vec<Event>> {
            let end = Instant::now() + Duration::from_millis(ms);
            let mut out = vec![];
            while Instant::now() < end {
                Input::wait(host, Duration::from_millis(8))?;
                while let Some(e) = input.poll(host, keys)? {
                    out.push(e)
                }
            }
            Ok(out)
        };
    let specs = Specs::fixture();
    let desk = menu::desktop(true, true);
    let logo = menu::logo(&specs);
    type Render<'a> = Box<dyn Fn(Option<usize>) -> Result<Frame> + 'a>;
    let screens: [(&str, Render); 4] = [
        (
            "menu",
            Box::new(|h| menu::render(ui, look, &desk, menu::DESKTOP_WIDTH, h)),
        ),
        (
            "logo",
            Box::new(|h| menu::render(ui, look, &logo, menu::LOGO_WIDTH, h)),
        ),
        ("about", Box::new(|h| sheets::about(ui, look, &specs, h))),
        ("whatsnew", Box::new(|h| sheets::whats_new(ui, look, h))),
    ];
    let first = dx::presentation_counts()?;
    let cpu0 = glass_core::sample()?.cpu;
    let mut hz = 0;
    for (name, render) in &screens {
        let mut frame = render(None)?;
        let mut host = ui.host(Kind::Popup, &frame.tree, 100, true)?;
        let scale = host.scale();
        let a = area();
        let plate = plate_px(&frame, scale);
        let (origin, _) = menu::place(
            [(a[0] + a[2] - plate[0]) / 2, (a[1] + a[3] - plate[1]) / 2],
            plate,
            (MARGIN as f32 * scale) as i32,
            a,
        );
        host.place(origin, 0., 0)?;
        fx::prepare(
            &host,
            if matches!(*name, "menu" | "logo") {
                fx::MENU
            } else {
                fx::SHEET
            },
        )?;
        host.show_inactive()?;
        hz = dx::display_mode(&host)?.hz;
        let before = dx::presentation_counts()?;
        let mut t = fx::open(&host, [0.5, 0.5], m)?;
        let keys = frame.keys();
        let mut input = Input::default();
        pump(&mut host, &mut input, &keys, 400)?;
        let (mut hover, mut changed) = (None, 0);
        for h in frame.hits.clone() {
            let [x, y, w, hh] = h.1;
            let px = |v: u32| (v as f32 * scale).round() as u32;
            dx::post_fixture(&host, Gesture::Hover, px(x + w / 2), px(y + hh / 2))?;
            for e in pump(&mut host, &mut input, &keys, 110)? {
                if let Event::Hover(next) = e
                    && next != hover
                {
                    hover = next;
                    changed += 1;
                    frame = render(hover)?;
                    host.animate_tree(frame.tree.clone(), m)?;
                    if hover.and_then(|k| frame.act(k)) == Some(Act::Lock) {
                        fx::shackle(&host, m)?
                    }
                }
            }
        }
        // Hold Restart: the ring fills for 0.6 s; then a cancelled hold on Log Out.
        for (act, ms) in [(Act::Restart, menu::HOLD_MS + 60), (Act::LogOut, 250)] {
            if let Some(k) = frame.hits.iter().find(|h| h.2 == act).map(|h| h.0) {
                let ring = fx::hold_ring(&host, k + 4, true)?;
                pump(&mut host, &mut input, &keys, ms)?;
                drop(ring);
            }
        }
        pump(&mut host, &mut input, &keys, 300)?;
        fx::close(&host, &mut t, m)?;
        pump(&mut host, &mut input, &keys, fx::CLOSE_MS + 60)?;
        let after = dx::presentation_counts()?;
        println!(
            "{name}: targets={} hover_changes={changed} missed={} dropped={}",
            frame.hits.len(),
            after.0 - before.0,
            after.1 - before.1
        );
    }
    // Stacks: open the first pile (fan arrival), hover two rows, squash one.
    let files = stacks::fixture();
    let piles = stacks::group(&files, false);
    let mut frame = stacks::render(ui, look, &files, &piles, None, None, 620)?;
    let mut host = ui.host(Kind::Bar, &frame.tree, 100, true)?;
    let a = area();
    host.place(
        [a[2] - (stacks::WIDTH as f32 * host.scale()) as i32, a[1]],
        0.,
        0,
    )?;
    host.show_inactive()?;
    let mut input = Input::default();
    pump(&mut host, &mut input, &[], 300)?;
    let before = dx::presentation_counts()?;
    frame = stacks::render(ui, look, &files, &piles, Some(0), None, 620)?;
    host.animate_tree(frame.tree.clone(), m)?;
    let mut fan = stacks::Fan::open(&host, &frame, stacks::pile_at(0, 620), m)?;
    let rows: Vec<_> = frame.hits.iter().filter(|h| h.0 >= 1000).cloned().collect();
    pump(&mut host, &mut input, &[], 700)?;
    for hover in [rows[1].0, rows[2].0] {
        frame = stacks::render(ui, look, &files, &piles, Some(0), Some(hover), 620)?;
        host.animate_tree(frame.tree.clone(), m)?;
        pump(&mut host, &mut input, &[], 150)?;
    }
    fx::squash(&host, rows[3].0 + 1, m)?;
    pump(&mut host, &mut input, &[], 500)?;
    // Close, turn around halfway (interrupt), close again and land.
    fan.close(&host, m)?;
    pump(&mut host, &mut input, &[], 150)?;
    fan.reopen(&host, m)?;
    pump(&mut host, &mut input, &[], 250)?;
    fan.close(&host, m)?;
    while !fan.folded(m) {
        pump(&mut host, &mut input, &[], 20)?;
    }
    frame = stacks::render(ui, look, &files, &piles, None, None, 620)?;
    host.animate_tree(frame.tree.clone(), m)?;
    pump(&mut host, &mut input, &[], 300)?;
    let after = dx::presentation_counts()?;
    println!(
        "stacks: missed={} dropped={}",
        after.0 - before.0,
        after.1 - before.1
    );
    // At rest with the stacks shown: CPU and memory.
    let rest = glass_core::sample()?;
    pump(&mut host, &mut input, &[], 3000)?;
    let idle = glass_core::sample()?;
    let last = dx::presentation_counts()?;
    println!(
        "hz={hz} total_missed={} total_dropped={} private_ws_mb={:.1} commit_mb={:.1} cpu_rest_pct={:.2} cpu_run_ms={}",
        last.0 - first.0,
        last.1 - first.1,
        idle.private_working_set as f64 / 1048576.,
        idle.private_commit as f64 / 1048576.,
        (idle.cpu - rest.cpu).as_secs_f64() / 3. * 100.
            / std::thread::available_parallelism().map_or(1., |n| n.get() as f64),
        (rest.cpu - cpu0).as_millis()
    );
    Ok(())
}

pub fn run(args: &[String]) -> Result<()> {
    // --live lets the menus act on the owner's real Desktop; everything else is inert.
    let live = args.iter().any(|a| a == "--live");
    let args: Vec<&String> = args.iter().filter(|a| *a != "--live").collect();
    let arg = |i: usize| args.get(i).map(|s| s.as_str());
    match arg(0) {
        Some("--pictures") => {
            let n = pictures::run(std::path::Path::new(arg(1).unwrap_or("pictures")))?;
            println!("pictures: {n}");
            return Ok(());
        }
        Some("--glyphs") => return pictures::glyphs(std::path::Path::new(arg(1).unwrap_or("."))),
        Some("--show" | "--corners" | "--motion-check" | "--hook") => {}
        _ => {
            return Err("usage: --desktop-preview --pictures [dir] | --show menu|logo|about|whatsnew|stacks|wallpaper | --corners | --hook | --motion-check  [--live]".into());
        }
    }
    if glass_sys::desktop::Fullscreen::default().active(&[])? {
        return Err("a fullscreen app or game is in front".into());
    }
    let end = Instant::now() + LIMIT;
    // Laptop facts and update state: read once now on a worker, refreshed every minute.
    let specs = Specs::live();
    let ui = Ui::new()?;
    let mut s = settings()?;
    let tone = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
    let look = Look::new(|k| s.get(k), tone);
    let battery = glass_sys::status::power().is_ok_and(|p| p.ac == Some(false));
    let m = Motion::resolve(
        Preset::Snappy,
        "menus",
        |k| s.get(k),
        glass_ui::windows_motion()?,
        battery,
        false,
    );
    if arg(0) == Some("--motion-check") {
        return motion_check(&ui, look, m);
    }
    if arg(0) == Some("--corners") {
        // Report-only: preview leaves V1's real corners and wallpaper click in charge.
        let mut w = corners::Watch::default();
        let start = Instant::now();
        while Instant::now() < end {
            let now = start.elapsed().as_millis() as u64;
            let (fired, wait) = w.poll(now, false, |_| true, true);
            match fired {
                Some(corners::Fired::Corner(c)) => println!("{}: would run (preview)", c.key()),
                Some(corners::Fired::Wallpaper) => {
                    println!("wallpaper click: would show desktop (preview)")
                }
                None => {}
            }
            std::thread::sleep(Duration::from_millis(wait));
        }
        return Ok(());
    }
    let desktop_menu = |at: [i32; 2]| -> Result<Option<Act>> {
        // SAFETY: read-only clipboard format query.
        let paste =
            unsafe { windows::Win32::System::DataExchange::IsClipboardFormatAvailable(15) }.is_ok();
        let items = menu::desktop(paste, stacks_on(s.get("desktop_stacks")));
        popup(
            &ui,
            &|h| menu::render(&ui, look, &items, menu::DESKTOP_WIDTH, h),
            Some(at),
            m,
            end,
        )
    };
    if arg(0) == Some("--hook") {
        use crate::hook;
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        // Production only: in preview V1's own hook owns the desktop right-click.
        let on = s.get("desktop_menu") != Some("0");
        if !hook::wanted(on, live, false, false) {
            println!("desktop right-click hook: off (preview)");
            return Ok(());
        }
        static WANT: AtomicBool = AtomicBool::new(false);
        static RUN: AtomicBool = AtomicBool::new(true);
        let points = hook::start(&WANT, &RUN);
        let mut fs = glass_sys::desktop::Fullscreen::default();
        let mut jobs = vec![];
        while Instant::now() < end {
            // Once a second, like V1: no hook at all while a game or full-screen app is in front.
            // shortcut: games are caught by the full-screen check only; feed GameHold in at integration.
            WANT.store(hook::wanted(on, live, fs.active(&[])?, false), Relaxed);
            // Every click the hook kept is acted on: it always opens the menu.
            if let Ok(p) = points.recv_timeout(Duration::from_secs(1))
                && let Some(a) = desktop_menu([p.x, p.y])?
            {
                jobs.push((a, crate::files::perform(a, live)));
            }
            jobs.retain(|(a, rx)| match rx.try_recv() {
                Ok(r) => report(*a, Ok(r)),
                Err(std::sync::mpsc::TryRecvError::Empty) => true,
                Err(e) => report(*a, Err(e)),
            });
        }
        RUN.store(false, Relaxed);
        return Ok(());
    }
    let mut act = match arg(1).unwrap_or("menu") {
        "menu" => desktop_menu(corners::cursor())?,
        "logo" => {
            let a = area();
            popup(
                &ui,
                &|h| {
                    let spec = specs.lock().map(|s| s.clone()).unwrap_or_default();
                    menu::render(&ui, look, &menu::logo(&spec), menu::LOGO_WIDTH, h)
                },
                Some([a[0] + 8, a[1] + 6]),
                m,
                end,
            )?
        }
        "about" => Some(Act::About),
        "whatsnew" => Some(Act::WhatsNew),
        "stacks" => return stacks_preview(&ui, look, m, &mut || Instant::now() < end, live),
        "wallpaper" => return wallpaper_preview(&ui, m, end),
        other => return Err(format!("unknown screen {other}").into()),
    };
    // Follow-on sheets open from the menus; everything else is only named.
    while let Some(a) = act.take() {
        act = match a {
            Act::About => popup(
                &ui,
                &|h| {
                    let spec = specs.lock().map(|s| s.clone()).unwrap_or_default();
                    sheets::about(&ui, look, &spec, h)
                },
                None,
                m,
                end,
            )?,
            Act::WhatsNew => popup(&ui, &|h| sheets::whats_new(&ui, look, h), None, m, end)?,
            Act::Stacks => {
                let on = !stacks_on(s.get("desktop_stacks"));
                s.set("desktop_stacks", if on { "1" } else { "0" })?;
                println!("stacks {}", if on { "on" } else { "off" });
                None
            }
            Act::Close => None,
            other => {
                // The menu is closed: wait for the worker (bounded) so the run can end cleanly.
                let rx = crate::files::perform(other, live);
                let left = end.saturating_duration_since(Instant::now());
                report(
                    other,
                    rx.recv_timeout(left)
                        .map_err(|_| std::sync::mpsc::TryRecvError::Empty),
                );
                None
            }
        }
    }
    Ok(())
}

/// Stacks start off, as V1's Stacks widget did until added; "Use Stacks" turns them on.
fn stacks_on(v: Option<&str>) -> bool {
    v == Some("1")
}
/// A popup's deadline in production: closes only by the user (or after an hour left open).
fn later() -> Instant {
    Instant::now() + Duration::from_secs(3600)
}
/// The shared V2 settings, re-read when the Settings folder changes.
struct Live {
    retry: Instant,
    s: glass_core::Settings,
    dirty: std::sync::Arc<std::sync::atomic::AtomicBool>,
    _watch: Option<glass_sys::preview::Changes>,
}
impl Live {
    fn new() -> Result<Self> {
        use std::sync::{Arc, atomic::AtomicBool};
        let dirty = Arc::new(AtomicBool::new(false));
        let flag = dirty.clone();
        let _watch = glass_core::settings_dir().and_then(|d| {
            glass_sys::preview::Changes::new(&d, move || {
                flag.store(true, std::sync::atomic::Ordering::Release)
            })
            .ok()
        });
        Ok(Self {
            retry: Instant::now() + Duration::from_secs(2),
            s: glass_core::shared()?,
            dirty,
            _watch,
        })
    }
    fn get(&mut self) -> &mut glass_core::Settings {
        if self.dirty.swap(false, std::sync::atomic::Ordering::AcqRel)
            || Instant::now() >= self.retry
        {
            self.retry =
                Instant::now() + Duration::from_secs(if self._watch.is_none() { 2 } else { 60 });
            if let Ok(s) = glass_core::shared() {
                self.s = s;
            } else {
                self.retry = Instant::now() + Duration::from_secs(1);
            }
        }
        &mut self.s
    }
}
/// What a hot corner runs (Settings > Hot Corners), in production.
fn corner_act(act: &str) {
    match act {
        "desktop" => corners::toggle_desktop(),
        "mission" | "apps" => drop(glass_sys::preview::trigger_live(act)),
        "nc" => drop(glass_sys::preview::ask("center")),
        "lock" => drop(crate::files::perform(Act::Lock, true)),
        "screenoff" => corners::screen_off(),
        _ => {}
    }
}
/// A desktop-menu choice, in production. Glass's own windows open through the shell's routes.
fn menu_act(a: Act, live: &mut Live) {
    let open = |name| drop(glass_sys::preview::launch_surface(name));
    match a {
        Act::Stacks => {
            let s = live.get();
            let on = !stacks_on(s.get("desktop_stacks"));
            let _ = s.set("desktop_stacks", if on { "1" } else { "0" });
        }
        Act::Settings | Act::Glass => open("settings"),
        Act::About => open("about"),
        Act::ForceQuit => open("force-quit"),
        Act::Widgets => drop(glass_sys::preview::ask("widgets")),
        Act::Wallpaper => drop(crate::files::worker(|| {
            crate::files::launch("ms-settings:personalization-background").map(|_| true)
        })),
        Act::Close => {}
        other => drop(crate::files::perform(other, true)),
    }
}
// `GlassV2.exe --shell`'s desktop parts (V1 DesktopMenu, DesktopStacks, HotCorners, ShowDesktop),
// each a shell part of its own (restarted on its own), until `stopped`. All of them stand aside
// while a game holds the screen.
/// Hot corners and the wallpaper click.
/// Also Settings > Appearance (Light / Dark / Auto, once a second) and What's New after an update.
pub fn shell_corners(stopped: &dyn Fn() -> bool) -> Result<()> {
    let mut live = Live::new()?;
    let mut w = corners::Watch::default();
    let start = Instant::now();
    let (mut game, mut checked) = (false, start);
    let mut theme = crate::appearance::Appearance::default();
    let mut velvet = crate::velvet::Controller::default();
    whats_new_later(live.get());
    while !stopped() {
        // The full-screen test once a second, not on every 30-80 ms corner poll.
        if checked.elapsed() >= Duration::from_secs(1) {
            (game, checked) = (glass_sys::desktop::game_holds_screen(), Instant::now());
            let power = glass_sys::status::power().ok();
            let plugged = power.as_ref().is_none_or(|p| p.ac != Some(false));
            let sync = velvet.tick(live.get(), power.as_ref(), game);
            theme.tick(live.get(), plugged, game, sync);
        }
        let s = live.get();
        let wallpaper = s.get("wallpaper_click") != Some("0");
        let acts = [
            corners::Corner::TopLeft,
            corners::Corner::TopRight,
            corners::Corner::BottomLeft,
            corners::Corner::BottomRight,
        ]
        .map(|c| corners::action(c, |k| s.get(k), false));
        let index = |c: corners::Corner| c as usize;
        let (fired, wait) = w.poll(
            start.elapsed().as_millis() as u64,
            game,
            |c| acts[index(c)] != "off",
            wallpaper,
        );
        match fired {
            Some(corners::Fired::Corner(c)) => corner_act(acts[index(c)]),
            Some(corners::Fired::Wallpaper) => corners::toggle_desktop(),
            None => {}
        }
        std::thread::sleep(Duration::from_millis(wait));
    }
    Ok(())
}
#[derive(Debug, PartialEq)]
enum News {
    Show,
    /// A new install, or the card is off: nothing old to tell later (V1 WhatsNew.Decide).
    Record,
    Seen,
}
/// `seen`: the build stamp last shown (V1 left "b34" there: moving to V2 shows it once).
fn news(seen: Option<&str>, on: bool, build: &str) -> News {
    match seen {
        Some(s) if s == build => News::Seen,
        Some(_) if on => News::Show,
        _ => News::Record,
    }
}
/// Settings > General "What's New after updates": the first shell start of a new build shows the
/// card once, at a calm moment (no game or full screen, 2 s without input), on its own thread.
fn whats_new_later(s: &mut glass_core::Settings) {
    let build = std::env::current_exe()
        .and_then(|e| e.metadata()?.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs().to_string());
    let Some(build) = build else { return };
    let on = !matches!(s.get("whats_new"), Some("0" | "false" | "off"));
    match news(s.get("whats_new_seen"), on, &build) {
        News::Seen => return,
        News::Record => {
            let _ = s.set("whats_new_seen", &build);
            return;
        }
        News::Show => {}
    }
    std::thread::spawn(move || drop(show_news(&build)));
}
fn show_news(build: &str) -> Result<()> {
    std::thread::sleep(Duration::from_secs(8));
    loop {
        // SAFETY: reads the system tick count; no arguments.
        let tick = unsafe { windows::Win32::System::SystemInformation::GetTickCount() };
        let idle = glass_ui::diagnostics::last_input().is_ok_and(|t| tick.wrapping_sub(t) >= 2000);
        let busy = glass_sys::desktop::game_holds_screen()
            || glass_sys::desktop::Fullscreen::default()
                .active(&[])
                .unwrap_or(true);
        if idle && !busy {
            break;
        }
        std::thread::sleep(Duration::from_secs(4));
    }
    // Marked before it shows: a shell restart meanwhile never shows it twice.
    let mut s = glass_core::shared()?;
    s.set("whats_new_seen", build)?;
    let ui = Ui::new()?;
    let tone = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
    let look = Look::new(|k| s.get(k), tone);
    let m = Motion::resolve(
        Preset::Snappy,
        "menus",
        |k| s.get(k),
        glass_ui::windows_motion()?,
        glass_sys::status::power().is_ok_and(|p| p.ac == Some(false)),
        false,
    );
    let news = |h| sheets::whats_new(&ui, look, h);
    sheet(&ui, &news, None, m, later(), false)?;
    Ok(())
}
#[test]
fn whats_new_once_per_build() {
    assert_eq!(news(Some("b34"), true, "1797000000"), News::Show);
    assert_eq!(news(Some("1796000000"), true, "1797000000"), News::Show);
    assert_eq!(news(Some("1797000000"), true, "1797000000"), News::Seen);
    assert_eq!(news(None, true, "1797000000"), News::Record);
    assert_eq!(news(Some("b34"), false, "1797000000"), News::Record);
}
/// The desktop right-click menu (a low-level mouse hook, off in games and full screen).
pub fn shell_menu(stopped: &dyn Fn() -> bool) -> Result<()> {
    use crate::hook;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    static WANT: AtomicBool = AtomicBool::new(false);
    static RUN: AtomicBool = AtomicBool::new(true);
    struct Off;
    impl Drop for Off {
        // Also on an error or panic: the hook thread removes the hook and ends.
        fn drop(&mut self) {
            WANT.store(false, Relaxed);
            RUN.store(false, Relaxed);
        }
    }
    let ui = Ui::new()?;
    let mut live = Live::new()?;
    RUN.store(true, Relaxed);
    let _off = Off;
    let points = hook::start(&WANT, &RUN);
    let mut fs = glass_sys::desktop::Fullscreen::default();
    while !stopped() {
        let on = live.get().get("desktop_menu") != Some("0");
        // Once a second, like V1: no hook at all while a game or full-screen app is in front.
        let full = fs.active(&[]).unwrap_or(true);
        WANT.store(
            hook::wanted(on, true, full, glass_sys::desktop::game_holds_screen()),
            Relaxed,
        );
        let Ok(p) = points.recv_timeout(Duration::from_secs(1)) else {
            continue;
        };
        let s = live.get();
        // SAFETY: read-only clipboard format query.
        let paste =
            unsafe { windows::Win32::System::DataExchange::IsClipboardFormatAvailable(15) }.is_ok();
        let items = menu::desktop(paste, stacks_on(s.get("desktop_stacks")));
        let tone = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
        let look = Look::new(|k| s.get(k), tone);
        let battery = glass_sys::status::power().is_ok_and(|p| p.ac == Some(false));
        let m = Motion::resolve(
            Preset::Snappy,
            "menus",
            |k| s.get(k),
            glass_ui::windows_motion()?,
            battery,
            false,
        );
        let render = |h| menu::render(&ui, look, &items, menu::DESKTOP_WIDTH, h);
        if let Some(a) = popup(&ui, &render, Some([p.x, p.y]), m, later())? {
            menu_act(a, &mut live);
        }
    }
    Ok(())
}
/// Desktop stacks, while "Use Stacks" is on.
pub fn shell_stacks(stopped: &dyn Fn() -> bool) -> Result<()> {
    let mut live = Live::new()?;
    let wanted = |live: &mut Live| {
        stacks_on(live.get().get("desktop_stacks"))
            && !glass_sys::desktop::game_holds_screen()
            && !stopped()
    };
    while !stopped() {
        if !wanted(&mut live) {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        // The stacks window lives only while wanted; checked every pass of its loop.
        let ui = Ui::new()?;
        let s = live.get();
        let tone = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
        let look = Look::new(|k| s.get(k), tone);
        let m = Motion::resolve(
            Preset::Snappy,
            "menus",
            |k| s.get(k),
            glass_ui::windows_motion()?,
            glass_sys::status::power().is_ok_and(|p| p.ac == Some(false)),
            false,
        );
        let mut checked = Instant::now();
        let mut on = true;
        stacks_preview(
            &ui,
            look,
            m,
            &mut || {
                // shortcut: polled once a second inside the stacks loop, not pushed.
                if checked.elapsed() >= Duration::from_secs(1) {
                    on = wanted(&mut live);
                    checked = Instant::now();
                }
                on
            },
            true,
        )?;
    }
    Ok(())
}
/// `GlassV2.exe --about`: About This Laptop (logo and desktop menus) and What's New, until closed.
pub fn about_window() -> Result<()> {
    // Overlap hardware reads with UI setup. The popup only redraws on
    // input, so never open it with an empty snapshot.
    let pending = Specs::spawn();
    let ui = Ui::new()?;
    let mut live = Live::new()?;
    let s = live.get();
    let tone = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
    let look = Look::new(|k| s.get(k), tone);
    let m = Motion::resolve(
        Preset::Snappy,
        "menus",
        |k| s.get(k),
        glass_ui::windows_motion()?,
        glass_sys::status::power().is_ok_and(|p| p.ac == Some(false)),
        false,
    );
    let spec = pending.recv()?;
    let mut act = Some(Act::About);
    while let Some(a) = act.take() {
        act = match a {
            Act::About => popup(
                &ui,
                &|h| sheets::about(&ui, look, &spec, h),
                None,
                m,
                later(),
            )?,
            Act::WhatsNew => popup(&ui, &|h| sheets::whats_new(&ui, look, h), None, m, later())?,
            other => {
                menu_act(other, &mut live);
                None
            }
        }
    }
    Ok(())
}
