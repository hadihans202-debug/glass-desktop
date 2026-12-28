//! Edit mode in Control Center: a tile follows the pointer and the others make room. The
//! layout's own rules live in `control_center::state`; this part feeds them the pointer.
use control_center::render::{HELD, LANDED};
use control_center::state::State;
use control_center::ui::Frame;
use glass_ui::{Event, Host, Motion};

/// A press that moved less than this is still a click (pixels).
const SLOP: i32 = 5;
/// How close to the end of the rows the pointer scrolls them (DIP), and how far a frame.
const EDGE: f32 = 36.;
const STEP: f32 = 6.;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Did {
    Nothing,
    /// Another place opened, or a tile was taken up: draw the panel again.
    Redraw,
    /// He let go and the layout changed.
    Save,
}

/// The pointer's way since the press, in DIP.
#[derive(Default)]
pub(crate) struct TileDrag {
    drag: [f32; 2],
    /// The rows scrolled another place open: draw again.
    pub(crate) dirty: bool,
    /// A tile was let go: it springs to its place after the next draw, once.
    land: bool,
    /// Esc ended this press: nothing more until the button is pressed again.
    over: bool,
}

/// How far the rows scroll this frame with the pointer at `y`, between `top` and `bottom`.
pub(crate) fn edge_step(y: f32, top: f32, bottom: f32) -> f32 {
    if y > bottom - EDGE {
        STEP
    } else if y < top + EDGE && y >= top {
        -STEP
    } else {
        0.
    }
}

impl TileDrag {
    /// None: not a drag's business, the input goes on to the panel.
    /// `at` is `Input::position()`: already DIP.
    pub(crate) fn input(
        &mut self,
        cc: &mut State,
        f: &Frame,
        host: &Host,
        input: Event,
        at: [f32; 2],
    ) -> crate::Result<Option<Did>> {
        let scale = host.scale();
        let scroll = if f.max_scroll > 0 {
            cc.scroll as f32
        } else {
            0.
        };
        Ok(match input {
            Event::Press(_) => {
                self.over = false;
                None
            }
            Event::Drag(..) if self.over => Some(Did::Nothing),
            Event::Release(_) if self.over => {
                self.over = false;
                Some(Did::Nothing)
            }
            Event::Drag(id, dx, dy) => {
                let drag = [dx, dy].map(|v| v as f32 / scale);
                if cc.held.is_none() {
                    let pressed = [0, 1].map(|i| at[i] - drag[i]);
                    if dx.abs().max(dy.abs()) < SLOP || !cc.pick_up(f, id, pressed, scroll) {
                        return Ok(None);
                    }
                    self.drag = drag;
                    return Ok(Some(Did::Redraw));
                }
                self.drag = drag;
                self.carry(cc, host)?;
                Some(if cc.drag_to(f, drag, at, scroll) {
                    Did::Redraw
                } else {
                    Did::Nothing
                })
            }
            Event::Release(_) if cc.held.is_some() => {
                self.land = true;
                Some(if cc.let_go(self.drag) {
                    Did::Save
                } else {
                    Did::Redraw
                })
            }
            Event::Cancel | Event::Close if cc.held.is_some() => {
                self.land = true;
                self.over = true;
                cc.put_back(self.drag);
                Some(Did::Redraw)
            }
            _ => None,
        })
    }
    /// The rows moved under a tile that stays where it is.
    pub(crate) fn scrolled(&mut self, cc: &mut State, f: &Frame, at: [f32; 2]) {
        self.dirty |= cc.drag_to(f, self.drag, at, cc.scroll as f32);
    }
    fn carry(&self, cc: &State, host: &Host) -> crate::Result<()> {
        if let Some(by) = cc.lifted(self.drag)
            && host.layer(HELD).is_ok()
        {
            host.carry(HELD, by.map(|v| v * host.scale()))?;
        }
        Ok(())
    }
    /// After the panel is drawn again: the held copy goes back under the pointer, and a tile just
    /// let go springs from there into its place while its plate and shadow fade under it.
    pub(crate) fn installed(
        &mut self,
        cc: &mut State,
        f: &Frame,
        host: &mut Host,
        motion: Motion,
    ) -> crate::Result<()> {
        if cc.held.is_some() {
            return self.carry(cc, host);
        }
        if std::mem::take(&mut self.land)
            && let Some((layers, from)) = cc.landing(f, cc.scroll as f32)
        {
            for id in layers.into_iter().chain([LANDED]) {
                if host.layer(id).is_ok() {
                    host.land(id, from, motion)?;
                }
            }
        }
        // (Also after a tile the panel itself put back: its plate must not stay.)
        if host.layer(LANDED).is_ok() {
            // A plate already fading is left alone; one mounted anew long after (a panel
            // rebuilt as a new window) must not stay.
            let ms = match cc.landed_since() {
                None => Some(200.),
                Some(since) => (since.elapsed().as_millis() > 200).then_some(0.),
            };
            if let Some(ms) = ms {
                host.ease(LANDED, "Opacity", 0., ms, glass_ui::Curve::Leave, motion)?;
            }
        }
        cc.settled();
        Ok(())
    }
}

