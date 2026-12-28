//! A widget turns over to show its back, where its own options live: its size, what it shows
//! and Remove. One is over at a time. The back is drawn only while it can be seen, and so is
//! the front: both exist only during the turn, which the compositor runs alone.
use super::*;

/// Layer keys of the back, clear of every widget's own.
const BASE: usize = 1 << 51;
pub(super) const FACES: [usize; 2] = [BASE, BASE + 1];
pub(super) const DONE: usize = BASE + 2;
const SIZE: usize = BASE + 3;
const ITEM: usize = BASE + 6;
/// "Remove Widget" in `pop::EDIT` (`Board::widget_row`).
const REMOVE_ROW: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Asked to turn: the next tick draws both sides and starts it.
    Asked,
    Turning,
    /// It has landed: the next tick drops the side nobody sees.
    Landed,
    Rest,
}
/// One widget's turn: which side it goes to and how far that is.
pub(super) struct Flip {
    pub index: usize,
    pub over: bool,
    step: Step,
    done: Option<Done>,
}
impl Flip {
    fn new(index: usize) -> Self {
        Self {
            index,
            over: true,
            step: Step::Asked,
            done: None,
        }
    }
    /// Go to that side, also from the middle of a turn.
    fn ask(&mut self, over: bool) {
        if self.over != over {
            self.over = over;
            self.step = Step::Asked;
        }
    }
    /// Does it need drawing? `landed`: its animation has ended.
    fn due(&mut self, landed: bool) -> bool {
        if self.step == Step::Turning && landed {
            self.step = Step::Landed;
        }
        matches!(self.step, Step::Asked | Step::Landed)
    }
    /// It was drawn (and set off, if asked). True: it lies on its front again, all is done.
    fn drawn(&mut self) -> bool {
        self.step = match self.step {
            Step::Asked => Step::Turning,
            Step::Landed => Step::Rest,
            step => step,
        };
        self.step == Step::Rest && !self.over
    }
    /// Is the front drawn, and the back?
    fn sides(&self) -> [bool; 2] {
        match self.step {
            Step::Asked | Step::Turning => [true; 2],
            Step::Landed | Step::Rest => [!self.over, self.over],
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Do {
    /// A row of the widget's own part of the menu (`pop::extra_rows`).
    Extra(usize),
    Twelve(bool),
    Week(bool),
    Photo,
    Remove,
}
/// What a back offers besides the sizes: label, on now, what it does.
fn items(k: usize, d: &Data, second: bool) -> Vec<(&'static str, bool, Do)> {
    let mut all = match k {
        1 => vec![
            ("My Location", false, Do::Extra(0)),
            ("City…", false, Do::Extra(1)),
            ("Second City…", false, Do::Extra(2)),
            (
                if d.hourly { "Show Days" } else { "Show Hours" },
                false,
                Do::Extra(3),
            ),
        ],
        2 => vec![
            ("12-hour", d.twelve, Do::Twelve(true)),
            ("24-hour", !d.twelve, Do::Twelve(false)),
        ],
        5 => vec![
            ("Today", !d.usage.week, Do::Week(false)),
            ("Week", d.usage.week, Do::Week(true)),
        ],
        6 => vec![("Choose Photo…", false, Do::Photo)],
        7 => {
            let downloads = !d.desktop_only && d.stack == Some("Downloads");
            vec![
                ("Desktop", d.desktop_only, Do::Extra(2)),
                ("Downloads", downloads, Do::Extra(3)),
                ("All Piles", !d.desktop_only && !downloads, Do::Extra(4)),
                ("Shortcuts", second, Do::Extra(1)),
            ]
        }
        8 => vec![("New Reminder…", false, Do::Extra(0))],
        _ => vec![],
    };
    if k == 1 && second {
        all.push(("Remove City 2", false, Do::Extra(4)));
    }
    all.push(("Remove", false, Do::Remove));
    all
}
fn pill(ui: &Ui, name: &str, [w, h]: [u32; 2], id: usize, fill: Option<u32>) -> Result<Node> {
    let ink = if fill.is_some() { u32::MAX } else { WHITE };
    let label = text(ui, name, 12., w - 8, ink)?.keyed(id + (1 << 50));
    let (lw, lh) = label.size();
    let plain = if light() {
        0x18152336
    } else {
        thin(0x25ffffff)
    };
    let at = (w.saturating_sub(lw) / 2, h.saturating_sub(lh) / 2);
    Ok(rect(w, h, fill.unwrap_or(plain), h as f32 / 2.)?
        .keyed(id)
        .with_children(vec![(at.0, at.1, label)])?)
}
/// The other side of the card, in the card's own colour.
fn back(ui: &Ui, t: Tile, d: &Data, second: bool) -> Result<Node> {
    const ON: u32 = 0xff1667c6;
    let [w, h] = t.extent().map(|v| v as u32);
    // The weather's card has no fill of its own: its sky paints it.
    let fill = match backdrop(t.kind) {
        clear if clear >> 24 == 0 => clear | 0xe600_0000,
        fill => fill,
    };
    let button = |label: &str, on: bool, w, h, id, fill: Option<u32>| -> Result<Node> {
        let name = match (id, on) {
            (DONE, _) => "Done, turn the widget back".into(),
            (_, true) => format!("{label}, on"),
            _ => label.to_string(),
        };
        Ok(pill(ui, label, [w, h], id, fill.or(on.then_some(ON)))?
            .accessible(&name, glass_ui::Role::Button))
    };
    // Five rows: the name, the sizes, and up to six options in pairs.
    const PAD: u32 = 12;
    const GAP: u32 = 4;
    let row = ((h - 20 - 4 * GAP) / 5).min(32);
    let y = |i: u32| 8 + i * (row + GAP);
    let name = text(ui, NAMES[t.kind], 15., w - 2 * PAD - 64, WHITE)?.keyed(BASE + 20);
    let mut parts = vec![
        (PAD + 2, y(0) + row.saturating_sub(name.size().1) / 2, name),
        (
            w - PAD - 56,
            y(0),
            button("Done", false, 56, row, DONE, None)?,
        ),
    ];
    let third = (w - 2 * PAD - 2 * GAP) / 3;
    for (i, name) in ["Small", "Medium", "Large"].into_iter().enumerate() {
        let x = PAD + i as u32 * (third + GAP);
        parts.push((
            x,
            y(1),
            button(name, t.size == i, third, row, SIZE + i, None)?,
        ));
    }
    let half = (w - 2 * PAD - GAP) / 2;
    for (i, (label, on, what)) in items(t.kind, d, second).into_iter().enumerate() {
        let at = i as u32;
        let red = (what == Do::Remove).then_some(0xffc9_3a48);
        parts.push((
            PAD + at % 2 * (half + GAP),
            y(2 + at / 2),
            button(label, on, half, row, ITEM + i, red)?,
        ));
    }
    Ok(rect(w, h, fill, 22.)?.with_children(parts)?)
}
/// The click targets of a back: its buttons, then the card itself (a click turns it over).
pub(super) fn targets(k: usize, d: &Data, second: bool) -> Vec<usize> {
    let n = items(k, d, second).len();
    std::iter::once(1)
        .chain([DONE, SIZE, SIZE + 1, SIZE + 2])
        .chain(ITEM..ITEM + n)
        .collect()
}
/// The widget's tree with the given sides (front, back).
pub(super) fn sides(
    ui: &Ui,
    t: Tile,
    d: &Data,
    a: &cue::Agenda,
    second: bool,
    [front, over]: [bool; 2],
) -> Result<Node> {
    if !over {
        return tile(ui, t, d, a, false, true);
    }
    let was = worn();
    wear(if t.kind == 0 { Tone::Light } else { Tone::Dark });
    let made = back(ui, t, d, second).and_then(|back| {
        let [w, h] = t.extent().map(|v| v as u32);
        Ok((back, glass(w, h, 1)?))
    });
    wear(was);
    let (back, plate) = made?;
    if front {
        Ok(tile(ui, t, d, a, false, true)?.faces(Some(FACES[0]), (FACES[1], back))?)
    } else {
        Ok(plate.faces(None, (FACES[1], back))?)
    }
}
impl Board<'_> {
    pub(super) fn flipped(&self, index: usize) -> bool {
        self.flips.iter().any(|f| f.index == index && f.over)
    }
    pub(super) fn sides(&self, index: usize) -> [bool; 2] {
        let flip = self.flips.iter().find(|f| f.index == index);
        flip.map_or([true, false], Flip::sides)
    }
    /// What `pop::extra_rows` and a back both ask about: a second city, or shortcuts shown.
    pub(super) fn second(&self, kind: usize) -> bool {
        if kind != 7 {
            return !self.data.snapshot.weather[1].is_empty();
        }
        (self.store.as_ref())
            .and_then(|dir| glass_core::Settings::open(dir, None).ok())
            .is_some_and(|s| matches!(s.get("stacks_shortcuts"), Some("1" | "on" | "true")))
    }
    /// Turn a widget over, or back if it lies on its back. Another one that is over turns back.
    pub(super) fn turn(&mut self, index: usize) {
        if self.edit || index >= self.tiles.len() {
            return;
        }
        let over = !self.flipped(index);
        for f in &mut self.flips {
            f.ask(over && f.index == index);
        }
        if over && !self.flipped(index) {
            self.flips.push(Flip::new(index));
        }
        self.flip_keys();
    }
    /// While a widget is over, a point-sized popup holds the keyboard for Escape: widgets
    /// themselves never take it. A click in an app ends that, and Escape is the app's again.
    /// shortcut: after a city or reminder field Escape waits for the next click on the back.
    fn flip_keys(&mut self) {
        let over = self.flips.iter().find(|f| f.over).map(|f| f.index);
        match over.and_then(|i| self.tiles.get(i)) {
            Some(t) if self.want.is_none() && !self.keys_held() => {
                self.want = Some((pop::Pop::Keys, self.area.pixel(*t)));
            }
            None if self.keys_held() => self.pop = None,
            _ => {}
        }
    }
    pub(super) fn keys_held(&self) -> bool {
        matches!(&self.pop, Some(p) if matches!(p.kind, pop::Pop::Keys))
    }
    /// Escape.
    pub(super) fn turn_back(&mut self) {
        for f in &mut self.flips {
            f.ask(false);
        }
        self.flip_keys();
    }
    /// Every widget on its front at once: hidden, edited, or the board is laid out anew.
    pub(super) fn front_now(&mut self) {
        self.pull_over();
        for f in std::mem::take(&mut self.flips) {
            if let Some(t) = self.tiles.get(f.index) {
                self.redraw[t.kind] = true;
            }
            // A turn cut short would leave the plate edge on, thin as a line.
            if let Some(s) = self.hosts.get_mut(f.index) {
                let _ = s.host.turn_over(1, FACES, false, STILL);
            }
        }
        if matches!(self.want, Some((pop::Pop::Keys, _))) {
            self.want = None;
        }
        self.flip_keys();
    }
    /// True when a widget has to be drawn for its turn.
    pub(super) fn flips_due(&mut self) -> bool {
        self.flips.iter_mut().fold(false, |any, f| {
            let landed = f.done.as_ref().is_none_or(Done::finished);
            f.due(landed) | any
        })
    }
    pub(super) fn flip_due(&self, index: usize) -> bool {
        (self.flips.iter())
            .any(|f| f.index == index && matches!(f.step, Step::Asked | Step::Landed))
    }
    pub(super) fn flip_left(&self) -> Option<Instant> {
        // A tile in the hand holds every redraw back: no wake for the turn until it is let go.
        if self.drag.is_some() {
            return None;
        }
        let left = |f: &Flip| f.done.as_ref().map(|d| Instant::now() + d.left());
        (self.flips.iter().filter(|f| f.step == Step::Turning))
            .filter_map(left)
            .min()
    }
    /// The trees with these sides are up: set the turns off, and clear those that are over.
    pub(super) fn flips_drawn(&mut self, motion: Motion) -> Result<()> {
        for f in &mut self.flips {
            if f.step == Step::Asked
                && let Some(s) = self.hosts.get_mut(f.index)
            {
                let over = f.over;
                let turn = s.host.batched(|h| h.turn_over(1, FACES, over, motion))?;
                f.done = Some(turn);
            }
        }
        self.flips.retain_mut(|f| !f.drawn());
        Ok(())
    }
    /// An event on a widget that lies on its back. False: the board handles it as usual (moving
    /// it, its menu).
    pub(super) fn back_event(&mut self, index: usize, e: &Event) -> bool {
        let id = match *e {
            Event::Activate(id) => id,
            Event::Drag(..) | Event::Release(_) | Event::Cancel | Event::Context(_) => {
                return false;
            }
            // The front's hover light must know when the pointer left the back.
            Event::Hover(key) => {
                self.hovered = key.map(|_| index);
                return true;
            }
            _ => return true,
        };
        let kind = self.tiles[index].kind;
        let (links, extra) = (pop::links(kind).len(), self.extra(kind, None).len());
        let row = match id {
            1 | DONE => {
                self.turn(index);
                return true;
            }
            SIZE..ITEM => Some(links + extra + id - SIZE),
            _ => match (id.checked_sub(ITEM))
                .and_then(|i| items(kind, &self.data, self.second(kind)).get(i).copied())
                .map(|v| v.2)
            {
                Some(Do::Extra(row)) => Some(links + row),
                Some(Do::Remove) => Some(links + extra + REMOVE_ROW),
                Some(Do::Twelve(on)) => {
                    self.data.twelve = on;
                    None
                }
                Some(Do::Week(on)) => {
                    self.data.usage.week = on;
                    None
                }
                Some(Do::Photo) => {
                    self.choose_photo(index);
                    None
                }
                None => return true,
            },
        };
        self.redraw[kind] = true;
        if let Some(row) = row {
            self.widget_row(index, row, None, extra);
        }
        self.flip_keys();
        true
    }
}
const STILL: Motion = Motion {
    preset: Preset::Default,
    fade: false,
    live: false,
    instant: true,
    speed: 1.,
};
#[cfg(test)]
mod tests {
    use super::*;
    const LIVE: Motion = Motion {
        live: true,
        instant: false,
        ..STILL
    };
    #[test]
    fn a_turn_draws_both_sides_only_while_it_runs() {
        let mut f = Flip::new(0);
        assert!(f.due(false) && f.sides() == [true, true]);
        assert!(!f.drawn());
        assert!(!f.due(false) && f.sides() == [true, true]);
        // Landed: the front goes, once.
        assert!(f.due(true) && f.sides() == [false, true]);
        assert!(!f.drawn() && !f.due(true));
        assert_eq!(f.sides(), [false, true]);
        // Asked twice for the same side: nothing.
        f.ask(true);
        assert!(!f.due(true));
        // Back, and turned round half way: it never lands on the wrong side.
        f.ask(false);
        assert!(f.due(false) && !f.drawn() && f.sides() == [true, true]);
        f.ask(true);
        assert!(f.due(false) && !f.drawn());
        assert!(f.due(true) && f.sides() == [false, true] && !f.drawn());
        f.ask(false);
        assert!(!f.drawn() && f.due(true) && f.sides() == [true, false]);
        assert!(f.drawn(), "on its front: nothing left of the turn");
    }
    fn parts(n: &Node, at: [u32; 2], out: &mut Vec<(usize, [u32; 4])>) {
        for c in n.children() {
            if let Some(k) = c.key()
                && let Some([x, y, w, h]) = n.rect_of(k)
                && (DONE..BASE + 20).contains(&k)
            {
                out.push((k, [at[0] + x, at[1] + y, w, h]));
            }
        }
    }
    #[test]
    fn every_back_fits_and_every_button_answers() -> Result<()> {
        let ui = Ui::new_proof()?;
        let d = Data::fixture();
        let a = cue::Agenda::default();
        for kind in 0..NAMES.len() {
            for size in 0..3 {
                let t = Tile {
                    kind,
                    size,
                    x: 0,
                    y: 0,
                };
                let [w, h] = t.extent().map(|v| v as u32);
                let tree = sides(&ui, t, &d, &a, true, [false, true])?;
                let keys = targets(kind, &d, true);
                let mut all = vec![];
                parts(&tree.children()[0], [0, 0], &mut all);
                assert_eq!(all.len() + 1, keys.len(), "{kind}");
                for (i, (key, [x, y, bw, bh])) in all.iter().enumerate() {
                    assert!(x + bw + 12 <= w && y + bh + 8 <= h, "{kind} {size}");
                    let middle = ((x + bw / 2) as i32, (y + bh / 2) as i32);
                    assert_eq!(tree.hit(middle.0, middle.1, &keys), Some(*key));
                    for (_, [ox, oy, ow, oh]) in &all[i + 1..] {
                        let apart =
                            x + bw <= *ox || ox + ow <= *x || y + bh <= *oy || oy + oh <= *y;
                        assert!(apart, "{kind} {size}: two buttons meet");
                    }
                }
                // Beside the buttons is the card itself.
                assert_eq!(tree.hit(4, h as i32 / 2, &keys), Some(1));
                // No word is cut short.
                let room = (w - 28) / 2 - 8;
                for (label, ..) in items(kind, &d, true) {
                    assert!(
                        text(&ui, label, 12., 400, WHITE)?.size().0 <= room,
                        "{label}"
                    );
                }
                // Both sides live in one tree: no key is used twice.
                ui.host(
                    Kind::Bar,
                    &sides(&ui, t, &d, &a, true, [true, true])?,
                    100,
                    false,
                )?;
            }
        }
        Ok(())
    }
    #[test]
    fn a_back_has_the_same_options_as_the_menu_and_goes_back() -> Result<()> {
        let a = cue::Agenda::default();
        let mut b = Board::new(false, &Options::default())?;
        let i = b.tiles.iter().position(|t| t.kind == 1).ok_or("weather")?;
        // The menu's row turns it over; another widget's turn sends it back.
        b.widget_row(i, pop::links(1).len() + 4 + 3, None, 4);
        assert!(b.flipped(i) && matches!(b.want, Some((pop::Pop::Keys, _))));
        let other = usize::from(i == 0);
        b.turn(other);
        assert!(b.flipped(other) && !b.flipped(i) && b.flips.len() == 2);
        b.turn(i);
        assert!(b.flipped(i) && !b.flipped(other));
        // Its buttons: a size, the hours, a city field.
        let hourly = b.data.hourly;
        let press = |b: &mut Board, what| {
            let all = items(1, &b.data, b.second(1));
            let n = all.iter().position(|v| v.2 == what).expect("button");
            b.event(i, Event::Activate(ITEM + n), &a);
        };
        press(&mut b, Do::Extra(3));
        assert!(b.data.hourly != hourly && b.flipped(i));
        b.event(i, Event::Activate(SIZE + 1), &a);
        assert!(b.tiles[i].size == 1 && b.flipped(i));
        b.want = None;
        press(&mut b, Do::Extra(1));
        assert!(matches!(b.want, Some((pop::Pop::City { slot: 0, .. }, _))));
        // The pointer leaves while the back is up: the front comes back without its hover light.
        b.hovered = Some(i);
        b.event(i, Event::Hover(None), &a);
        assert!(b.hovered.is_none());
        // The front's own targets are out of reach, a second click turns it back.
        b.event(i, Event::Activate(240), &a);
        assert!(b.data.selected_day.is_none());
        b.event(i, Event::Activate(1), &a);
        assert!(!b.flipped(i));
        // My Location: the front comes back, where its answer shows.
        b.turn(i);
        assert!(b.data.sample, "no real lookup");
        press(&mut b, Do::Extra(0));
        assert!(!b.flipped(i));
        // Escape: also from the middle of a turn.
        b.turn(i);
        b.turn_back();
        assert!(b.flips.iter().all(|f| !f.over));
        // Remove takes the widget away and leaves nothing turned.
        b.turn(i);
        let n = b.tiles.len();
        press(&mut b, Do::Remove);
        assert!(b.tiles.len() == n - 1 && b.flips.is_empty());
        // Not while the board is being edited.
        b.edit = true;
        b.turn(0);
        assert!(b.flips.is_empty());
        Ok(())
    }
    /// Hidden windows only: a real widget half way over, on its back, and cut short.
    #[test]
    fn a_widget_turns_over_and_a_game_puts_it_flat() -> Result<()> {
        let ui = Ui::new_proof()?;
        let a = cue::Agenda::default();
        let mut b = Board::new(false, &Options::default())?;
        b.tiles.truncate(1);
        b.tiles[0].kind = 10;
        let t = b.tiles[0];
        b.hosts.push(Surface {
            host: ui.host(
                Kind::Bar,
                &tile(&ui, t, &b.data, &a, false, true)?,
                100,
                false,
            )?,
            input: Input::default(),
            keys: vec![1],
        });
        let [w, h] = t.extent().map(|v| v as usize);
        let mut at = glass_ui::diagnostics::Observer::proof(&b.hosts[0].host)?;
        // Solid pixels of the middle row, and the height of the left and right edge.
        // (A still picture sends no new frame: the last one stands.)
        let mut seen = [0; 3];
        let mut look = |host: &Host, ms: u64| -> Result<[usize; 3]> {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                Input::wait(host, Duration::from_millis(3))?;
                at.inspect_fixture(None, |fw, fh, px| {
                    let on = |x: usize, y: usize| px[(y * fw as usize + x) * 4 + 3] > 128;
                    let row: Vec<_> = (0..fw as usize).filter(|&x| on(x, h / 2)).collect();
                    let tall = |x: usize| (0..fh as usize).filter(|&y| on(x, y)).count();
                    if let (Some(&l), Some(&r)) = (row.first(), row.last()) {
                        // Past the round corners.
                        let inner = (r - l) / 4;
                        seen = [row.len(), tall(l + inner), tall(r - inner)];
                    }
                })?;
            }
            Ok(seen)
        };
        let flat = look(&b.hosts[0].host, 200)?;
        assert!(flat[0] >= w - 2, "{flat:?}");
        // One pass of `tick` for this widget, without putting it on the desktop.
        fn pass<'a>(b: &mut Board<'a>, ui: &'a Ui, a: &cue::Agenda) -> Result<()> {
            b.flips_due();
            if b.flip_due(0) {
                let n = sides(ui, b.tiles[0], &b.data, a, false, b.sides(0))?;
                b.hosts[0].host.animate_tree(n, LIVE)?;
                b.flips_drawn(LIVE)?;
            }
            Ok(())
        }
        assert!(b.hosts[0].host.layer(FACES[1]).is_err(), "no back yet");
        b.turn(0);
        pass(&mut b, &ui, &a)?;
        assert!(b.flip_left().is_some());
        let mut half = flat;
        while !b.flips_due() {
            let seen = look(&b.hosts[0].host, 8)?;
            if seen[0] < half[0] {
                half = seen;
            }
        }
        eprintln!("narrowest {half:?} of {flat:?}");
        assert!(half[0] < w * 3 / 4, "{half:?}");
        pass(&mut b, &ui, &a)?;
        let host = &b.hosts[0].host;
        assert!(host.layer(FACES[0]).is_err() && host.layer(21).is_err());
        assert!(host.layer(DONE).is_ok() && b.flip_left().is_none());
        assert_eq!(look(host, 200)?, flat, "flat on its back");
        // A game starts in the middle of the way back.
        b.turn(0);
        pass(&mut b, &ui, &a)?;
        look(&b.hosts[0].host, 60)?;
        b.front_now();
        assert!(b.flips.is_empty() && b.redraw[10]);
        assert_eq!(look(&b.hosts[0].host, 200)?, flat, "not edge on");
        let n = tile(&ui, t, &b.data, &a, false, true)?;
        b.hosts[0].host.animate_tree(n, LIVE)?;
        assert!(b.hosts[0].host.layer(FACES[1]).is_err());
        assert_eq!(look(&b.hosts[0].host, 200)?, flat);
        Ok(())
    }
}
