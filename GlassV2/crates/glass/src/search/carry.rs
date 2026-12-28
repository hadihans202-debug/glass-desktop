//! A file dragged out of the list: its row lifts into a small glass card that follows the
//! pointer, Spotlight slides out of the way while the drag is on and comes back if it is called
//! off. Windows holds this thread for the drag; it calls `Stage::follow` after every move.
use super::*;
use glass_ui::{Done, Host, Transform};

/// Spotlight on its way out. It shrinks as it rises, so its window's edge never cuts it.
const AWAY: Appear = Appear {
    ms: 180.,
    delay: 0.,
    offset: [0., -26.],
    scale: 0.9,
    curve: Curve::Leave,
};
const RETURNS: Appear = Appear {
    ms: 260.,
    curve: Curve::Enter,
    ..AWAY
};
const LIFTS: Appear = Appear {
    ms: 160.,
    scale: 0.92,
    ..Appear::ENTER
};
/// Let go over an app: it sinks in there.
const LANDS: Appear = Appear {
    ms: 160.,
    scale: 0.8,
    ..Appear::EXIT
};
/// Called off: it flies home first and fades over its row.
const HOME: Appear = Appear {
    ms: 130.,
    delay: 150.,
    ..Appear::EXIT
};
const ROOT: usize = 1;
const GROUP: usize = 2;
const LOOK: usize = 3;
const PLATE: usize = 4;
const CARD_W: u32 = 248;
const CARD_H: u32 = 56;
/// From the pointer to the card, and from the card to the edge of the screens.
const GAP: f32 = 16.;
const EDGE: f32 = 8.;

