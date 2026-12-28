//! `GlassV2.exe --desktop-preview`: hidden pictures and short on-screen previews for Part D.
//! Preview runs never act: every command is only named on stdout.
use crate::{
    Act, Frame, Look, MARGIN, Result, about::Specs, corners, fx, laptop::Laptop, menu, pictures,
    sheets, stacks,
};
use g14_model::lid::Lid;
use glass_sys::rest;
use glass_ui::{Event, Host, Input, Kind, Motion, Preset, Ui};
use std::cell::RefCell;
use std::time::{Duration, Instant};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F4, VK_RETURN, VK_SPACE};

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
                | "hold_to_shut_down"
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
/// Menus, sheets and stacks are live glass; called before a thread's first window.
fn live_glass() {
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
}
/// One glass popup: springs open from `at` (or centred), hover, activate, Esc/click-away.
fn popup(
    ui: &Ui,
    look: Look,
    render: &dyn Fn(Look, Option<usize>) -> Result<Frame>,
    at: Option<[i32; 2]>,
    m: Motion,
    end: Instant,
) -> Result<Option<Act>> {
    sheet(ui, look, render, at, m, end, true, None, false, &|_| {})
}
/// The File tools menu of one stack file, where its own menu stood; a heading opens one more.
fn file_tools(
    ui: &Ui,
    look: Look,
    path: std::path::PathBuf,
    at: [i32; 2],
    m: Motion,
    end: impl Fn() -> Instant,
) -> Result<()> {
    use glass_sys::file_tools::{self, Pick};
    let files = vec![path];
    let offered = file_tools::actions(&files);
    let mut open = None;
    loop {
        let rows = file_tools::menu(&offered, open);
        if rows.is_empty() {
            return Ok(());
        }
        let items = menu::tools(&rows);
        let draw = |look, h| menu::render(ui, look, &items, menu::DESKTOP_WIDTH, h);
        let Some(Act::Tool(i)) = popup(ui, look, &draw, Some(at), m, end())? else {
            return Ok(());
        };
        match rows.get(i) {
            Some(Pick::Group(name)) => open = Some(*name),
            Some(Pick::Tool(tool)) => {
                file_tools::choose(*tool, files);
                return Ok(());
            }
            None => return Ok(()),
        }
    }
}
/// About This Laptop, with the 3D model when this is the laptop it is drawn after.
fn about_sheet(
    ui: &Ui,
    look: Look,
    spec: &dyn Fn() -> Specs,
    turn: Motion,
    m: Motion,
    end: Instant,
) -> Result<Option<Act>> {
    let laptop = spec().g14.then(|| {
        let mut l = Laptop::new(1., sheets::accent(), turn.instant || turn.fade);
        l.lead /= m.speed;
        l.watch();
        RefCell::new(l)
    });
    let render = |look, hover| {
        let l = laptop.as_ref().map(RefCell::borrow);
        sheets::about(ui, look, &spec(), hover, l.as_deref())
    };
    sheet(
        ui,
        look,
        &render,
        None,
        m,
        end,
        true,
        laptop.as_ref(),
        false,
        &|_| {},
    )
}
/// One frame of the laptop: only its own picture is drawn again. False when nothing moved.
fn turn(host: &mut Host, l: &mut Laptop, dt: f32) -> Result<bool> {
    l.look();
    let turned = l.step(dt);
    // (when the big picture takes over or leaves, the sheet's new layout brings the frame)
    if turned && host.layer(sheets::shown(l)).is_ok() {
        host.replace(sheets::shown(l), sheets::picture(l, None)?)?;
    }
    Ok(turned)
}
#[test]
fn the_lid_opens_in_frames_and_a_card_lights_its_part() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (look, specs) = (Look::new(|_| None, 0x101014), Specs::fixture());
    let mut l = Laptop::new(1., sheets::accent(), false);
    let render = |l: &Laptop, hover| sheets::about(&ui, look, &specs, hover, Some(l));
    let mut host = ui.host(Kind::Popup, &render(&l, None)?.tree, 100, false)?;
    l.rescale(host.scale());
    let m = Motion::resolve(Preset::Snappy, "menus", |_| None, true, false, false);
    let place = render(&l, None)?.tree.rect_of(sheets::LAPTOP);
    let [x, y, w, h] = place.ok_or("picture")?.map(|v| v as usize);
    let mut o = glass_ui::diagnostics::Observer::proof(&host)?;
    let mut seen: Vec<Vec<u8>> = vec![];
    let mut watch = |seen: &mut Vec<Vec<u8>>| -> Result<()> {
        Input::pump(&mut [])?;
        glass_ui::flush_frame()?;
        o.inspect_fixture(None, |wide, _, px| {
            let row = |r: usize| &px[(r * wide as usize + x) * 4..][..w * 4];
            let now = (y..y + h).flat_map(row).copied().collect::<Vec<_>>();
            if seen.last() != Some(&now) {
                seen.push(now);
            }
        })?;
        Ok(())
    };
    while turn(&mut host, &mut l, 1. / 60.)? {
        watch(&mut seen)?;
    }
    assert!(seen.len() > 15, "{} pictures", seen.len());
    // The last picture may still be on its way, then nothing more is drawn.
    for _ in 0..30 {
        watch(&mut seen)?;
    }
    let open = seen.len();
    for _ in 0..30 {
        assert!(!turn(&mut host, &mut l, 1. / 60.)?);
        watch(&mut seen)?;
    }
    assert_eq!(seen.len(), open, "still at rest");
    host.animate_tree(render(&l, Some(120))?.tree, m)?;
    for _ in 0..40 {
        watch(&mut seen)?;
    }
    assert!(seen.len() > open + 2, "the light fades in");
    Ok(())
}
/// Apart and together again as `sheet` runs it, on a hidden window: a picture for every frame, no empty one where
/// the two pictures change places, and nothing at rest.
#[test]
fn look_inside_in_frames() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (look, specs) = (Look::new(|_| None, 0x101014), Specs::fixture());
    let mut l = Laptop::new(1., sheets::accent(), true);
    let render = |l: &Laptop| -> Result<glass_ui::Node> {
        Ok(sheets::about(&ui, look, &specs, None, Some(l))?.tree)
    };
    let mut host = ui.host(Kind::Popup, &render(&l)?, 100, false)?;
    l.rescale(host.scale());
    host.set_tree(render(&l)?)?;
    let m = Motion::resolve(Preset::Snappy, "menus", |_| None, true, false, false);
    let mut o = glass_ui::diagnostics::Observer::proof(&host)?;
    // The lid's screen stands about here from the first frame to the last.
    let [x, y] = sheets::CORNER;
    let (w, h) = (400, 184u32);
    let mut seen: Vec<Vec<u8>> = vec![];
    let mut dark = 0;
    // Every frame as a picture, to look at.
    let proof = std::env::var_os("GLASS_V6_PROOF").map(std::path::PathBuf::from);
    let mut shot = 0;
    let mut watch = |seen: &mut Vec<Vec<u8>>| -> Result<()> {
        Input::pump(&mut [])?;
        glass_ui::flush_frame()?;
        shot += 1;
        let file = proof.as_ref().map(|d| d.join(format!("way-{shot:03}.png")));
        o.inspect_fixture(file.as_deref(), |wide, _, px| {
            let row = |r: u32| &px[((r * wide + x) * 4) as usize..][..w * 4];
            let now = (y..y + h).flat_map(row).copied().collect::<Vec<_>>();
            if seen.last() != Some(&now) {
                // The display's blue is the only strong blue here.
                let blue = |p: &&[u8; 4]| p[0] > 90 && p[0] > p[2].saturating_add(40);
                let blue = now.as_chunks::<4>().0.iter().filter(blue).count();
                dark += usize::from(blue < 500);
                seen.push(now);
            }
        })?;
        Ok(())
    };
    for _ in 0..30 {
        watch(&mut seen)?;
    }
    let mut scene = l.scene();
    let mut run = |l: &mut Laptop, seen: &mut Vec<Vec<u8>>, steps: usize| -> Result<Vec<f32>> {
        let mut cost = vec![];
        for _ in 0..steps {
            let start = Instant::now();
            let turned = turn(&mut host, l, 1. / 60.)?;
            if l.scene() != scene {
                scene = l.scene();
                host.animate_tree(render(l)?, m)?;
            }
            if turned {
                cost.push(start.elapsed().as_secs_f32() * 1000.);
            }
            watch(seen)?;
        }
        Ok(cost)
    };
    let mut l = Laptop::new(l.scale(), sheets::accent(), false);
    while l.step(1.) {}
    for apart in [true, false] {
        let from = seen.len();
        l.toggle();
        let mut cost = run(&mut l, &mut seen, 160)?;
        cost.sort_by(f32::total_cmp);
        let middle = cost[cost.len() / 2];
        println!("apart {apart}: {} frames, {middle:.1} ms", cost.len());
        assert!(l.at_rest() && l.big() == apart);
        assert!(seen.len() > from + 20, "{} pictures", seen.len() - from);
        let rest = seen.len();
        assert!(run(&mut l, &mut seen, 30)?.is_empty());
        assert_eq!(seen.len(), rest, "still at rest");
    }
    assert_eq!(dark, 0, "the laptop never goes missing");
    Ok(())
}
/// What this event tells the laptop about the pointer or the keyboard (`at`: DIP on the sheet).
fn pointed(l: &mut Laptop, ev: Event, at: [f32; 2]) {
    match ev {
        // Also a drag and its end, which say no `Move`: it looks where the pointer is now.
        Event::Hover(Some(id)) | Event::Move(id) | Event::Drag(id, ..) | Event::Release(id)
            if sheets::on_laptop(id) =>
        {
            let [left, top] = sheets::CORNER.map(|v| v as f32);
            l.point(Some([at[0] - left, at[1] - top]));
        }
        Event::Hover(_) => l.point(None),
        Event::Focus(id) => {
            let spot = sheets::piece(id, l);
            l.focus(spot);
        }
        _ => {}
    }
}
#[test]
fn a_drag_ends_looking_where_the_pointer_is() {
    let mut l = Laptop::new(1., sheets::accent(), true);
    l.toggle();
    while l.step(1. / 120.) {}
    let (spot, _) = l.boxes()[0];
    let [left, top] = sheets::CORNER.map(|v| v as f32);
    let [x, y] = l.anchor(spot);
    let at = [left + x, top + y];
    // (the key of the picture apart)
    let id = 302;
    pointed(&mut l, Event::Move(id), at);
    assert!(l.over().is_some(), "a layer under its own anchor");
    // Pressed there, dragged off the laptop and let go.
    pointed(&mut l, Event::Drag(id, 150, 0), [left - 500., top]);
    assert!(l.over().is_none());
    pointed(&mut l, Event::Release(id), [left - 500., top]);
    assert!(l.over().is_none());
    pointed(&mut l, Event::Drag(id, 0, 0), at);
    assert!(l.over().is_some());
}
/// The little laptop beside a held Shut Down: this laptop only, with moving animations (not on
/// Reduce motion, simple battery animations or in a game: there the ring alone counts the hold).
fn lid_wanted(set: Option<&str>, g14: bool, m: Motion) -> bool {
    g14 && m.live && !matches!(set, Some("0" | "false" | "off"))
}
/// One pass of it: it comes with the hold, springs open when the hold ends and then goes.
/// True when it came or went, so the menu needs a new layout. It only draws: `Hold` acts.
fn lid_pass(host: &mut Host, lid: &mut Option<Lid>, held: bool, now: u64) -> Result<bool> {
    let had = lid.is_some();
    match lid {
        _ if held => lid.get_or_insert_default().press(now),
        Some(l) => l.cancel(now),
        None => {}
    }
    if lid.as_ref().is_some_and(|l| !l.moving(now)) {
        *lid = None;
    }
    if let Some(l) = lid
        && had
    {
        host.replace(menu::LID, menu::lid_picture(l, now, host.scale())?)?;
    }
    Ok(had != lid.is_some())
}
#[test]
fn the_little_lid_needs_its_laptop_its_switch_and_motion() {
    let m = |battery, game| {
        let still = |k: &str| (k == "reduce_motion").then_some("0");
        Motion::resolve(Preset::Snappy, "menus", still, true, battery, game)
    };
    assert!(lid_wanted(None, true, m(false, false)), "on by default");
    assert!(!lid_wanted(Some("0"), true, m(false, false)));
    assert!(!lid_wanted(None, false, m(false, false)), "another laptop");
    assert!(!lid_wanted(None, true, m(true, false)), "on battery");
    assert!(!lid_wanted(None, true, m(false, true)), "in a game");
    let calm = Motion::resolve(
        Preset::Snappy,
        "menus",
        |k| (k == "reduce_motion").then_some("1"),
        true,
        false,
        false,
    );
    assert!(!lid_wanted(None, true, calm), "Reduce motion");
}
/// Hold, let go, hold to the end, as `sheet` runs it, on a hidden window: nothing acts here.
#[test]
fn holding_shut_down_closes_a_lid_and_letting_go_opens_it() -> Result<()> {
    let ui = Ui::new_proof()?;
    let look = Look::new(|_| None, 0x101014);
    let items = menu::logo(&Specs::fixture(), "1 download");
    let plain = || menu::render(&ui, look, &items, menu::LOGO_WIDTH, None);
    let mut host = ui.host(Kind::Popup, &plain()?.tree, 100, false)?;
    let m = Motion::resolve(Preset::Snappy, "menus", |_| None, true, false, false);
    let place = {
        let [x, y] = menu::lid_at(&plain()?).ok_or("place")?;
        [x, y, 96, 64].map(|v| v as usize)
    };
    let mut o = glass_ui::diagnostics::Observer::proof(&host)?;
    let mut seen: Vec<Vec<u8>> = vec![];
    let (mut lid, mut hold) = (None, menu::Hold::default());
    let mut fired = vec![];
    let mut pass = |now: u64, hold: &mut menu::Hold, lid: &mut Option<Lid>| -> Result<usize> {
        if let Some(a) = hold.tick(now) {
            fired.push(a);
        }
        if lid_pass(&mut host, lid, hold.shutting(), now)? {
            let frame = with_lid(plain()?, lid.as_ref(), now, host.scale())?;
            host.animate_tree(frame.tree, m)?;
        }
        Input::pump(&mut [])?;
        glass_ui::flush_frame()?;
        o.inspect_fixture(None, |wide, _, px| {
            let [x, y, w, h] = place;
            let row = |r: usize| &px[(r * wide as usize + x) * 4..][..w * 4];
            let now = (y..y + h).flat_map(row).copied().collect::<Vec<_>>();
            if seen.last() != Some(&now) {
                seen.push(now);
            }
        })?;
        Ok(seen.len())
    };
    let mut frames = 0;
    for now in (0..160).step_by(8) {
        frames = pass(now, &mut hold, &mut lid)?;
    }
    assert!(lid.is_none(), "at rest there is no laptop");
    // Held for 0.3 s, then let go: it opens again and leaves.
    hold.press(1, Act::ShutDown, 200);
    for now in (200..500).step_by(8) {
        pass(now, &mut hold, &mut lid)?;
    }
    let closing = pass(500, &mut hold, &mut lid)?;
    assert!(closing > frames + 15, "{}", closing - frames);
    assert!(hold.release());
    for now in (508..1500).step_by(8) {
        pass(now, &mut hold, &mut lid)?;
    }
    let opened = pass(1500, &mut hold, &mut lid)?;
    assert!(opened > closing + 15 && lid.is_none(), "back open and gone");
    for now in (1508..1700).step_by(8) {
        assert_eq!(pass(now, &mut hold, &mut lid)?, opened, "still at rest");
    }
    // Restart keeps its ring alone; Shut Down to the end acts once, exactly at the end.
    hold.press(1, Act::Restart, 1700);
    pass(1800, &mut hold, &mut lid)?;
    assert!(lid.is_none());
    hold.press(1, Act::UpdateShutDown, 2000);
    for now in (2000..2600).step_by(8) {
        pass(now, &mut hold, &mut lid)?;
    }
    assert!(lid.is_some_and(|l| l.moving(2599)));
    pass(2600, &mut hold, &mut lid)?;
    assert_eq!(fired, [Act::UpdateShutDown]);
    Ok(())
}
fn with_lid(f: Frame, lid: Option<&Lid>, now: u64, scale: f32) -> Result<Frame> {
    match lid {
        Some(l) => menu::with_lid(f, menu::lid_picture(l, now, scale)?),
        None => Ok(f),
    }
}
/// The laptop's own switch in Settings > Animations.
fn about_motion(s: &glass_core::Settings) -> Result<Motion> {
    Ok(Motion::resolve(
        Preset::Smooth,
        "about3d",
        |k| s.get(k),
        glass_ui::windows_motion()?,
        glass_sys::status::power().is_ok_and(|p| p.ac == Some(false)),
        false,
    ))
}
/// Opened by nobody's click (`asked` false: What's New after an update) it is a no-activate
/// window that never takes the keyboard from the app or game in front; clicks on it still
/// work, and it closes when the front app changes (its click-away).
/// `picked` hears the choice at once, before the closing animation.
#[allow(clippy::too_many_arguments)]
fn sheet(
    ui: &Ui,
    look: Look,
    render: &dyn Fn(Look, Option<usize>) -> Result<Frame>,
    at: Option<[i32; 2]>,
    m: Motion,
    end: Instant,
    asked: bool,
    laptop: Option<&RefCell<Laptop>>,
    lids: bool,
    picked: &dyn Fn(Act),
) -> Result<Option<Act>> {
    let mut frame = render(look, None)?;
    let kind = if asked { Kind::Popup } else { Kind::Bar };
    // A sheet shows its glass at once and is filled on it; a menu is small enough to come whole.
    let bare = |look: Look, [w, h]: [u32; 2]| look.sheet(w, h, sheets::RADIUS, vec![]);
    let (w, h) = frame.tree.size();
    let inner = [w - 2 * MARGIN, h - 2 * MARGIN];
    let mut host = if at.is_some() {
        sheet_host(ui, kind, &frame.tree)?
    } else {
        sheet_host(ui, kind, &bare(look, inner)?)?
    };
    let scale = host.scale();
    let plate = plate_px(&frame, scale);
    drop(take_panel_tree(&mut frame)?);
    let a = area();
    let cursor = at.unwrap_or([(a[0] + a[2] - plate[0]) / 2, (a[1] + a[3] - plate[1]) / 2]);
    let margin = (MARGIN as f32 * scale).round() as i32;
    let (origin, pivot) = menu::place(cursor, plate, margin, a);
    let pivot = if at.is_some() { pivot } else { [0.5, 0.5] };
    host.place(origin, 0., 0)?;
    if at.is_none() {
        front_settled()?;
    }
    // Dark or light from what is behind it, before the first frame; it stays while open.
    let at_px = [origin[0] + margin, origin[1] + margin, plate[0], plate[1]];
    let look = look.on(glass_ui::tone_at(at_px, scale));
    if at.is_some() {
        frame = render(look, None)?;
        host.set_tree(take_panel_tree(&mut frame)?)?;
    } else {
        host.set_tree(bare(look, inner)?)?;
    }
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
    // The Dock, widgets and stacks never take the front, so a press on them is no focus loss.
    let outside = asked.then(|| {
        let w = glass_sys::click_away::Watcher::new(|| {});
        w.watch(Some(host.hwnd().0 as isize));
        w
    });
    let mut t = fx::open(&host, pivot, m)?;
    // Inside the shell (About, its menus) the shell's end closes the sheet, with its exit.
    let shell = glass_sys::preview::Watch::new().ok().flatten();
    let mut input = Input::default();
    if at.is_none() {
        // One turn of the queue hands the empty glass to the compositor.
        Input::pump(&mut [])?;
        if let Some(l) = laptop {
            l.borrow_mut().rescale(scale);
        }
        frame = render(look, None)?;
        host.animate_tree(take_panel_tree(&mut frame)?, m)?;
    }
    let mut keys = menu::nav_order(&frame);
    let mut hover = None;
    let mut scene = laptop.map(|l| l.borrow().scene());
    // Which layer of the laptop apart is under the pointer changes without leaving the stage.
    input.report_moves(laptop.is_some());
    let mut glass = glass_sys::tint::generation();
    // Restart, Shut Down and Log Out fill a ring for 0.6 s, held with the mouse or with
    // Enter/Space; letting go, sliding off, moving focus or Esc cancels.
    let mut hold = menu::Hold::default();
    let mut ring = None;
    let mut keyboard = false;
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut last = start;
    let lids = lids && menu::lid_at(&frame).is_some();
    let mut lid: Option<Lid> = None;
    let draw = |hover, lid: Option<&Lid>| with_lid(render(look, hover)?, lid, now(), scale);
    let result = loop {
        let away = match &focus {
            Some(f) => f.lost(),
            None => front() != first || !host.visible(),
        };
        let outside = outside
            .as_ref()
            .is_some_and(glass_sys::click_away::Watcher::pressed);
        let stopped = shell.as_ref().is_some_and(|s| s.stopped());
        if stopped || menu_gone(Instant::now() > end, away, outside) {
            break None;
        }
        let turning = laptop.is_some_and(|l| l.borrow().moving());
        // The lid light's pattern: 30 frames, and none on a dark screen.
        let glowing =
            !turning && !glass_sys::screen::off() && laptop.is_some_and(|l| l.borrow().playing());
        let wait = match (turning || lid.is_some(), ring.is_some()) {
            // `flush_frame` below paces it.
            (true, _) => 0,
            (_, true) => 16,
            _ if glowing => 33,
            _ => 100,
        };
        Input::wait(&host, Duration::from_millis(wait))?;
        // The slider moved in Settings or Control Center: the inner cards and colours follow.
        if glass != glass_sys::tint::generation() {
            glass = glass_sys::tint::generation();
            frame = draw(hover, lid.as_ref())?;
            host.animate_tree(take_panel_tree(&mut frame)?, m)?;
        }
        if keyboard && !key_down(VK_RETURN) && !key_down(VK_SPACE) {
            hold.release();
            (ring, keyboard) = (None, false);
        }
        if let Some(a) = hold.tick(now()) {
            break Some(a);
        }
        let mut picked = None;
        while let Some(ev) = input.poll(&mut host, &keys)? {
            if let Some(l) = laptop {
                pointed(&mut l.borrow_mut(), ev, input.position());
            }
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
                Event::Drag(id, dx, dy) if laptop.is_some() && sheets::on_laptop(id) => {
                    if let Some(l) = laptop {
                        let [dx, dy] = [dx, dy].map(|v| v as f32 / host.scale());
                        l.borrow_mut().drag(dx, dy);
                    }
                    hover
                }
                Event::Cancel | Event::Release(_) | Event::Drag(..) => {
                    if let Some(l) = laptop {
                        l.borrow_mut().release();
                    }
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
                // A click, not a drag: it turns back to how it stood.
                Event::Activate(id) if frame.act(id) == Some(Act::Turn) => {
                    if let Some(l) = laptop {
                        l.borrow_mut().home();
                    }
                    Some(id)
                }
                Event::Activate(id) if frame.act(id) == Some(Act::Inside) => {
                    if let Some(l) = laptop {
                        l.borrow_mut().toggle();
                    }
                    Some(id)
                }
                Event::Activate(id) if frame.act(id) == Some(Act::LidLight) => {
                    if let Some(l) = laptop {
                        l.borrow_mut().toggle_light(crate::laptop::lid_now());
                        frame = draw(hover, lid.as_ref())?;
                        keys = menu::nav_order(&frame);
                        host.animate_tree(take_panel_tree(&mut frame)?, m)?;
                    }
                    Some(id)
                }
                Event::Activate(id) => {
                    picked = Some(frame.act(id));
                    break;
                }
                // Esc first puts the laptop back together.
                // (Alt+F4 closes at once)
                Event::Close
                    if host.visible()
                        && !key_down(VK_F4)
                        && laptop.is_some_and(|l| l.borrow().inside()) =>
                {
                    if let Some(l) = laptop {
                        l.borrow_mut().toggle();
                    }
                    hover
                }
                Event::Close => {
                    picked = Some(None);
                    break;
                }
                _ => hover,
            };
            if next != hover {
                hover = next;
                frame = draw(hover, lid.as_ref())?;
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
        if lids {
            if lid_pass(&mut host, &mut lid, hold.shutting(), now())? {
                frame = draw(hover, lid.as_ref())?;
                host.animate_tree(take_panel_tree(&mut frame)?, m)?;
            }
            if lid.is_some() {
                glass_ui::flush_frame()?;
            }
        }
        if let Some(l) = laptop {
            // The first frame of a move has nothing before it to measure.
            let dt = if turning || glowing {
                last.elapsed().as_secs_f32().min(1. / 30.)
            } else {
                1. / 120.
            };
            last = Instant::now();
            let turned = turn(&mut host, &mut l.borrow_mut(), dt)?;
            let now = Some(l.borrow().scene());
            // Its parts can be pointed at only while it stands still; apart it takes the cards' place.
            if now != scene {
                scene = now;
                frame = draw(hover, lid.as_ref())?;
                keys = menu::nav_order(&frame);
                host.animate_tree(take_panel_tree(&mut frame)?, m)?;
            }
            if turned {
                glass_ui::flush_frame()?;
            }
        }
    };
    if let Some(a) = result {
        picked(a);
    }
    let done = host.batched(|h| fx::close(h, &mut t, m))?;
    settle(&mut host, &mut input, &done)?;
    drop(focus);
    Ok(result)
}
/// Before a window that opens on its own glass looks behind itself: the menu it was asked from has
/// gone and given the front back, and what is behind rests. A look before that was thrown away at
/// once: a haze or a white plate stood there until the next look. And a menu that gave the front
/// back after the window had taken it closed the window (the front went elsewhere).
pub fn front_settled() -> Result<()> {
    use glass_sys::desktop::{Front, front, shuffled_within};
    let end = Instant::now() + Duration::from_millis(500);
    // (300 ms: what the glass itself calls at rest, glass-ui liquid/sample.rs)
    while unsettled(front(false) == Front::Ours, shuffled_within(300)) && Instant::now() < end {
        Input::pump(&mut [])?;
        glass_ui::flush_frame()?;
    }
    Ok(())
}
fn unsettled(menu_in_front: bool, flying: bool) -> bool {
    menu_in_front || flying
}
/// The hidden sheet window (About, What's New); its close waits for the exit animation.
fn sheet_host<'a>(ui: &'a Ui, kind: Kind, tree: &glass_ui::Node) -> Result<Host<'a>> {
    let host = ui.host(kind, tree, 0, false)?;
    host.animate_close();
    Ok(host)
}
/// The empty glass a sheet opens with is the finished sheet's own: filling it moves nothing.
#[test]
fn a_sheet_is_filled_on_the_glass_it_opened_with() -> Result<()> {
    let ui = Ui::new_proof()?;
    let look = Look::new(|_| None, 0x101014);
    let full = sheets::about(&ui, look, &Specs::fixture(), None, None)?.tree;
    let (w, h) = full.size();
    let bare = look.sheet(w - 2 * MARGIN, h - 2 * MARGIN, sheets::RADIUS, vec![])?;
    assert_eq!(bare.size(), full.size());
    // The plate and its shadow keep their layers, so they do not come twice.
    for id in [3, 4] {
        assert!(bare.rect_of(id).is_some());
        assert_eq!(bare.rect_of(id), full.rect_of(id));
    }
    Ok(())
}
#[test]
fn about_sheet_close_waits_for_the_animation() -> Result<()> {
    let ui = Ui::new()?;
    let tree = glass_ui::Node::leaf(240, 120, glass_ui::Paint::Empty)?;
    for kind in [Kind::Popup, Kind::Bar] {
        let mut host = sheet_host(&ui, kind, &tree)?;
        host.request_close();
        let event = Input::default().poll(&mut host, &[])?;
        assert_eq!(event, Some(Event::Close));
    }
    Ok(())
}
/// Pump the queue until the compositor reports the batch done (a blocking sleep froze the window and input).
pub(crate) fn settle(host: &mut Host, input: &mut Input, done: &glass_ui::Done) -> Result<()> {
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
    // None: close. Else whether shortcuts make a pile; Some(v) writes that setting first.
    owner: &mut dyn FnMut(Option<bool>) -> Option<bool>,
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
    let Some(mut shortcuts) = owner(None) else {
        return Ok(());
    };
    // Watched only while a fan is open. No window has this handle, so every press is reported;
    // where it landed is judged here (the stacks window also covers bare desktop).
    let away = glass_sys::click_away::Watcher::new(glass_sys::preview::wake());
    // On the desktop itself: its look and its rim come from the wallpaper there, never from a
    // picture of the screen.
    let origin = [a[2] - (stacks::WIDTH as f32 * scale).round() as i32, a[1]];
    let ground = move || {
        // (the wallpaper under the first column of piles, not under the room for an open one)
        let [x, h] =
            [stacks::pile_at(0, height)[0], height].map(|v| (v as f32 * scale).round() as i32);
        let left = origin[0] + x;
        look.on(glass_ui::wall_tone([left, origin[1], a[2] - left, h]))
    };
    let mut look = ground();
    let draw = |look, files: &[stacks::File], shortcuts, kind: Option<&str>, hover, note: bool| {
        let piles = stacks::group(files, shortcuts);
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
    let (mut frame, _) = draw(look, &files, shortcuts, kind, hover, false)?;
    let mut host = ui.host(Kind::Bar, &frame.tree, 0, false)?;
    drop(take_panel_tree(&mut frame)?);
    let install = |host: &mut Host, f: &Frame| -> Result<bool> {
        host.regions(&f.hits.iter().map(|h| (h.0, h.1)).collect::<Vec<_>>())?;
        host.desktop(origin, false)?;
        Ok(host.backing(true)?)
    };
    let mut rimmed = install(&mut host, &frame)?;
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
    let mut epoch = glass_ui::preferences_epoch();
    let mut glass = glass_sys::tint::generation();
    while let Some(now_on) = owner(None) {
        if now_on != shortcuts {
            (shortcuts, dirty) = (now_on, true);
        }
        let busy = fan.as_ref().is_some_and(stacks::Fan::closing) || pending.is_some();
        away.watch(fan.as_ref().filter(|f| !f.closing()).map(|_| -1));
        let left = note.map(|t| Duration::from_secs(4).saturating_sub(t.elapsed()));
        Input::wait(&host, stacks_wait(busy, left))?;
        if away.pressed()
            && off_the_fan(corners::cursor(), origin, host.scale(), &frame.hits)
            && let Some(f) = &mut fan
        {
            f.close(&host, m)?;
        }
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
        // A theme or appearance switch: the piles take their colours again.
        if epoch != glass_ui::preferences_epoch() {
            (epoch, dirty) = (glass_ui::preferences_epoch(), true);
            look = ground();
        }
        // The wallpaper was still being read: its worker's wake asks again.
        if !rimmed {
            rimmed = host.backing(true)?;
            if rimmed {
                let now = ground();
                dirty |= now.tone != look.tone;
                look = now;
            }
        }
        if glass != glass_sys::tint::generation() {
            (glass, dirty) = (glass_sys::tint::generation(), true);
        }
        if dirty {
            dirty = false;
            let (f, open) = draw(look, &files, shortcuts, kind, hover, note.is_some())?;
            frame = f;
            host.animate_tree(take_panel_tree(&mut frame)?, m)?;
            rimmed = install(&mut host, &frame)?;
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
                        let k = stacks::group(&files, shortcuts).get(p).map(|p| p.0);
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
                    Some(Act::More) => open_file(more_folder(live, files::desktop_dir()), false),
                    _ => {}
                },
                // Right-click a fanned file: a small menu; only "Move to Recycle Bin" squashes it.
                // Right-click a pile: its own menu.
                Event::Context(id) if matches!(frame.act(id), Some(Act::Pile(_))) => {
                    let icons = !live || files::icons_shown();
                    let items = menu::pile(shortcuts, icons);
                    let choice = popup(
                        ui,
                        look,
                        &|look, h| menu::render(ui, look, &items, menu::DESKTOP_WIDTH, h),
                        Some(corners::cursor()),
                        m,
                        later(),
                    )?;
                    away.pressed();
                    match choice {
                        Some(Act::OpenDesktop) => {
                            open_file(more_folder(live, files::desktop_dir()), false)
                        }
                        Some(Act::Shortcuts) => {
                            shortcuts = owner(Some(!shortcuts)).unwrap_or(shortcuts)
                        }
                        Some(Act::Icons) if live => files::toggle_icons(),
                        _ => continue,
                    }
                }
                // A file dragged off the fan goes wherever it is dropped.
                Event::Drag(id, ..) => {
                    if let Some(Act::File(i)) = frame.act(id)
                        && let Some(path) = &files[i].path
                    {
                        files::drag_out(host.hwnd(), path);
                        away.pressed();
                    }
                    continue;
                }
                // Right-click a fanned file: a small menu; only "Move to Recycle Bin" squashes it.
                Event::Context(id) => {
                    let Some(Act::File(i)) = frame.act(id) else {
                        continue;
                    };
                    let tools = live
                        && glass_sys::preview::in_shell()
                        && files[i].path.is_some()
                        && glass_sys::file_tools::enabled();
                    let items = menu::file(tools);
                    let at = corners::cursor();
                    let choice = popup(
                        ui,
                        look,
                        &|look, h| menu::render(ui, look, &items, menu::DESKTOP_WIDTH, h),
                        Some(at),
                        m,
                        later(),
                    )?;
                    away.pressed();
                    match choice {
                        Some(Act::FileTools) => {
                            if let Some(path) = files[i].path.clone() {
                                file_tools(ui, look, path, at, m, later)?;
                                away.pressed();
                            }
                            continue;
                        }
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
            let (f, open) = draw(look, &files, shortcuts, kind, hover, note.is_some())?;
            frame = f;
            host.animate_tree(take_panel_tree(&mut frame)?, m)?;
            rimmed = install(&mut host, &frame)?;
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
    let logo = menu::logo(&specs, "");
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
        (
            "about",
            Box::new(|h| sheets::about(ui, look, &specs, h, None)),
        ),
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
    live_glass();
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
            // (as if woken each time: this preview arms no wake, so it keeps looking)
            let (fired, wait) = w.poll(now, false, |_| true, true, true);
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
            look,
            &|look, h| menu::render(&ui, look, &items, menu::DESKTOP_WIDTH, h),
            Some(at),
            m,
            end,
        )
    };
    if arg(0) == Some("--hook") {
        use crate::hook;
        use std::sync::atomic::AtomicBool;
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
            hook::set(&WANT, hook::wanted(on, live, fs.active(&[])?, false));
            // Every click the hook kept is acted on: it always opens the menu.
            if let Ok(p) = points.recv_timeout(Duration::from_secs(1)) {
                let choice = desktop_menu([p.x, p.y])?;
                drop_queued(&points);
                if let Some(a) = choice {
                    jobs.push((a, crate::files::perform(a, live)));
                }
            }
            jobs.retain(|(a, rx)| match rx.try_recv() {
                Ok(r) => report(*a, Ok(r)),
                Err(std::sync::mpsc::TryRecvError::Empty) => true,
                Err(e) => report(*a, Err(e)),
            });
        }
        hook::set(&RUN, false);
        return Ok(());
    }
    let mut act = match arg(1).unwrap_or("menu") {
        "menu" => desktop_menu(corners::cursor())?,
        "logo" => {
            let a = area();
            // Read once: the menu keeps its height and its keys while it is open.
            let running = glass_sys::cut_off::line();
            let g14 = specs.lock().is_ok_and(|s| s.g14);
            sheet(
                &ui,
                look,
                &|look, h| {
                    let spec = specs.lock().map(|s| s.clone()).unwrap_or_default();
                    let items = menu::logo(&spec, &running);
                    menu::render(&ui, look, &items, menu::LOGO_WIDTH, h)
                },
                Some([a[0] + 8, a[1] + 6]),
                m,
                end,
                true,
                None,
                lid_wanted(s.get("hold_to_shut_down"), g14, m),
                &|_| {},
            )?
        }
        "about" => Some(Act::About),
        "whatsnew" => Some(Act::WhatsNew),
        "stacks" => {
            let mut owner = |set: Option<bool>| {
                if let Some(v) = set {
                    let _ = s.set("stacks_shortcuts", if v { "1" } else { "0" });
                }
                (Instant::now() < end).then(|| shortcuts_on(s.get("stacks_shortcuts")))
            };
            return stacks_preview(&ui, look, m, &mut owner, live);
        }
        "wallpaper" => return wallpaper_preview(&ui, m, end),
        other => return Err(format!("unknown screen {other}").into()),
    };
    // Follow-on sheets open from the menus; everything else is only named.
    while let Some(a) = act.take() {
        act = match a {
            Act::About => {
                let spec = || specs.lock().map(|s| s.clone()).unwrap_or_default();
                about_sheet(&ui, look, &spec, about_motion(&s)?, m, end)?
            }
            Act::WhatsNew => popup(
                &ui,
                look,
                &|look, h| sheets::whats_new(&ui, look, h),
                None,
                m,
                end,
            )?,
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

/// The stacks are placed once when built, so a new work area or scale builds them again.
fn stacks_keep(wanted: bool, built: ([i32; 4], u32), now: ([i32; 4], u32)) -> bool {
    wanted && built == now
}
/// What the stacks' placement was made from.
fn screen() -> ([i32; 4], u32) {
    (area(), glass_sys::preview::display().percent)
}
/// "N more in File Explorer": the Desktop folder in real use, nothing in a preview.
fn more_folder(
    live: bool,
    desktop: crate::Result<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    live.then(|| desktop.ok()).flatten()
}
/// Right-clicks made while the menu was open would each open another one later.
fn drop_queued<T>(clicks: &std::sync::mpsc::Receiver<T>) {
    while clicks.try_recv().is_ok() {}
}
#[test]
fn stacks_are_rebuilt_after_a_screen_change() {
    let built = ([0, 32, 1920, 1080], 100);
    assert!(stacks_keep(true, built, built));
    assert!(!stacks_keep(false, built, built));
    assert!(!stacks_keep(true, built, ([0, 32, 1280, 720], 100)));
    assert!(!stacks_keep(true, built, (built.0, 150)));
}
#[test]
fn more_opens_the_desktop_only_in_real_use() {
    let dir = || Ok(std::path::PathBuf::from("desk"));
    assert_eq!(more_folder(true, dir()), Some("desk".into()));
    assert_eq!(more_folder(false, dir()), None);
}
#[test]
fn a_click_kept_behind_an_open_menu_is_dropped() {
    let (tx, rx) = std::sync::mpsc::channel();
    tx.send(1).expect("queued");
    tx.send(2).expect("queued");
    drop_queued(&rx);
    assert!(rx.try_recv().is_err());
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
/// The Glass window a menu row opens, each a process of its own.
fn own_window(a: Act) -> Option<&'static str> {
    match a {
        Act::Settings | Act::Glass => Some("settings"),
        Act::About => Some("about"),
        Act::ForceQuit => Some("force-quit"),
        _ => None,
    }
}
fn menu_act(a: Act, live: &mut Live) {
    if let Some(name) = own_window(a) {
        let _ = glass_sys::preview::launch_surface(name);
        return;
    }
    match a {
        Act::Stacks => {
            let s = live.get();
            let on = !stacks_on(s.get("desktop_stacks"));
            let _ = s.set("desktop_stacks", if on { "1" } else { "0" });
        }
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
    let mut flash: crate::flash::Controller = Default::default();
    let mut care = Care::new(rest::publish);
    whats_new_later(live.get());
    // A resting pointer is waited for, not polled.
    let (told, used) = std::sync::mpsc::channel();
    let mouse = glass_sys::raw_input::PointerWake::new(move || {
        let _ = told.send(());
    });
    let mut woken = false;
    while !stopped() {
        let off = glass_sys::screen::off();
        // The full-screen test once a second, not on every 30-80 ms corner poll.
        if checked.elapsed() >= Duration::from_secs(1) {
            // Also with the screen off: the theme tick must not switch under a running game.
            let played = game;
            (game, checked) = (glass_sys::desktop::game_holds_screen(), Instant::now());
            // Pinned cards look at once and step aside for the game.
            if game && !played {
                let _ = glass_sys::preview::ask("pins");
            }
            let power = glass_sys::status::power().ok();
            let plugged = power.as_ref().is_none_or(|p| p.ac != Some(false));
            let sync = velvet.tick(live.get(), power.as_ref(), game);
            theme.tick(live.get(), plugged, game, sync);
            let s = live.get();
            let may = !game && !off;
            flash.tick(
                may && matches!(s.get("flash_guard"), Some("1" | "true" | "on"))
                    && crate::appearance::night_now(s),
            );
            care.tick(s, start.elapsed(), may);
        } else if care.level == rest::Level::Idle {
            // The first touch brings everything back at once, not a second later.
            care.tick(live.get(), start.elapsed(), !game && !off);
        }
        // Screen off or locked: no corner to reach. The theme still ticks, less often.
        if off {
            mouse.disarm();
            glass_sys::screen::wait_on(DARK);
            continue;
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
            woken,
        );
        match fired {
            Some(corners::Fired::Corner(c)) => corner_act(acts[index(c)]),
            Some(corners::Fired::Wallpaper) => corners::toggle_desktop(),
            None => {}
        }
        let wait = corner_wait(care.level == rest::Level::Idle, wait);
        // Never armed in a game: its wait is another one.
        if wait == corners::REST {
            mouse.arm();
        } else {
            mouse.disarm();
        }
        woken = used.recv_timeout(Duration::from_millis(wait)).is_ok();
    }
    Ok(())
}
/// The longest a shell part sleeps with the screen off: the shell joins it when it quits.
const DARK: Duration = Duration::from_secs(5);
/// The once-a-second look of the desktop menu and the stacks, half as often in a game (short
/// enough that they are back right after Alt+Tab).
fn slow_look(game: bool) -> Duration {
    Duration::from_secs(if game { 2 } else { 1 })
}
/// Screen care: how far every surface dims and shifts (`rest`), told to all of them. Awake is
/// told again when the shell goes, so nothing stays dim.
struct Care {
    rest: rest::Rest,
    level: rest::Level,
    publish: fn(rest::Level, i32),
}
impl Care {
    fn new(publish: fn(rest::Level, i32)) -> Self {
        Self {
            rest: Default::default(),
            level: Default::default(),
            publish,
        }
    }
    /// `may`: no game holds the screen and it is lit. Both switches are on until turned off.
    fn tick(&mut self, s: &glass_core::Settings, running: Duration, may: bool) {
        let on = |key: &str| !matches!(s.get(key), Some("0" | "off" | "false"));
        let protect = on("oled_protection");
        let may = may && protect && on("oled_rest");
        self.level = self
            .rest
            .step(Instant::now(), rest::idle(), rest::front(), may);
        let shift = if protect { rest::shift_at(running) } else { 0 };
        (self.publish)(self.level, shift);
    }
}
impl Drop for Care {
    fn drop(&mut self) {
        (self.publish)(rest::Level::Awake, 0);
    }
}
#[test]
fn a_leaving_shell_wakes_every_surface() {
    static TOLD: std::sync::Mutex<Vec<(rest::Level, i32)>> = std::sync::Mutex::new(Vec::new());
    let dir = std::env::temp_dir().join(format!("glass-care-{}", std::process::id()));
    let settings = glass_core::Settings::open(&dir, None).expect("settings in the temp folder");
    let mut care = Care::new(|level, shift| TOLD.lock().expect("told").push((level, shift)));
    care.tick(&settings, Duration::from_secs(700), false);
    drop(care);
    assert_eq!(
        *TOLD.lock().expect("told"),
        [(rest::Level::Awake, 1), (rest::Level::Awake, 0)]
    );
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
    live_glass();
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
    let news = |look, h| sheets::whats_new(&ui, look, h);
    sheet(
        &ui,
        look,
        &news,
        None,
        m,
        later(),
        false,
        None,
        false,
        &|_| {},
    )?;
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
    use std::sync::atomic::AtomicBool;
    static WANT: AtomicBool = AtomicBool::new(false);
    static RUN: AtomicBool = AtomicBool::new(true);
    struct Off;
    impl Drop for Off {
        // Also on an error or panic: the hook thread removes the hook and ends.
        fn drop(&mut self) {
            hook::set(&WANT, false);
            hook::set(&RUN, false);
        }
    }
    live_glass();
    let ui = Ui::new()?;
    let mut live = Live::new()?;
    RUN.store(true, std::sync::atomic::Ordering::Relaxed);
    let _off = Off;
    let points = hook::start(&WANT, &RUN);
    let mut fs = glass_sys::desktop::Fullscreen::default();
    while !stopped() {
        if glass_sys::screen::off() {
            hook::set(&WANT, false);
            glass_sys::screen::wait_on(DARK);
            continue;
        }
        let on = live.get().get("desktop_menu") != Some("0");
        // Once a second, like V1: no hook at all while a game or full-screen app is in front.
        let full = fs.active(&[]).unwrap_or(true);
        let game = glass_sys::desktop::game_holds_screen();
        hook::set(&WANT, hook::wanted(on, true, full, game));
        let Ok(p) = points.recv_timeout(slow_look(game)) else {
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
        let render = |look, h| menu::render(&ui, look, &items, menu::DESKTOP_WIDTH, h);
        // Glass's own windows start as the menu leaves, not after it: a process takes a while.
        let early = |a| {
            if let Some(name) = own_window(a) {
                let _ = glass_sys::preview::launch_surface(name);
            }
        };
        let at = Some([p.x, p.y]);
        let choice = sheet(
            &ui,
            look,
            &render,
            at,
            m,
            later(),
            true,
            None,
            false,
            &early,
        )?;
        drop_queued(&points);
        if let Some(a) = choice.filter(|a| own_window(*a).is_none()) {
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
            // His files' names, on a screen others watch.
            && !glass_sys::presenter::active()
            && !glass_sys::desktop::game_holds_screen()
            && !stopped()
    };
    while !stopped() {
        if !wanted(&mut live) {
            std::thread::sleep(slow_look(glass_sys::desktop::game_holds_screen()));
            continue;
        }
        // The stacks window lives only while wanted; checked every pass of its loop.
        live_glass();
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
        let built = screen();
        let mut shortcuts = shortcuts_on(live.get().get("stacks_shortcuts"));
        stacks_preview(
            &ui,
            look,
            m,
            &mut |set| {
                if let Some(v) = set {
                    let _ = live
                        .get()
                        .set("stacks_shortcuts", if v { "1" } else { "0" });
                    shortcuts = v;
                }
                // shortcut: polled once a second inside the stacks loop, not pushed.
                if checked.elapsed() >= Duration::from_secs(1) {
                    // Nothing to check with the screen off; a stop still counts.
                    on = !stopped()
                        && (glass_sys::screen::off()
                            || stacks_keep(wanted(&mut live), built, screen()));
                    shortcuts = shortcuts_on(live.get().get("stacks_shortcuts"));
                    checked = Instant::now();
                }
                on.then_some(shortcuts)
            },
            true,
        )?;
    }
    Ok(())
}
/// `GlassV2.exe --about`: About This Laptop (logo and desktop menus) and What's New, until closed.
/// `--whats-new` (Settings > About) starts on What's New.
pub fn about_window(start: Act) -> Result<()> {
    // Overlap hardware reads with UI setup. The popup only redraws on
    // input, so never open it with an empty snapshot.
    let pending = Specs::spawn();
    // Its own process: Reduce transparency and Colourful icons come from the saved settings.
    glass_sys::tint::load();
    live_glass();
    let ui = Ui::new()?;
    let _glass = glass_core::settings_dir()
        .and_then(|d| glass_sys::preview::Changes::new(&d, glass_sys::tint::load).ok());
    about_on(&ui, start, &|| Ok(pending.recv()?))
}
/// About inside the running shell, whose graphics device and glass are ready: there in a frame or
/// two instead of a process start later. `show` false only makes that glass.
pub fn about_here(ui: &Ui, show: bool) -> Result<()> {
    live_glass();
    if show {
        // (one About at a time, also with one that runs by itself)
        return match glass_sys::preview::single("About")? {
            Some(_one) => about_on(ui, Act::About, &|| Ok(Specs::read())),
            None => Ok(()),
        };
    }
    let mut live = Live::new()?;
    let s = live.get();
    let tone = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
    let look = Look::new(|k| s.get(k), tone);
    let (w, h) = sheets::about(ui, look, &Specs::read(), None, None)?
        .tree
        .size();
    let bare = look.sheet(w - 2 * MARGIN, h - 2 * MARGIN, sheets::RADIUS, vec![])?;
    sheet_host(ui, Kind::Popup, &bare).map(drop)
}
fn about_on(ui: &Ui, start: Act, spec: &dyn Fn() -> Result<Specs>) -> Result<()> {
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
    let turn = about_motion(s)?;
    let spec = spec()?;
    let mut act = Some(start);
    while let Some(a) = act.take() {
        act = match a {
            Act::About => about_sheet(ui, look, &|| spec.clone(), turn, m, later())?,
            Act::WhatsNew => popup(
                ui,
                look,
                &|look, h| sheets::whats_new(ui, look, h),
                None,
                m,
                later(),
            )?,
            other => {
                menu_act(other, &mut live);
                None
            }
        }
    }
    Ok(())
}

/// Where the time before About's first glass goes: in its own process, then in one that has a
/// device already (the shell). Hidden.
#[test]
#[ignore = "timing: run it alone"]
fn the_way_to_abouts_first_glass() -> Result<()> {
    let round = |round: &str| -> Result<()> {
        let mut last = Instant::now();
        let mut lap = |name: &str| {
            eprintln!(
                "{round} {name}: {:.1} ms",
                last.elapsed().as_secs_f32() * 1000.
            );
            last = Instant::now();
        };
        let specs = Specs::read();
        lap("hardware read");
        let ui = Ui::new()?;
        lap("graphics device");
        let mut live = Live::new()?;
        let s = live.get();
        let look = Look::new(|k| s.get(k), 0x808890);
        lap("settings");
        let _ = glass_sys::preview::wallpaper_tone();
        lap("wallpaper");
        let frame = sheets::about(&ui, look, &specs, None, None)?;
        lap("sheet's words");
        let (w, h) = frame.tree.size();
        let bare = look.sheet(w - 2 * MARGIN, h - 2 * MARGIN, sheets::RADIUS, vec![])?;
        let host = sheet_host(&ui, Kind::Popup, &bare)?;
        lap("window");
        glass_ui::tone_at([200, 200, 900, 700], 2.);
        lap("a look behind");
        fx::prepare(&host, fx::SHEET)?;
        lap("glass");
        Ok(())
    };
    round("cold")?;
    // The shell's bar and Dock keep the device and their windows on other threads.
    let (up, ready) = std::sync::mpsc::channel();
    let (_shell, stopped) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let ui = Ui::new().expect("ui");
        let dot = glass_ui::Node::leaf(9, 9, glass_ui::Paint::Empty).expect("dot");
        let _host = ui.host(Kind::Popup, &dot, 0, false).expect("host");
        up.send(()).expect("up");
        let _ = stopped.recv();
    });
    ready.recv()?;
    round("in the shell")?;
    Ok(())
}
fn menu_gone(expired: bool, lost: bool, outside: bool) -> bool {
    expired || lost || outside
}
/// Files and input wake the stacks loop by themselves; only a fold, a move or a note needs time.
fn stacks_wait(busy: bool, note: Option<Duration>) -> Duration {
    let rest = Duration::from_secs(1);
    if busy {
        Duration::from_millis(20)
    } else {
        note.map_or(rest, |left| left.min(rest))
    }
}
/// While screen care has everything dimmed for nobody, a key (which is no mouse input) must bring
/// it back at once.
fn corner_wait(idle: bool, wait: u64) -> u64 {
    if idle { wait.min(100) } else { wait }
}
/// Whether a screen point misses every pile and fanned row of the stacks window.
fn off_the_fan(
    at: [i32; 2],
    origin: [i32; 2],
    scale: f32,
    hits: &[(usize, [u32; 4], Act)],
) -> bool {
    let [x, y] = [0, 1].map(|i| (at[i] - origin[i]) as f32 / scale);
    !hits.iter().any(|(_, [l, t, w, h], _)| {
        x >= *l as f32 && x < (l + w) as f32 && y >= *t as f32 && y < (t + h) as f32
    })
}
fn shortcuts_on(v: Option<&str>) -> bool {
    matches!(v, Some("1" | "on" | "true"))
}
#[test]
fn a_press_outside_closes_a_desktop_menu() {
    assert!(menu_gone(false, false, true), "Dock, widget or stack click");
    assert!(menu_gone(false, true, false) && menu_gone(true, false, false));
    assert!(!menu_gone(false, false, false));
    assert!(
        include_str!("cli.rs")
            .contains(concat!("menu_gone(Instant::now() > end, ", "away, outside"))
    );
}
#[test]
fn a_sheet_waits_for_the_menu_that_opened_it() {
    assert!(unsettled(true, false), "it would take the front back");
    assert!(unsettled(false, true), "its picture would be thrown away");
    assert!(!unsettled(false, false));
    // Before the look behind and before it takes the front.
    let sheet = include_str!("cli.rs")
        .split_once(concat!("fn ", "sheet("))
        .map_or("", |(_, s)| s);
    let at = |what: &str| sheet.find(what).expect("in sheet");
    assert!(at("front_settled()?") < at("tone_at(") && at("front_settled()?") < at("show_menu()"));
}
#[test]
fn an_open_fan_closes_on_a_press_elsewhere() {
    let hits = [(1000, [100, 50, 200, 46], Act::File(0))];
    let off = |x, y| off_the_fan([x, y], [1000, 40], 2., &hits);
    assert!(!off(1200, 140), "the row's first pixel");
    assert!(!off(1599, 231), "its last");
    assert!(off(1600, 140) && off(1200, 232) && off(0, 0));
    let src = include_str!("cli.rs");
    assert!(src.contains(concat!("off_the_fan(", "corners::cursor()")));
}
#[test]
fn stacks_drag_files_and_follow_the_shortcuts_setting() {
    let src = include_str!("cli.rs");
    assert!(src.contains(concat!("stacks::group(files, ", "shortcuts)")));
    assert!(src.contains(concat!("files::drag_out", "(host.hwnd()")));
    assert!(src.contains(concat!("menu::pile", "(shortcuts")));
}
#[test]
fn stacks_leave_while_presenting() {
    let src = include_str!("cli.rs");
    let rule = src
        .split_once(concat!("let wanted = |live: ", "&mut Live| {"))
        .and_then(|(_, s)| s.split_once("};"));
    assert!(rule.is_some_and(|(r, _)| r.contains("!glass_sys::presenter::active()")));
}
#[test]
fn desktop_loops_rest_when_nothing_happens() {
    let ms = Duration::from_millis;
    assert_eq!(stacks_wait(true, None), ms(20));
    assert_eq!(stacks_wait(false, None), ms(1000));
    assert_eq!(
        stacks_wait(false, Some(ms(300))),
        ms(300),
        "the note's time left"
    );
    assert_eq!(corner_wait(true, corners::REST), 100, "a key ends the dim");
    assert_eq!(corner_wait(false, corners::REST), corners::REST);
    assert_eq!(corner_wait(false, corners::GAME), corners::GAME);
    assert_eq!(corner_wait(false, 80), 80, "same corner dwell");
    assert_eq!((slow_look(false), slow_look(true)), (ms(1000), ms(2000)));
    assert!(DARK <= Duration::from_secs(5), "a stop is answered in time");
    let src = include_str!("cli.rs");
    // Both loops with the screen off; the mouse wake only at rest, never in a game.
    let dark = concat!("glass_sys::screen::wait_on", "(DARK)");
    assert_eq!(src.matches(dark).count(), 2);
    assert!(src.contains(concat!(
        "if wait == corners::REST {\n            ",
        "mouse.arm();"
    )));
}