#[test]
fn the_rows_scroll_only_at_their_ends() {
    assert_eq!(edge_step(300., 100., 500.), 0.);
    assert_eq!(edge_step(480., 100., 500.), STEP);
    assert_eq!(edge_step(900., 100., 500.), STEP);
    assert_eq!(edge_step(110., 100., 500.), -STEP);
    // Over the strip above the rows the tile goes back to the tray: nothing scrolls.
    assert_eq!(edge_step(40., 100., 500.), 0.);
}
/// Edit in a hidden panel at 200 %.
#[cfg(test)]
fn edit(ui: &glass_ui::Ui) -> crate::Result<(State, Frame, Host<'_>)> {
    use control_center::ui::{Page, Theme};
    let mut cc = control_center::fixtures::sample();
    cc.open(Page::Center);
    cc.editing = true;
    let theme = Theme::new(false, Default::default());
    let f = control_center::render::render(ui, &cc, theme, 4000)?;
    let host = ui.host(glass_ui::Kind::Popup, &f.tree, 200, false)?;
    assert_eq!(host.scale(), 2.);
    Ok((cc, f, host))
}
#[test]
fn a_cancelled_press_does_not_pick_up_again() -> crate::Result<()> {
    use control_center::ui::Action;
    let ui = glass_ui::Ui::new_proof()?;
    let (mut cc, f, host) = edit(&ui)?;
    let mut tile = TileDrag::default();
    let before = cc.grid.text();
    let hit = (f.hits.iter().find(|h| matches!(h.action, Action::Pick(_)))).ok_or("tile")?;
    let (id, r) = (hit.id, hit.r);
    let at = |dy: f32| [(r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32 + dy];
    let mut go = |cc: &mut State, e, dy| tile.input(cc, &f, &host, e, at(dy));
    let up = Event::Drag(id, 0, -160);
    assert_eq!(go(&mut cc, up, -80.)?, Some(Did::Redraw));
    assert!(cc.held.is_some());
    assert_eq!(go(&mut cc, Event::Close, -80.)?, Some(Did::Redraw));
    assert!(cc.held.is_none());
    // A key press is no part of the drag.
    assert_eq!(go(&mut cc, Event::Activate(id), -80.)?, None);
    let more = Event::Drag(id, 0, -180);
    assert_eq!(go(&mut cc, more, -90.)?, Some(Did::Nothing));
    assert!(cc.held.is_none(), "held again");
    let up = Event::Release(id);
    assert_eq!(go(&mut cc, up, -90.)?, Some(Did::Nothing));
    assert_eq!(cc.grid.text(), before);
    // The next press drags as ever.
    assert_eq!(go(&mut cc, Event::Press(id), 0.)?, None);
    let up = Event::Drag(id, 0, -160);
    assert_eq!(go(&mut cc, up, -80.)?, Some(Did::Redraw));
    assert!(cc.held.is_some());
    Ok(())
}
/// However a tile ended on its place, the plate of its copy goes with the next draw.
#[test]
fn no_plate_stays_under_a_tile_that_landed() -> crate::Result<()> {
    use control_center::{render::render, ui::Action};
    let ui = glass_ui::Ui::new_proof()?;
    let motion = Motion::resolve(
        glass_ui::Preset::Smooth,
        "menus",
        |_| None,
        true,
        false,
        false,
    );
    for by_hand in [true, false] {
        let (mut cc, f, mut host) = edit(&ui)?;
        let mut tile = TileDrag::default();
        let hit = (f.hits.iter().find(|h| matches!(h.action, Action::Pick(_)))).ok_or("tile")?;
        assert!(cc.pick_up(&f, hit.id, [100., f.top as f32 + 50.], 0.));
        if by_hand {
            tile.input(&mut cc, &f, &host, Event::Release(hit.id), [0.; 2])?;
        } else {
            // (The panel put it back itself.)
            cc.put_back([0.; 2]);
        }
        let draw = |cc: &State| {
            let theme = control_center::ui::Theme::new(false, Default::default());
            render(&ui, cc, theme, 4000)
        };
        let g = draw(&cc)?;
        host.animate_tree(g.tree.clone(), motion)?;
        // (Its entrance is stopped, so what animates afterwards is the fade.)
        let fading = |host: &Host| -> crate::Result<bool> {
            let plate = host.layer(LANDED)?;
            Ok(plate.TryGetAnimationController(&"Opacity".into()).is_ok())
        };
        host.layer(LANDED)?.StopAnimation(&"Opacity".into())?;
        assert!(!fading(&host)?);
        tile.installed(&mut cc, &g, &mut host, motion)?;
        assert!(fading(&host)?, "the plate fades away (B91)");
        // The plate stays to fade under the tile (B91); only the next pick-up takes it away.
        host.animate_tree(draw(&cc)?.tree, motion)?;
        assert!(host.layer(LANDED).is_ok());
        assert!(cc.landing(&g, 0.).is_none());
        // A panel built anew long after hides the plate at once.
        std::thread::sleep(std::time::Duration::from_millis(250));
        let mut anew = ui.host(glass_ui::Kind::Popup, &draw(&cc)?.tree, 200, false)?;
        anew.layer(LANDED)?.StopAnimation(&"Opacity".into())?;
        tile.installed(&mut cc, &g, &mut anew, motion)?;
        assert!(fading(&anew)?);
    }
    Ok(())
}
#[test]
fn the_remove_zone_is_the_tray_at_200_percent() -> crate::Result<()> {
    use control_center::{grid::Edit, render::HELD_AT, ui::Action};
    let ui = glass_ui::Ui::new_proof()?;
    let (mut cc, f, host) = edit(&ui)?;
    let mut tile = TileDrag::default();
    let slot = f.slots[0];
    let hit = (f.hits.iter())
        .find(|h| matches!(h.action, Action::Pick(t) if t == slot.tile))
        .ok_or("tile")?;
    let [x, y] = [slot.x + slot.w / 2, slot.y + slot.h / 2].map(|v| v as f32);
    let mut go = |cc: &mut State, to: f32| {
        let by = ((to - y) * 2.) as i32;
        tile.input(cc, &f, &host, Event::Drag(hit.id, 0, by), [x, to])
    };
    // (The first move only takes it up.)
    go(&mut cc, y + 12.)?;
    go(&mut cc, y + 14.)?;
    let place = |cc: &State| cc.held.as_ref().ok_or("held").map(|h| h.at);
    assert!(place(&cc)?.is_some(), "over the rows it stays");
    go(&mut cc, f.top as f32 - 10.)?;
    assert!(place(&cc)?.is_none(), "over the tray it goes");
    cc.put_back([0.; 2]);

    // Out of the tray, from its middle column: the tile stands under the pointer.
    let cell = (f.hits.iter())
        .filter(|h| matches!(h.action, Action::Change(_, Edit::Add)))
        .nth(2)
        .ok_or("cell")?;
    let at = [cell.r.x + cell.r.w / 2, cell.r.y + cell.r.h / 2 + 100].map(|v| v as f32);
    let mut tile = TileDrag::default();
    for _ in 0..2 {
        tile.input(&mut cc, &f, &host, Event::Drag(cell.id, 0, 200), at)?;
    }
    let Some(Action::Change(t, _)) = f.find(cell.id).map(|h| h.action) else {
        return Err("action".into());
    };
    let own = cc.grid.with(t, 0).pack(true);
    let size = own.iter().find(|s| s.tile == t).ok_or("size")?;
    let by = cc.lifted([0., 100.]).ok_or("held")?;
    let corner = [0, 1].map(|i| HELD_AT[i] as f32 + by[i]);
    assert!((corner[0]..corner[0] + size.w as f32).contains(&at[0]));
    let middle = corner[1] + size.h as f32 / 2.;
    assert!((middle - at[1]).abs() < 1., "{middle} {at:?}");
    Ok(())
}