/// What a drag moves on the screen.
pub(super) trait Stage {
    /// The drag has begun: the card rises, the panel starts to go.
    fn lift(&mut self) -> Result<()>;
    /// The panel is out of sight.
    fn away(&self) -> bool;
    /// Takes the panel's window from under the pointer, so that what lies there is dropped on.
    fn hide(&mut self) -> Result<()>;
    fn follow(&mut self) -> Result<()>;
    fn back(&mut self, hidden: bool) -> Result<()>;
    fn land(&mut self, hidden: bool) -> Result<()>;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    /// There was nothing to drag (the file is gone).
    Never,
    Back,
    Dropped,
}
/// Runs `drag`, which blocks, calls its argument after every move and says whether some app took
/// the file. A picture that fails never stops the drag.
pub(super) fn carry(
    stage: &mut impl Stage,
    drag: impl FnOnce(&mut dyn FnMut()) -> bool,
) -> Result<End> {
    let (mut lifted, mut hidden, mut state) = (false, false, Ok(()));
    let dropped = drag(&mut || {
        let mut step = || -> Result<()> {
            if !std::mem::replace(&mut lifted, true) {
                stage.lift()?;
            }
            if !hidden && stage.away() {
                hidden = true;
                stage.hide()?;
            }
            stage.follow()
        };
        if state.is_ok() {
            state = step();
        }
    });
    if !lifted {
        return Ok(End::Never);
    }
    let end = if dropped {
        stage.land(hidden).map(|()| End::Dropped)
    } else {
        stage.back(hidden).map(|()| End::Back)
    }?;
    state.map(|()| end)
}
/// The row being carried, as the card shows it.
pub(super) struct Load {
    pub(super) name: String,
    pub(super) sign: char,
    pub(super) picture: Option<glass_sys::pilot_data::Image>,
}
/// Where the card stands for a pointer at `p`: below right of it, inside `room` (all in DIP).
fn place(p: [f32; 2], room: [u32; 2]) -> [f32; 2] {
    let axis = |i: usize, size: u32| {
        (p[i] + GAP)
            .min(room[i] as f32 - EDGE - size as f32)
            .max(EDGE)
    };
    [axis(0, CARD_W), axis(1, CARD_H)]
}
fn draw_card(ui: &Ui, t: &Theme, [w, h]: [u32; 2], load: &Load) -> Result<Node> {
    let mut parts = vec![];
    match &load.picture {
        Some(img) => {
            let k = (40. / img.width as f32).min(40. / img.height as f32);
            let side = |v: u32| (v as f32 * k).round().max(1.) as u32;
            let (w, h) = (side(img.width), side(img.height));
            let picture = Node::leaf(
                w,
                h,
                Paint::Image {
                    width: img.width,
                    height: img.height,
                    bgra: img.pixels.clone(),
                },
            )?;
            parts.push((30 - w / 2, CARD_H / 2 - h / 2, picture));
        }
        None => {
            let sign = ui.symbol(load.sign, 24., t.ink)?;
            let (w, h) = sign.size();
            parts.push((30 - w / 2, CARD_H / 2 - h / 2, sign));
        }
    }
    let name = ui.label(&load.name, 14., 600, CARD_W - 72, false, t.ink)?;
    let note = ui.label("Drop it to copy", 12., 500, CARD_W - 72, false, t.muted)?;
    parts.push((58, 9, name));
    parts.push((58, 30, note));
    let plate = rect(CARD_W, CARD_H, 16., t.tint())?
        .material(Material {
            active: true,
            wash: t.wash,
            squircle: true,
            frosted: t.frosted,
        })
        .keyed(PLATE)
        .with_children(parts)?;
    let layer = |key: usize, child: Node| -> Result<Node> {
        Ok(Node::leaf(CARD_W, CARD_H, Paint::Empty)?
            .keyed(key)
            .entering(Appear::NONE)
            .with_children(vec![(0, 0, child)])?)
    };
    let group = layer(GROUP, layer(LOOK, plate)?)?;
    Ok(Node::leaf(w, h, Paint::Empty)?
        .keyed(ROOT)
        .transparent()
        .with_children(vec![(0, 0, group)])?)
}
/// The card on its own clear window over all screens, which every click and drop goes through.
pub(super) struct Card<'u> {
    follow: Transform,
    host: Host<'u>,
    /// The window's corner on the screen, its size (DIP), and its row's place in it (pixels).
    corner: [i32; 2],
    room: [u32; 2],
    row: [f32; 2],
    done: Option<Done>,
}
impl<'u> Card<'u> {
    // shortcut: with two screens of unlike scale the card has one size on both; give each its
    // own window if that is ever seen.
    fn new(ui: &'u Ui, t: &Theme, load: &Load, row: [i32; 2], m: Motion) -> Result<Self> {
        let [x, y, w, h] = shell::screens();
        let size = |scale: f32| [w, h].map(|v| (v as f32 / scale).ceil() as u32);
        let mut room = size(preview::display().percent as f32 / 100.);
        let was = glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
        let made = draw_card(ui, t, room, load)
            .and_then(|tree| Ok(ui.host(Kind::Overlay, &tree, 0, false)?));
        glass_sys::tint::draw_as(was);
        let mut host = made?;
        host.place([x, y], 0., 0)?;
        host.sync_dpi()?;
        if size(host.scale()) != room {
            room = size(host.scale());
            host.set_tree(draw_card(ui, t, room, load)?)?;
        }
        let row = [(row[0] - x) as f32, (row[1] - y) as f32];
        let mut follow = Transform::new(host.layer(GROUP)?)?;
        follow.target(row, [1.; 2], Motion { instant: true, ..m })?;
        host.show_inactive()?;
        // What lies behind it changes all the time: live glass, no still picture.
        host.clear_lens();
        host.transition(LOOK, LIFTS, false, m)?;
        Ok(Self {
            follow,
            host,
            corner: [x, y],
            room,
            row,
            done: None,
        })
    }
    fn to(&mut self, at: [i32; 2], m: Motion) -> Result<()> {
        let scale = self.host.scale();
        let p = [0, 1].map(|i| (at[i] - self.corner[i]) as f32 / scale);
        let to = place(p, self.room).map(|v| v * scale);
        Ok(self.follow.target(to, [1.; 2], m)?)
    }
    fn leave(&mut self, how: Appear, m: Motion) -> Result<()> {
        self.done = Some(self.host.batched(|h| h.transition(LOOK, how, true, m))?);
        Ok(())
    }
    /// How long it is still on its way out.
    pub(super) fn left(&self) -> Duration {
        (self.done.as_ref())
            .filter(|d| !d.finished())
            .map_or(Duration::ZERO, Done::left)
    }
    pub(super) fn settle(mut self, host: &mut Host, input: &mut Input) -> Result<()> {
        match self.done.take() {
            Some(done) => crate::settle(host, input, done),
            None => Ok(()),
        }
    }
    pub(super) fn gone(&self) -> bool {
        self.done.as_ref().is_none_or(Done::finished)
    }
}
/// The live screen: Spotlight's window and the card.
pub(super) struct Live<'a, 'u> {
    pub(super) ui: &'u Ui,
    pub(super) t: &'a Theme,
    pub(super) m: Motion,
    pub(super) host: &'a mut Host<'u>,
    pub(super) load: Load,
    /// The row's layers, and where it lies on the screen.
    pub(super) row: [usize; 2],
    pub(super) at: [i32; 2],
    pub(super) card: Option<Card<'u>>,
    pub(super) sliding: Option<Done>,
}
impl Live<'_, '_> {
    fn quick(&self) -> Motion {
        Motion {
            preset: Preset::Press,
            ..self.m
        }
    }
    /// The row in the list, under its card: not there twice.
    fn row_shows(&self, on: bool) -> Result<()> {
        let (to, ms) = if on { (1., 240.) } else { (0., 90.) };
        for id in self.row {
            self.host.ease(id, "Opacity", to, ms, Curve::Out, self.m)?;
        }
        Ok(())
    }
}
impl Stage for Live<'_, '_> {
    fn lift(&mut self) -> Result<()> {
        // Without a card (screens wider than a window can be) the drag still works.
        self.card = Card::new(self.ui, self.t, &self.load, self.at, self.quick()).ok();
        self.row_shows(false)?;
        let m = self.m;
        self.sliding = Some(self.host.batched(|h| h.transition(HEAD, AWAY, true, m))?);
        Ok(())
    }
    fn away(&self) -> bool {
        self.sliding.as_ref().is_some_and(Done::finished)
    }
    fn hide(&mut self) -> Result<()> {
        self.host.park();
        // Nor does its window take the drop, should Windows still find it there.
        Ok(self.host.hit_area(&[[0, 0, 1, 1]])?)
    }
    fn follow(&mut self) -> Result<()> {
        let m = self.quick();
        if let (Some(card), Some((at, _))) = (&mut self.card, shell::pointer()) {
            card.to(at, m)?;
        }
        Ok(())
    }
    fn back(&mut self, hidden: bool) -> Result<()> {
        if hidden {
            // The first loan still knows which app had the front before Spotlight, and gives it
            // back in the end; this one only puts the window up again.
            self.host.hit_area(&[])?;
            std::mem::forget(self.host.show_menu()?);
        }
        self.host.transition(HEAD, RETURNS, false, self.m)?;
        self.row_shows(true)?;
        let m = Motion {
            preset: Preset::Smooth,
            ..self.m
        };
        if let Some(card) = &mut self.card {
            card.follow.target(card.row, [1.; 2], m)?;
            card.leave(HOME, m)?;
        }
        Ok(())
    }
    fn land(&mut self, _: bool) -> Result<()> {
        let m = self.m;
        if let Some(card) = &mut self.card {
            card.leave(LANDS, m)?;
        }
        Ok(())
    }
}
/// After a drop: the panel is out of sight for good, and its layers stand as they did.
pub(super) fn put_away(
    host: &mut Host,
    input: &mut Input,
    sliding: Option<Done>,
    m: Motion,
) -> Result<()> {
    if let Some(done) = sliding {
        crate::settle(host, input, done)?;
    }
    host.park();
    host.hit_area(&[])?;
    Ok(host.transition(HEAD, Appear::NONE, false, m)?)
}
impl State {
    /// The file or folder of the row at `slot`, to be dragged: its path and its card.
    pub(super) fn load(&mut self, slot: usize) -> Option<(PathBuf, Load)> {
        if self.menu.is_some() || self.task.is_some() {
            return None;
        }
        let i = self.meant(slot)?;
        let row = self.rows.get(i)?;
        let Target::Local(shell::Hit::Item { path, .. }) = &row.target else {
            return None;
        };
        let load = Load {
            name: row.title.clone(),
            sign: row.icon(),
            picture: (self.picture.clone()).filter(|_| self.file() == Some(path.as_path())),
        };
        let path = path.clone();
        self.pick = i;
        Some((path, load))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake {
        said: Vec<&'static str>,
        /// The panel needs so many moves to be away.
        slide: std::cell::Cell<u32>,
        fails: bool,
    }
    impl Stage for Fake {
        fn lift(&mut self) -> Result<()> {
            self.said.push("lift");
            if self.fails {
                return Err("no card".into());
            }
            Ok(())
        }
        fn away(&self) -> bool {
            let left = self.slide.get();
            self.slide.set(left.saturating_sub(1));
            left == 0
        }
        fn hide(&mut self) -> Result<()> {
            self.said.push("hide");
            Ok(())
        }
        fn follow(&mut self) -> Result<()> {
            self.said.push("follow");
            Ok(())
        }
        fn back(&mut self, hidden: bool) -> Result<()> {
            self.said.push(if hidden { "back" } else { "turn round" });
            Ok(())
        }
        fn land(&mut self, _: bool) -> Result<()> {
            self.said.push("land");
            Ok(())
        }
    }
    fn run(slide: u32, moves: u32, dropped: bool) -> (End, Vec<&'static str>) {
        let mut stage = Fake {
            slide: slide.into(),
            ..Default::default()
        };
        let end = carry(&mut stage, |moved| {
            (0..moves).for_each(|_| moved());
            dropped
        });
        (end.expect("no error"), stage.said)
    }
    #[test]
    fn the_panel_goes_once_and_comes_back_only_when_the_drag_is_called_off() {
        assert_eq!(
            run(1, 3, true),
            (
                End::Dropped,
                vec!["lift", "follow", "hide", "follow", "follow", "land"]
            )
        );
        assert_eq!(
            run(1, 2, false),
            (End::Back, vec!["lift", "follow", "hide", "follow", "back"])
        );
        // Called off while it still slides: it was never hidden.
        assert_eq!(
            run(9, 1, false),
            (End::Back, vec!["lift", "follow", "turn round"])
        );
        // The file is gone: nothing moved at all.
        assert_eq!(run(0, 0, false), (End::Never, vec![]));
    }
    #[test]
    fn a_picture_that_fails_still_brings_the_panel_back() {
        let mut stage = Fake {
            fails: true,
            ..Default::default()
        };
        let end = carry(&mut stage, |moved| {
            moved();
            moved();
            false
        });
        assert!(end.is_err());
        assert_eq!(stage.said, ["lift", "turn round"]);
    }
    #[test]
    fn only_files_and_folders_can_be_dragged() {
        let mut s = sample();
        typed(&mut s, "studio");
        s.accept(Found::Hits(s.revision, shell::find("studio", 0, true)));
        for i in 0..s.rows.len() {
            let slot = s.slot(i);
            let file = matches!(s.rows[i].target, Target::Local(shell::Hit::Item { .. }));
            let load = s.load(slot);
            assert_eq!(load.is_some(), file, "{i}");
            if let Some((path, load)) = load {
                assert_eq!(path.file_name(), Some(load.name.as_ref()));
                assert_eq!(s.pick, i);
            }
        }
    }
    #[test]
    fn the_card_stays_on_the_screen() {
        let room = [1440, 900];
        assert_eq!(place([100., 100.], room), [116., 116.]);
        for p in [[0., 0.], [1439., 899.], [-50., 2000.]] {
            let [x, y] = place(p, room);
            assert!(x >= EDGE && x + CARD_W as f32 + EDGE <= 1440.);
            assert!(y >= EDGE && y + CARD_H as f32 + EDGE <= 900.);
        }
    }
    /// Hidden windows: the card in both themes, and the panel sliding away and back inside its
    /// own window.
    #[test]
    fn the_card_and_the_panels_way_out_and_back() -> Result<()> {
        let ui = Ui::new_proof()?;
        let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
        for (name, bg) in [("dark", 0x182233), ("light", 0xe8ecf4)] {
            let t = Theme::new(bg, 0, false);
            for (kind, picture) in [("file", None), ("picture", Some(sample_image()))] {
                let load = Load {
                    name: "Studio lighting, the second and last version.png".into(),
                    sign: '\u{e8a5}',
                    picture,
                };
                // As wide as the panel: `film` checks that.
                let tree = draw_card(&ui, &t, [W, 80], &load)?;
                let host = ui.host(Kind::Overlay, &tree, 100, false)?;
                let mut o = Observer::proof(&host)?;
                host.transition(LOOK, LIFTS, false, m)?;
                let frames = film(&mut o, 400, &format!("carry-{kind}-{name}"))?;
                assert!(!frames.is_empty());
            }
            let mut s = sample();
            typed(&mut s, "studio");
            let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
            follow_bar(&host)?;
            let mut o = Observer::proof(&host)?;
            film(&mut o, 300, "carry-panel")?;
            let solid = |px: &[u8]| -> usize { px.chunks(4).filter(|p| p[3] > 40).count() };
            let out = host.batched(|h| h.transition(HEAD, AWAY, true, m));
            let mut way = film(&mut o, 100, &format!("carry-away-{name}"))?;
            way.append(&mut film(&mut o, 400, "carry-gone")?);
            let out = (out?, way);
            assert!(out.0.finished(), "the batch says when it is away");
            assert_eq!(solid(out.1.last().ok_or("a frame")?), 0);
            // While it can still be seen, no edge of its window cuts it: the outer line is clear.
            let mid = out.1.iter().filter(|px| solid(px) > 0).nth(6);
            if let Some(px) = mid {
                let top = px[..(W * 4) as usize].chunks(4).filter(|p| p[3] > 60);
                assert_eq!(top.count(), 0, "cut at the top");
            }
            host.transition(HEAD, RETURNS, false, m)?;
            let back = film(&mut o, 600, &format!("carry-back-{name}"))?;
            assert!(solid(back.last().ok_or("a frame")?) > (W * H / 2) as usize);
        }
        Ok(())
    }
}
