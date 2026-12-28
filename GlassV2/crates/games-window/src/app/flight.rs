//! A game's cover flies from its card into the game's sheet and back ("Game cover flight"),
//! and the page behind any sheet steps back ("Page behind a sheet"). The tree only holds the
//! flying cover at its card's place; everything that moves runs on the compositor.
use super::*;
use glass_ui::{Curve, Done};
use windows_numerics::Vector3;

/// The cover in the air, as the tree draws it.
pub struct Flying {
    /// `ui::FLY` or the one after it.
    pub id: usize,
    pub key: String,
    /// Its card's place when it left (DIP). It never changes in flight, so the engine never
    /// lays the layer out again under the springs.
    pub at: [u32; 2],
    /// On its way back to the card.
    pub home: bool,
}
pub(super) struct Flight {
    /// The card it left, hidden meanwhile.
    card: usize,
    /// Where it starts: px in the window, and the scale of a lifted card.
    from: ([f32; 2], f32),
    /// The display scale it was made for.
    scale: f32,
    fly: Option<Transform>,
    /// Its card left the grid or is out of sight: there is no way back.
    lost: bool,
    landing: Option<Done>,
    /// The pointer is over the hidden card: it lifts once the cover has landed.
    hovered: bool,
}
/// How far the page shrinks behind a sheet.
const BACK: f32 = 0.96;
fn back_scale(sheet: bool, live: bool) -> f32 {
    if sheet && live { BACK } else { 1. }
}
/// Is a cover at `y` (DIP in the window) whole, and clear of the grid's soft edges? The card is
/// clipped there, the flying cover is not.
fn clear(y: f32, scrolled: bool) -> bool {
    let top = ui::TOP as f32 + if scrolled { 32. } else { 0. };
    y >= top && y + ui::COVER[1] as f32 <= ui::H as f32 - 32.
}
#[derive(PartialEq, Debug)]
enum Next {
    Stay,
    Home,
    End,
}
/// What the cover of `key` does at a tree change. `game`: the open sheet's game, `sheet`: any
/// sheet is open, `back`: its card is where it left and flights are on.
fn next(key: &str, home: bool, game: Option<&str>, sheet: bool, back: bool) -> Next {
    match (home, game) {
        (false, Some(g)) if g == key => Next::Stay,
        (true, _) if !sheet && back => Next::Stay,
        (false, _) if !sheet && back => Next::Home,
        _ => Next::End,
    }
}
impl Window<'_> {
    /// The page shrinks a little behind a sheet and comes forward when it closes.
    pub(super) fn step_back(&mut self, sheet: bool) -> Result<()> {
        let m = if sheet {
            self.anim.get(Preset::Smooth, "sheet_back")
        } else {
            // Home before a returning cover lands on it.
            self.anim.get(Preset::Snappy, "sheet_back")
        };
        let scale = self.host.scale();
        // `anchored` measures the centre once: again after a display change.
        if self.back.as_ref().is_none_or(|(s, _)| *s != scale) {
            self.back = Some((scale, self.host.anchored(ui::PAGE, [0.5, 0.5])?));
        }
        if let Some((_, page)) = &mut self.back {
            let k = back_scale(sheet, m.live);
            page.target([0., 0.], [k, k], m)?;
        }
        Ok(())
    }
    /// Where the card of `key` shows in the window (DIP), if the grid has it and it is whole.
    fn card_place(&mut self, s: &State, key: &str) -> Option<[f32; 2]> {
        let &[x, y, ..] = self.covers_at.get(&ui::card(key))?;
        let scroll = self.grid() / self.host.scale();
        let y = y as f32 - scroll;
        (clear(y, scroll > 0.) && s.visible().iter().any(|t| t.key == key)).then_some([x as f32, y])
    }
    /// Before a redraw: start, turn round or end the flight.
    pub(super) fn plan_flight(
        &mut self,
        s: &mut State,
        covers: &Covers,
        sheet_open: bool,
    ) -> Result<()> {
        let m = self.anim.get(Preset::Smooth, "cover_flight");
        let game = match &s.sheet {
            Some(Sheet::Game { key, .. }) => Some(key.clone()),
            _ => None,
        };
        if let Some((key, home)) = s.flying.as_ref().map(|f| (f.key.clone(), f.home))
            && let Some((lost, scale)) = self.flight.as_ref().map(|f| (f.lost, f.scale))
        {
            let same = scale == self.host.scale() && covers.get(&key).is_some();
            let back = same && !lost && m.live && self.card_place(s, &key).is_some();
            let game = game.as_deref().filter(|_| same);
            match next(&key, home, game, s.sheet.is_some(), back) {
                Next::Stay => {}
                Next::Home => {
                    if let Some(f) = &mut s.flying {
                        f.home = true;
                    }
                }
                Next::End => self.end_flight(s, false)?,
            }
        }
        // Only from the grid into a game's sheet, and only with a picture to carry.
        if let Some(key) = game
            && !sheet_open
            && s.flying.is_none()
            && m.live
            && covers.get(&key).is_some()
            && let Some([x, y]) = self.card_place(s, &key)
        {
            let scale = self.host.scale();
            let card = ui::card(&key);
            // The card under the pointer is lifted (`Hover::to`), about a point above its centre.
            let (up, size) = if self.hover == Some(card) {
                (4. - 0.08 * ui::COVER[1] as f32 * 0.03, 1.03)
            } else {
                (0., 1.)
            };
            self.hover(None)?;
            self.flights += 1;
            s.flying = Some(Flying {
                id: ui::FLY + self.flights % 2,
                key,
                at: [x as u32, y.round() as u32],
                home: false,
            });
            self.flight = Some(Flight {
                card,
                from: ([x, y - up].map(|v| (v * scale).round()), size),
                scale,
                fly: None,
                lost: false,
                landing: None,
                hovered: false,
            });
        }
        Ok(())
    }
    /// After a redraw: aim the cover at where it belongs in the tree now shown.
    pub(super) fn steer_flight(&mut self, s: &mut State) -> Result<()> {
        let Some((id, key, home)) = s.flying.as_ref().map(|f| (f.id, f.key.clone(), f.home)) else {
            return Ok(());
        };
        let place = self.card_place(s, &key);
        let (scale, m) = (
            self.host.scale(),
            self.anim.get(Preset::Smooth, "cover_flight"),
        );
        let (Some(f), host) = (&mut self.flight, &mut self.host) else {
            return Ok(());
        };
        if home {
            let to = place.map(|p| p.map(|v| (v * scale).round()));
            match (to, &f.landing) {
                (Some(to), None) => {
                    f.from.0 = to;
                    f.landing = Some(host.batched(|h| {
                        for (key, v) in [
                            ("Offset.X", to[0]),
                            ("Offset.Y", to[1]),
                            ("Scale.X", 1.),
                            ("Scale.Y", 1.),
                        ] {
                            h.ease(id, key, v, 250., Curve::Standard, m)?;
                        }
                        Ok(())
                    })?);
                }
                // The grid moved from under it.
                (to, _) if to != Some(f.from.0) => self.end_flight(s, true)?,
                _ => {}
            }
            return Ok(());
        }
        if f.fly.is_none() {
            let layer = host.layer(id)?;
            let ([x, y], size) = f.from;
            layer.SetOffset(Vector3 { X: x, Y: y, Z: 0. })?;
            layer.SetScale(Vector3 {
                X: size,
                Y: size,
                Z: 1.,
            })?;
            f.fly = Some(host.anchored(id, [0.5, 0.5])?);
            // Under the cover fading in over it, so the place is never empty.
            host.ease(f.card + ui::LIFT, "Opacity", 0., 80., Curve::Exit, m)?;
        } else if place.is_none() && !f.lost {
            f.lost = true;
            show(host, f.card, m);
        }
        if let (Some(fly), Some([x, y, w, h])) = (&mut f.fly, self.sheet_cover) {
            let to = [(x, w, ui::COVER[0]), (y, h, ui::COVER[1])]
                .map(|(at, room, size)| (at as f32 + (room as f32 - size as f32) / 2.) * scale);
            fly.target(to, [0.5, 0.5], m)?;
        }
        Ok(())
    }
    /// The card shows again and the next redraw drops the cover: with the sheet it lies on
    /// (`ui::window`), or with `cut` right now.
    pub(super) fn end_flight(&mut self, s: &mut State, cut: bool) -> Result<()> {
        let (Some(air), Some(f)) = (s.flying.take(), self.flight.take()) else {
            return Ok(());
        };
        if cut {
            // Not in the tree yet when the flight never got as far as a redraw.
            let _ = self.host.seed(air.id, 0.5, 0.);
        }
        show(
            &self.host,
            f.card,
            self.anim.get(Preset::Smooth, "cover_flight"),
        );
        if f.hovered {
            self.hover(Some(f.card))?;
        }
        Ok(())
    }
    pub(super) fn landed(&self) -> bool {
        self.landing().is_some_and(|left| left.is_zero())
    }
    /// How long the loop may wait for the landing.
    pub(super) fn landing(&self) -> Option<Duration> {
        self.flight.as_ref()?.landing.as_ref().map(Done::left)
    }
    /// Is this card's cover in the air?
    pub(super) fn away(&self, id: usize) -> bool {
        (self.flight.as_ref()).is_some_and(|f| f.card == id && !f.lost)
    }
    /// A card whose cover is still coming back does not lift under it; it does on landing.
    pub(super) fn unless_away(&mut self, next: Option<usize>) -> Option<usize> {
        let away = next.is_some_and(|id| self.away(id));
        if let Some(f) = &mut self.flight {
            f.hovered = away;
        }
        next.filter(|_| !away)
    }
}
/// The card shows at once. Its layer is gone when the grid no longer has the game.
fn show(host: &Host, card: usize, m: Motion) {
    let _ = host.ease(card + ui::LIFT, "Opacity", 1., 0., Curve::Linear, m);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_page_steps_back_only_behind_a_sheet_and_with_full_motion() {
        assert_eq!(back_scale(true, true), BACK);
        assert_eq!((back_scale(false, true), back_scale(true, false)), (1., 1.));
        // Reduce motion, simple motion on battery, a game and the row itself all end `live`.
        let mut a = Anim {
            windows: true,
            ..Anim::default()
        };
        let live = |a: &Anim, id| a.get(Preset::Smooth, id).live;
        for id in ["sheet_back", "cover_flight"] {
            assert!(live(&a, id));
            for (key, value) in [("reduce_motion", "1"), (&format!("anim_{id}"), "0")] {
                a.keys = [(key.to_owned(), value.to_owned())].into();
                assert!(!live(&a, id), "{key}");
            }
            a.keys.clear();
        }
        a.battery = true;
        assert!(!live(&a, "sheet_back"));
    }
    #[test]
    fn only_a_whole_cover_flies() {
        let top = ui::TOP as f32;
        let low = (ui::H - 32 - ui::COVER[1]) as f32;
        assert!(clear(top, false) && clear(low, false));
        assert!(!clear(top - 1., false) && !clear(low + 1., false));
        // Scrolled, the top edge fades too.
        assert!(!clear(top + 31., true) && clear(top + 32., true));
    }
    #[test]
    fn a_flight_turns_home_ends_or_goes_on() {
        let next = |home, game, sheet, back| next("a", home, game, sheet, back);
        assert_eq!(next(false, Some("a"), true, true), Next::Stay);
        // Closed: home if its card is still there.
        assert_eq!(next(false, None, false, true), Next::Home);
        assert_eq!(next(false, None, false, false), Next::End);
        // Another sheet, or another game's.
        assert_eq!(next(false, None, true, true), Next::End);
        assert_eq!(next(false, Some("b"), true, true), Next::End);
        // On its way back: a new sheet or a card that moved ends it.
        assert_eq!(next(true, None, false, true), Next::Stay);
        assert_eq!(next(true, None, false, false), Next::End);
        assert_eq!(next(true, Some("a"), true, true), Next::End);
    }
    #[test]
    fn the_page_holds_the_library_and_not_the_sheet() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut s = State::new(Prefs::memory(&[]), pictures::titles(), true, pictures::NOW);
        s.act(s.card_at(0), true);
        let theme = Theme::new(0x30343c, 0, false);
        let (tree, _) = build(&ui, &theme, &s, &cache(&mpsc::channel().0))?;
        let page = (tree.children().iter())
            .find(|n| n.key() == Some(ui::PAGE))
            .ok_or("page")?;
        assert!(page.rect_of(ui::VIEW).is_some() && page.rect_of(ui::CLOSE).is_some());
        assert!(page.rect_of(ui::SCRIM).is_none() && page.rect_of(ui::PANEL).is_none());
        Ok(())
    }
    /// The Games window on a hidden host, with one game's cover painted magenta.
    struct Scene<'a> {
        ui: &'a Ui,
        theme: Theme,
        s: State,
        covers: Covers,
        w: Window<'a>,
        o: glass_ui::diagnostics::Observer,
        sheet_open: bool,
        /// The magenta game, and its card.
        key: String,
        card: usize,
    }
    impl<'a> Scene<'a> {
        fn new(ui: &'a Ui) -> Result<Self> {
            let theme = Theme::new(0x30343c, 0, false);
            let s = State::new(Prefs::memory(&[]), pictures::titles(), true, pictures::NOW);
            let mut covers = cache(&mpsc::channel().0);
            let (tree, keys) = build(ui, &theme, &s, &covers)?;
            let host = ui.host(Kind::Popup, &tree, 100, false)?;
            let anim = Anim {
                windows: true,
                ..Anim::default()
            };
            let mut w = Window::new(host, keys, theme.control, anim);
            w.locate(&s, &tree, &covers.rows);
            // Not the banner's game: that one's cover shows up there too.
            let hero = ui::hero_for(&s.visible(), s.pin()).map(|t| t.key.clone());
            let (key, path) = (s.visible().iter())
                .filter(|t| Some(&t.key) != hero.as_ref())
                .find_map(|t| {
                    w.card_place(&s, &t.key)?;
                    Some((t.key.clone(), t.cover.clone()?))
                })
                .ok_or("a whole cover")?;
            want(&mut covers, &s);
            let [width, height] = ui::COVER;
            let magenta = Bitmap {
                width,
                height,
                bgra: [255, 0, 255, 255].repeat((width * height) as usize).into(),
            };
            assert!(covers.arrived(key.clone(), path, Some(magenta)) && covers.reveal(1));
            let o = glass_ui::diagnostics::Observer::proof(&w.host)?;
            let mut scene = Self {
                ui,
                theme,
                s,
                covers,
                w,
                o,
                sheet_open: false,
                card: ui::card(&key),
                key,
            };
            scene.show()?;
            Ok(scene)
        }
        /// One pass of the window's loop after a change.
        fn show(&mut self) -> Result<()> {
            let (s, w) = (&mut self.s, &mut self.w);
            let open = s.sheet.is_some();
            w.plan_flight(s, &self.covers, self.sheet_open)?;
            let (tree, keys) = build(self.ui, &self.theme, s, &self.covers)?;
            w.locate(s, &tree, &self.covers.rows);
            w.sheet_cover = tree.rect_of(ui::SHEET_COVER);
            let m = w.anim.get(Preset::Default, "windows");
            w.host.animate_tree(tree, m)?;
            w.keys = keys;
            w.band(s.sheet.as_ref(), None, 0)?;
            w.edges();
            w.bind(s, &self.covers.rows)?;
            w.step_back(open)?;
            w.steer_flight(s)?;
            if open && !self.sheet_open {
                w.host.transition(ui::PANEL, SHEET_IN, false, m)?;
                w.host.stagger(ui::SCRIM, 0, false, m)?;
            }
            self.sheet_open = open;
            Ok(())
        }
        /// The box round everything magenta in each frame of the next `ms`: left, top, width,
        /// height. Lands the cover as the loop does.
        fn watch(&mut self, ms: u64) -> Result<Vec<[f32; 4]>> {
            let (start, mut out) = (Instant::now(), vec![]);
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                if self.w.landed() {
                    self.w.end_flight(&mut self.s, false)?;
                    self.show()?;
                }
                glass_ui::flush_frame()?;
                self.o.inspect_fixture(None, |wide, _, px| {
                    let (mut lo, mut hi) = ([u32::MAX; 2], [0; 2]);
                    for (i, p) in px.as_chunks::<4>().0.iter().enumerate() {
                        if p[0] > 150 && p[2] > 150 && p[1] < 90 {
                            for (k, v) in [i as u32 % wide, i as u32 / wide].into_iter().enumerate()
                            {
                                lo[k] = lo[k].min(v);
                                hi[k] = hi[k].max(v + 1);
                            }
                        }
                    }
                    let size = [0, 1].map(|k| hi[k].saturating_sub(lo[k]) as f32);
                    out.push([lo[0] as f32, lo[1] as f32, size[0], size[1]]);
                })?;
            }
            Ok(out)
        }
        fn close_to(a: [f32; 4], b: [f32; 4]) -> bool {
            a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 3.)
        }
    }
    /// "Game colour wash", in the pixels of a hidden window: nothing until the pointer has
    /// rested, no colour of a cover only passed over, and a redraw keeps it.
    #[test]
    fn a_rested_cover_washes_the_library() -> Result<()> {
        const RED: u32 = 0x26c8_1212;
        const BLUE: u32 = 0x2612_12c8;
        let ui = Ui::new_proof()?;
        let mut a = Scene::new(&ui)?;
        // How much redder than blue the window is, per frame, with the time since the call.
        let tone = |a: &mut Scene, ms: u64| -> Result<Vec<(u128, f32)>> {
            let (start, mut out) = (Instant::now(), vec![]);
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                glass_ui::flush_frame()?;
                a.o.inspect_fixture(None, |_, _, px| {
                    let px = px.as_chunks::<4>().0;
                    let sum: i64 = px.iter().map(|p| i64::from(p[2]) - i64::from(p[0])).sum();
                    out.push((start.elapsed().as_millis(), sum as f32 / px.len() as f32));
                })?;
            }
            Ok(out)
        };
        let last = |v: Vec<(u128, f32)>| v.last().map(|f| f.1).ok_or("no frame");
        // A frame comes only when something changes: the wash itself makes them.
        let plain = last(tone(&mut a, 700)?)?;
        a.w.wash(Some(RED))?;
        let seen = tone(&mut a, 900)?;
        for (ms, v) in seen.iter().filter(|f| f.0 < 200) {
            assert!((v - plain).abs() < 1., "{ms} ms: {v}, not {plain}");
        }
        let red = last(seen)?;
        assert!(red > plain + 5., "{red} over {plain}");
        a.show()?;
        a.w.wash(Some(RED))?;
        let kept = tone(&mut a, 300)?;
        assert!(
            kept.iter().all(|f| (f.1 - red).abs() < 1.),
            "a redraw keeps it"
        );
        a.w.wash(None)?;
        let gone = last(tone(&mut a, 600)?)?;
        assert!((gone - plain).abs() < 1., "{gone}, not {plain}");
        // Passed over red, rested on blue.
        a.w.wash(Some(RED))?;
        let mut sweep = tone(&mut a, 100)?;
        a.w.wash(None)?;
        a.w.wash(Some(BLUE))?;
        sweep.extend(tone(&mut a, 900)?);
        assert!(
            sweep.iter().all(|f| f.1 < plain + 1.),
            "red flashed: {sweep:?}"
        );
        assert!(last(sweep)? < plain - 5., "blue");
        // Switched off: nothing.
        a.w.anim.keys = [("anim_cover_wash".to_owned(), "0".to_owned())].into();
        a.w.wash(Some(RED))?;
        assert_eq!(a.w.washed, None);
        Ok(())
    }
    /// The whole way there and back, in the pixels of a hidden window: one cover, never none,
    /// from its card to its place in the sheet and home again.
    #[test]
    fn the_cover_flies_into_the_sheet_and_back() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut a = Scene::new(&ui)?;
        let home = *a.watch(700)?.last().ok_or("no frame")?;
        let [x, y, ..] = a.w.covers_at[&a.card];
        assert!(
            (home[2] - ui::COVER[0] as f32).abs() <= 2. && home[3] > 200.,
            "the card: {home:?}"
        );
        // "Page behind a sheet": the whole library shrinks, and comes back.
        for (sheet, scale) in [(true, BACK), (false, 1.)] {
            a.w.step_back(sheet)?;
            let width = a.watch(900)?.last().ok_or("no frame")?[2];
            assert!((width - home[2] * scale).abs() <= 1.5, "{sheet}: {width}");
        }
        a.s.act(a.card, true);
        a.show()?;
        let out = a.watch(1200)?;
        let [sx, sy, sw, sh] = a.w.sheet_cover.ok_or("sheet cover")?.map(|v| v as f32);
        let there = [home[0] + sx - x as f32, home[1] + sy - y as f32, sw, sh];
        let end = *out.last().ok_or("no frame")?;
        assert!(Scene::close_to(end, there), "lands: {end:?}, not {there:?}");
        let between = |f: &[f32; 4]| f[2] > sw + 6. && f[2] < home[2] - 6.;
        assert!(out.iter().any(between), "it shrinks on the way");
        assert!(out.iter().all(|f| f[2] > sw - 4.), "never gone: {out:?}");
        // Esc: it grows back onto its card and the card takes over.
        a.s.sheet = None;
        a.show()?;
        assert!(a.s.flying.as_ref().is_some_and(|f| f.home));
        let back = a.watch(1200)?;
        let end = *back.last().ok_or("no frame")?;
        assert!(Scene::close_to(end, home), "home: {end:?}, not {home:?}");
        assert!(back.iter().any(between), "it grows on the way");
        assert!(back.iter().all(|f| f[2] > sw - 4.), "never gone: {back:?}");
        assert!(a.s.flying.is_none() && a.w.flight.is_none() && a.w.host.layer(ui::FLY).is_err());
        Ok(())
    }
    /// "When you play > Change" and back, on a hidden window: one page takes the other's place on
    /// the same glass and nothing of the old one stays, also when he turns back half way.
    #[test]
    fn the_profile_page_takes_the_games_page_place_and_gives_it_back() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut a = Scene::new(&ui)?;
        a.watch(500)?;
        a.s.act(a.card, true);
        a.show()?;
        let there = *a.watch(1200)?.last().ok_or("no frame")?;
        for ms in [900, 60] {
            a.s.act(ui::CHANGE, false);
            a.show()?;
            assert!(a.w.host.layer(ui::SAME).is_ok() && a.w.host.layer(ui::PANEL).is_ok());
            let seen = a.watch(ms)?;
            if ms > 500 {
                assert_eq!(seen.last().ok_or("no frame")?[2], 0., "its cover is gone");
                assert!(a.w.host.layer(ui::CHANGE).is_err());
            }
            a.s.act(ui::ON + 1, false);
            a.show()?;
            a.s.step_out();
            a.show()?;
            let end = *a.watch(1200)?.last().ok_or("no frame")?;
            assert!(Scene::close_to(end, there), "{end:?}, not {there:?}");
            assert!(a.w.host.layer(ui::SAME).is_err() && a.w.host.layer(ui::CHANGE).is_ok());
        }
        Ok(())
    }
    /// It used to stand there at full strength in its first frame, over a cover taking off.
    #[test]
    fn a_sheet_s_scrim_fades_in() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut a = Scene::new(&ui)?;
        a.watch(500)?;
        a.s.act(ui::GEAR, false);
        a.show()?;
        let (start, mut seen) = (Instant::now(), vec![]);
        while start.elapsed() < Duration::from_millis(500) {
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            // Blank glass left of the chips.
            a.o.inspect_fixture(None, |wide, _, px| {
                seen.push(px[((100 * wide + 20) * 4) as usize + 3]);
            })?;
        }
        let end = *seen.last().ok_or("no frame")?;
        let low = seen.iter().min().copied().unwrap_or(end);
        assert!(seen.iter().any(|&f| f > low + 3 && f + 3 < end), "{seen:?}");
        Ok(())
    }
    /// A search used to turn the first card into the match in one frame while the match still
    /// stood at its old place. In the pixels of a hidden window: one cover, that glides.
    #[test]
    fn a_search_glides_the_cover_it_keeps() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut a = Scene::new(&ui)?;
        let home = *a.watch(700)?.last().ok_or("no frame")?;
        let name = a.s.title(&a.key).ok_or("game")?.name.clone();
        let mut there = home;
        for query in [name.as_str(), ""] {
            let from = there;
            a.s.query = query.into();
            a.show()?;
            assert!(a.w.lifts.contains_key(&a.card), "the same card");
            let seen = a.watch(1200)?;
            there = *seen.last().ok_or("no frame")?;
            assert!((there[1] - from[1]).abs() > 100., "{from:?} to {there:?}");
            assert!(
                (seen.iter()).all(|f| (f[2] - home[2]).abs() <= 3. && (f[3] - home[3]).abs() <= 3.),
                "one whole cover in every frame: {seen:?}"
            );
            let between =
                |f: &&[f32; 4]| (f[1] - from[1]).abs() > 10. && (f[1] - there[1]).abs() > 10.;
            assert!(seen.iter().filter(between).count() > 2, "it glides");
        }
        assert!(Scene::close_to(there, home), "{there:?}, not {home:?}");
        Ok(())
    }
    /// The tint goes for a game's page and comes back with the pointer still on the cover.
    #[test]
    fn the_wash_comes_back_after_a_page() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut a = Scene::new(&ui)?;
        a.w.hover(Some(a.card))?;
        a.w.wash_under(&a.s, &a.covers)?;
        let colour = a.w.washed;
        assert!(colour.is_some());
        a.s.act(a.card, true);
        a.show()?;
        a.w.wash_under(&a.s, &a.covers)?;
        assert_eq!(a.w.washed, None, "a page is open");
        a.s.sheet = None;
        a.show()?;
        // The pointer rests where the cover comes back to.
        assert_eq!(a.w.unless_away(Some(a.card)), None);
        a.watch(1200)?;
        a.w.wash_under(&a.s, &a.covers)?;
        assert_eq!((a.w.hover, a.w.washed), (Some(a.card), colour));
        Ok(())
    }
    /// Hidden while the sheet is up: its card is gone, so the cover stays with the sheet.
    #[test]
    fn a_hidden_games_cover_has_no_way_back_and_play_ends_the_flight() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut a = Scene::new(&ui)?;
        let card = a.card;
        a.s.act(card, true);
        a.show()?;
        assert!(a.w.away(card));
        assert_eq!(a.w.unless_away(Some(card)), None);
        a.s.act(ui::HIDE, false);
        a.show()?;
        assert!(!a.w.away(card), "no card to wait for");
        a.s.sheet = None;
        a.show()?;
        assert!(a.s.flying.is_none(), "no way back");
        // Play in the sheet: one cover, at home, before the card hops.
        let mut b = Scene::new(&ui)?;
        b.s.act(card, true);
        b.show()?;
        assert!(matches!(b.s.act(ui::PLAY_NOW, false), Effect::Launch(_)));
        b.w.end_flight(&mut b.s, true)?;
        b.show()?;
        let end = *b.watch(500)?.last().ok_or("no frame")?;
        assert!(b.s.flying.is_none() && end[3] > 200., "{end:?}");
        Ok(())
    }
}
