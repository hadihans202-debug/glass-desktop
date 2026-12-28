//! The wallpaper under a surface that is always up (menu bar, Dock, desktop widgets): the
//! picture its rim bends while no window covers it. Never the screen, so nothing polls (over a
//! window only the Dock reads the screen, as a pop-up does: `sample`).
use super::sample::{Cut, Shot, brightness, on_screen, placed, upload};
use super::*;
use std::sync::{Arc, Mutex};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

/// The wallpaper across the screen at one height, shared by the plates that lie in it.
#[derive(Clone)]
struct Strip {
    wall: u64,
    rect: [i32; 4],
    /// `None`: this one cannot be had, do not ask again.
    shot: Option<Arc<Shot>>,
}
#[derive(Default)]
struct Strips {
    ready: Vec<Strip>,
    asked: Vec<(u64, [i32; 4])>,
}
static STRIPS: Mutex<Strips> = Mutex::new(Strips {
    ready: Vec::new(),
    asked: Vec::new(),
});
/// The Dock changes width under the pointer and the bar holds several pills: one strip as wide
/// as the screen serves them all.
/// A tall surface (a side Dock, a big widget) has its own: the wide one would be too much to
/// read (`MOST`).
fn strip([x, y, w, h]: [i32; 4]) -> [i32; 4] {
    let wide = screen_width();
    if i64::from(wide) * i64::from(h) > glass_sys::wallpaper::MOST {
        [x, y, w, h]
    } else {
        [0, y, wide, h]
    }
}
#[test]
fn a_tall_surface_reads_its_own_part_of_the_wallpaper() {
    assert_eq!(strip([20, 10, 100, 60]), [0, 10, 512, 60], "shared");
    assert_eq!(strip([20, 10, 100, 2048]), [0, 10, 512, 2048]);
    assert_eq!(strip([20, 10, 100, 2049]), [20, 10, 100, 2049]);
}
#[cfg(not(test))]
use glass_sys::{preview::screen_width, wallpaper};
/// The tests' wallpaper: 512 px wide, left half black, right half white, no file read.
#[cfg(test)]
fn screen_width() -> i32 {
    512
}
#[cfg(test)]
mod wallpaper {
    thread_local! {pub(super) static VERSION: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };}
    pub(super) fn version() -> Option<u64> {
        VERSION.get()
    }
    pub(super) fn on_primary(_: [i32; 4]) -> bool {
        true
    }
    pub(super) fn pixels([_, _, w, h]: [i32; 4]) -> Option<Vec<u8>> {
        let row = (0..w).flat_map(|x| [if x < w / 2 { 0 } else { 255 }; 4]);
        Some(row.collect::<Vec<u8>>().repeat(h as usize))
    }
}
/// The picture the desktop shows; its file is looked at again only after Windows said that a
/// preference changed.
fn version() -> Option<u64> {
    if tint::moving_wallpaper() {
        return None;
    }
    thread_local! {static SEEN: Cell<Option<(u64, Option<u64>)>> = const { Cell::new(None) };}
    let now = crate::preferences_epoch();
    if let Some((epoch, wall)) = SEEN.get()
        && epoch == now
        && !cfg!(test)
    {
        return wall;
    }
    let wall = wallpaper::version();
    SEEN.set(Some((now, wall)));
    wall
}
/// The strip if it is there. If not, a worker reads it once and wakes this thread.
fn ask(wall: u64, rect: [i32; 4]) -> Option<Strip> {
    let mut all = STRIPS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = all.ready.iter().find(|s| (s.wall, s.rect) == (wall, rect)) {
        return Some(found.clone());
    }
    if all.asked.contains(&(wall, rect)) {
        return None;
    }
    // SAFETY: only the numeric ID of this STA is kept, to wake its pump.
    let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    let reads = std::thread::Builder::new()
        .name("wallpaper-strip".into())
        .spawn(move || {
            let _com = glass_sys::status::Worker::new();
            let shot = wallpaper::pixels(rect).map(|p| Arc::new(Shot::whole(rect, p)));
            let mut all = STRIPS.lock().unwrap_or_else(|e| e.into_inner());
            all.asked.retain(|a| *a != (wall, rect));
            // The bar's, the Dock's and a few widgets' strips of the wallpaper shown now.
            all.ready.retain(|s| s.wall == wall);
            if all.ready.len() >= 6 {
                all.ready.remove(0);
            }
            all.ready.push(Strip { wall, rect, shot });
            drop(all);
            use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_NULL};
            // SAFETY: WM_NULL has no side effects or pointer payload.
            let _ = unsafe { PostThreadMessageW(tid, WM_NULL, WPARAM(0), LPARAM(0)) };
        });
    if reads.is_ok() {
        all.asked.push((wall, rect));
    }
    None
}
/// Mean brightness of the wallpaper under `rect`; `None` until it was read, or where it cannot
/// be told.
pub(crate) fn light(rect: [i32; 4]) -> Option<f32> {
    let found = ask(version()?, strip(rect))?;
    Some(brightness(&found.shot?.cut(rect)?.0))
}
/// `Host::backing`. True: done, nothing to wait for.
pub(crate) fn back(
    ui: &Ui,
    hwnd: HWND,
    tree: &Node,
    lights: &HashMap<usize, Lighting>,
    (s, margin): (f32, i32),
    clear: bool,
    desktop: bool,
) -> Result<bool> {
    let (g, game) = (tint::liquid(), game_active());
    let mut plates = placed(hwnd, tree, lights, s, margin);
    plates.retain(|(t, _)| {
        still(t.surface, 100, false) == Still::Wall || desktop && !keeps_still(t.surface)
    });
    // In Energy Saver a window behind the bar would leave it solid: the wallpaper stays.
    let saver = still_mode();
    let wall = ((clear || saver) && (g > 0 || saver) && !game && tint::lens_sample())
        .then(version)
        .flatten();
    let mut done = true;
    for (t, at) in plates {
        // A picture of the windows behind (the Dock's) stays while they are there.
        if !clear && t.over_windows() {
            continue;
        }
        if clear {
            t.want.take();
        }
        let shown = t.wall();
        let shot = match wall.filter(|_| !t.covered.get()) {
            Some(wall) if shown == Some((wall, at)) => continue,
            Some(wall) if wallpaper::on_primary(at) => match ask(wall, strip(at)) {
                Some(found) => found.shot,
                None => {
                    done = false;
                    // The picture of the wallpaper before stays until this one is there.
                    if shown.is_none_or(|(_, was)| was == at) {
                        continue;
                    }
                    None
                }
            },
            _ => None,
        };
        let motion = crate::input::feel();
        match shot.and_then(|shot| shot.cut(at)) {
            Some((pixels, size)) => {
                let cut = Cut::wall(
                    at,
                    hwnd,
                    wall.unwrap_or(0),
                    on_screen(hwnd).then_some(motion),
                );
                upload(ui, t, pixels, size, s, cut)?;
            }
            None => {
                t.fade_sample(motion);
                // A window came under a Dock already up: it owes itself a read of it
                // (`Tune::owe` and its guards).
                if !clear
                    && t.surface == Some(tint::Surface::Dock)
                    && on_screen(hwnd)
                    && tint::lens_sample()
                    && g > 0
                    && !game
                {
                    let mut origin = RECT::default();
                    // SAFETY: only the owning host's HWND, into a local.
                    unsafe { GetWindowRect(hwnd, &mut origin)? };
                    t.owe(ui, at, hwnd, [origin.left, origin.top], s)?;
                }
            }
        }
    }
    Ok(done)
}
/// What an always-up surface does with its wallpaper rim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backing {
    /// A window lies behind it: live glass only.
    Hide,
    Show,
    /// Something moved a moment ago: look again after this.
    Wait(std::time::Duration),
}
/// `covered`: another app's window lies behind the surface. `quiet`: since the last window or
/// wallpaper change there (one still flying would leave a picture that is not true yet).
pub fn backing_step(covered: bool, quiet: std::time::Duration) -> Backing {
    const REST: std::time::Duration = std::time::Duration::from_millis(300);
    if covered {
        Backing::Hide
    } else if quiet < REST {
        Backing::Wait(REST - quiet)
    } else {
        Backing::Show
    }
}
#[test]
fn the_rim_waits_for_windows_to_rest_but_leaves_at_once() {
    use std::time::Duration;
    let ms = Duration::from_millis;
    assert_eq!(backing_step(true, ms(5000)), Backing::Hide);
    assert_eq!(backing_step(true, ms(0)), Backing::Hide);
    assert_eq!(backing_step(false, ms(299)), Backing::Wait(ms(1)));
    assert_eq!(backing_step(false, ms(300)), Backing::Show);
}
/// The whole way on a hidden bar: asked once on a worker, faded in or out, never polled, and
/// changed with the wallpaper.
#[test]
fn the_wallpaper_rim_comes_leaves_and_polls_nothing() -> Result<()> {
    use std::time::{Duration, Instant};
    let ui = Ui::new_proof()?;
    tint::draw_as(Some(tint::Surface::Bar));
    tint::force_liquid(Some(100));
    let rect = Paint::Rect {
        argb: 0x40172648,
        radius: 14.,
        border: None,
    };
    let node = Node::leaf(200, 28, rect)?
        .keyed(2)
        .material(Style::default());
    let mut host = ui.host(crate::Kind::Bar, &node, 100, false)?;
    host.place([20, 10], 14., 0)?;
    tint::force_lens(Some((75, true)));
    let t = PLATES
        .with_borrow(|p| p.iter().rev().find_map(Weak::upgrade))
        .expect("the plate");
    let until_ready = |host: &crate::Host| -> Result<()> {
        let start = Instant::now();
        while !host.backing(true)? {
            assert!(start.elapsed() < Duration::from_secs(5), "never read");
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    };
    // No wallpaper known: nothing to wait for, live glass.
    assert!(host.backing(true)? && t.sample.borrow().is_none());
    wallpaper::VERSION.set(Some(1));
    until_ready(&host)?;
    assert!(t.pictured());
    assert_eq!(host.tone(), Some(crate::Tone::Dark), "the dark half");
    let long = Duration::from_secs(3600);
    assert_eq!(
        sample::guard_wait(long),
        long,
        "nothing ticks for a wallpaper"
    );
    assert!(t.pictured(), "and no guard takes it away");
    // The next wallpaper replaces it, the same one does nothing.
    let same = |t: &Tune| t.wall();
    let before = same(&t);
    assert!(host.backing(true)? && same(&t) == before);
    wallpaper::VERSION.set(Some(2));
    until_ready(&host)?;
    assert_ne!(same(&t), before);
    // Over the white half after a move: dark ink from here on.
    host.place([300, 10], 14., 0)?;
    until_ready(&host)?;
    assert_eq!(host.tone(), Some(crate::Tone::Light));
    let halves = || [[20, 10, 200, 28], [300, 10, 200, 28]].map(crate::wall_tone);
    assert_eq!(halves(), [crate::Tone::Dark, crate::Tone::Light]);
    // The moving wallpaper lies over this one: its picture goes as soon as the switch turns.
    tint::force_switches(Some(tint::MOVING));
    assert!(host.backing(true)? && t.sample.borrow().is_none());
    // "Reduce transparency": nothing shows through, so Windows' look, like every other window.
    tint::force_switches(Some(tint::SOLID));
    assert_eq!(halves(), [crate::Tone::windows(); 2]);
    tint::force_switches(None);
    until_ready(&host)?;
    assert_eq!(host.tone(), Some(crate::Tone::Light));
    host.backing(false)?;
    assert!(t.sample.borrow().is_none() && !t.pictured());
    assert_eq!(host.tone(), None);
    wallpaper::VERSION.set(None);
    tint::force_lens(None);
    tint::force_liquid(None);
    tint::draw_as(None);
    Ok(())
}
/// Hidden over the bare desktop the Dock gets its wallpaper; showing it must not drop that.
#[test]
fn the_dock_keeps_its_wallpaper_when_shown() -> Result<()> {
    use std::time::{Duration, Instant};
    let ui = Ui::new_proof()?;
    tint::draw_as(Some(tint::Surface::Dock));
    tint::force_liquid(Some(100));
    let rect = Paint::Rect {
        argb: 0x40172648,
        radius: 14.,
        border: None,
    };
    let node = Node::leaf(200, 28, rect)?
        .keyed(2)
        .material(Style::default());
    let mut host = ui.host(crate::Kind::Bar, &node, 100, false)?;
    host.place([20, 10], 14., 0)?;
    tint::force_lens(Some((75, true)));
    wallpaper::VERSION.set(Some(1));
    let t = PLATES
        .with_borrow(|p| p.iter().rev().find_map(Weak::upgrade))
        .expect("the plate");
    let start = Instant::now();
    while !host.backing(true)? {
        assert!(start.elapsed() < Duration::from_secs(5), "never read");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(t.pictured());
    host.sample_now()?;
    assert!(t.pictured(), "the wallpaper stays");
    wallpaper::VERSION.set(None);
    tint::force_lens(None);
    tint::force_liquid(None);
    tint::draw_as(None);
    Ok(())
}
