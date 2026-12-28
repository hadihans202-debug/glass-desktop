//! Unit answers you can drag: the two numbers of "5 km to miles", the swap between them and
//! the slider under them, in the preview pane. The arithmetic is `spotlight::Conversion`.
use super::control;
use super::*;
use spotlight::Conversion;

/// The slider; `+ 1` to `+ 3` are its parts, `+ 8` the swap button.
pub(super) const CONV: usize = 1 << 47;
pub(super) const SWAP_UNITS: usize = CONV + 8;
/// The button's arrows: they turn half round with each swap.
pub(super) const SWAP_ARROWS: usize = CONV + 9;
const LEFT: u32 = 479;
const WIDE: u32 = 300;
const TOP_Y: u32 = 236;
/// A number's key goes with its unit, so the two trade places when swapped.
fn number_key(unit: &str) -> usize {
    content_key(CONV, 16, unit)
}
fn unit_key(side: usize, id: &str) -> usize {
    content_key(CONV, 17 + side, id)
}
/// The keys of the two numbers, the same however the units are called; never the same twice
/// ("5 m to meters").
fn number_keys(c: &Conversion) -> [usize; 2] {
    let [a, b] = c.ids();
    match a == b {
        true => [number_key(a), number_key(&format!("{b}2"))],
        false => [number_key(a), number_key(b)],
    }
}

impl State {
    /// The answer row of a conversion says both sides: "5 km = 3.11 miles".
    pub(super) fn conversion_row(&mut self, row: &mut Row) {
        self.conversion = spotlight::conversion(self.query.trim(), &self.currency, &self.rates);
        if let Some(c) = &self.conversion {
            row.title = c.title();
        }
    }
    /// The conversion of the picked row.
    pub(super) fn converting(&self) -> Option<&Conversion> {
        let row = self.rows.get(self.pick)?;
        (row.target == Target::Answer)
            .then_some(self.conversion.as_ref())
            .flatten()
    }
    /// The number the click or Enter copies: `side` 0 the first, else the second.
    pub(super) fn converted(&self, side: usize) -> Option<String> {
        let c = self.converting()?;
        Some(match side {
            0 => c.left(c.from),
            _ => c.right(c.from),
        })
    }
    /// The side whose number is the target `id`.
    pub(super) fn number_of(&self, id: usize) -> Option<usize> {
        let c = self.converting()?;
        number_keys(c).iter().position(|key| *key == id)
    }
    /// On their way past each other one number goes over the swap button, the other under it.
    pub(super) fn hop_numbers(&self, host: &glass_ui::Host, m: Motion) {
        let Some(c) = self.converting() else { return };
        // "5 m to meters": the two do not change places, so neither jumps.
        if c.ids()[0] == c.ids()[1] {
            return;
        }
        for (key, dy) in number_keys(c).into_iter().zip([-30., 30.]) {
            // (no numbers: the card left with this press)
            let _ = host.hop(key + CONV, dy, m);
        }
    }
    /// The slider under the pointer. True when a shown number changed.
    pub(super) fn drag_to(&mut self, x: f32) -> bool {
        let part = control::part_at(x, LEFT, WIDE);
        let pick = self.pick;
        let (Some(c), Some(row)) = (&mut self.conversion, self.rows.get_mut(pick)) else {
            return false;
        };
        let to = c.at(part);
        let same = c.left(to) == c.left(c.from);
        c.from = to;
        row.title = c.title();
        !same
    }
    /// Let go, or a key: the field says the new number, so Enter and history match the card.
    pub(super) fn commit(&mut self, to: Conversion) {
        self.query = to.query();
        self.caret = self.query.len();
        self.selected = false;
        self.update();
        // The slider keeps its ends while the number is well inside them.
        if let Some(c) = &mut self.conversion
            && (c.unit_a(), c.unit_b()) == (to.unit_a(), to.unit_b())
        {
            *c = to;
            // (`update` made the words from the rounded text)
            if let Some(row) = self.rows.get_mut(self.pick) {
                row.title = c.title();
            }
        }
        self.navigated = true;
    }
    /// Let go of the slider.
    pub(super) fn release_slider(&mut self) {
        if let Some(c) = &self.conversion {
            self.commit(c.with(c.from));
        }
    }
    /// Left and Right on the picked row, one step.
    pub(super) fn convert_step(&mut self, by: i32) -> bool {
        let Some(c) = self.converting() else {
            return false;
        };
        self.commit(c.with(c.nudged(by)));
        true
    }
    pub(super) fn swap_units(&mut self) {
        if let Some(to) = self.converting().and_then(Conversion::swapped) {
            self.commit(to);
        }
    }
    /// The card in the pane, in the window's places, and what takes clicks on it.
    pub(super) fn convert_card(
        &self,
        ui: &Ui,
        t: &Theme,
        targets: &mut Vec<usize>,
        areas: &mut Vec<(usize, [u32; 4])>,
    ) -> Result<Option<Vec<(u32, u32, Node)>>> {
        let (Some(c), Some(row)) = (self.converting(), self.rows.get(self.pick)) else {
            return Ok(None);
        };
        let label = |v: &str, z: f32, b: i32, w, argb| ui.label(v, z, b, w, false, argb);
        let mut out = vec![];
        let widest = c.widest();
        for (side, (unit, text)) in [(c.unit_a(), c.left(c.from)), (c.unit_b(), c.right(c.from))]
            .into_iter()
            .enumerate()
        {
            let x = 463 + side as u32 * 196;
            let wide = label(&widest[side], 30., 600, 136, t.ink)?
                .size()
                .0
                .min(136);
            let number = label(&text, 30., 600, 136, t.ink)?;
            let wide = wide.max(number.size().0);
            let number = number.fixed_width(wide, Align::Center)?;
            let id = number_keys(c)[side];
            let holder = Node::leaf(136, 44, Paint::Empty)?
                .keyed(id)
                .entering(SWAP)
                .leaving(QUICK)
                .accessible(&format!("Copy {text} {unit}"), glass_ui::Role::Button)
                .with_children(vec![((136 - wide) / 2, 2, number.keyed(id + CONV))])?;
            targets.push(id);
            areas.push((id, [x, 150, 136, 44]));
            out.push((x, 150, holder));
            // (it comes once the number that passes under the button has risen from its place)
            let unit_label = label(&unit, 13., 500, 136, t.muted)?
                .entering(Appear {
                    delay: 100.,
                    ..SWAP
                })
                // (pushed down ahead of the number that drops into its line, `hop_numbers`)
                .leaving(Appear {
                    offset: [0., 20.],
                    ..QUICK
                });
            out.push((
                x + (136 - unit_label.size().0.min(136)) / 2,
                198,
                // (by the unit, not the shown name: typing "miles" out changes it in place)
                unit_label.keyed(unit_key(side, c.ids()[side])),
            ));
        }
        let arrows = ui.symbol('\u{e8ab}', 17., t.ink)?;
        let (aw, ah) = arrows.size();
        let swap = rect(32, 32, 16., t.control)?
            .keyed(SWAP_UNITS)
            .accessible("Swap the units", glass_ui::Role::Button)
            .with_children(vec![(
                (32 - aw) / 2,
                (32 - ah) / 2,
                arrows.keyed(SWAP_ARROWS),
            )])?;
        targets.push(SWAP_UNITS);
        areas.push((SWAP_UNITS, [613, 156, 32, 32]));
        out.push((613, 156, swap));
        let slider = control::slider(WIDE, c.part(), CONV, t, false, None)?
            .accessible("Change the number", glass_ui::Role::Button);
        targets.push(CONV);
        areas.push((CONV, [LEFT, TOP_Y, WIDE, control::SLIDER_H]));
        out.push((LEFT, TOP_Y, slider));
        // The day of the rate, for money.
        for (j, line) in wrap(&row.note, 48, 2).iter().enumerate() {
            let line = label(line, 12., 500, 334, t.muted)?;
            out.push((
                629 - line.size().0.min(334) / 2,
                280 + j as u32 * 17,
                line.keyed(CONV + 32 + j),
            ));
        }
        Ok(Some(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(q: &str) -> State {
        let mut s = sample();
        s.currency = "usd".into();
        s.edit(q);
        s
    }

    #[test]
    fn the_row_says_both_sides_and_enter_takes_the_second() {
        let s = asked("5 km to miles");
        assert_eq!(s.rows[0].title, "5 km = 3.11 miles");
        assert_eq!(s.converted(1).as_deref(), Some("3.11"));
        assert_eq!(s.converted(0).as_deref(), Some("5"));
        assert!(asked("studio").converting().is_none());
    }
    #[test]
    fn a_drag_changes_the_numbers_and_the_field_waits_for_the_release() {
        let mut s = asked("5 km to miles");
        assert!(s.drag_to((LEFT + 9) as f32 + (WIDE - 18) as f32 * 0.8));
        assert_eq!(s.query, "5 km to miles");
        assert_eq!(s.rows[0].title, "8 km = 4.97 miles");
        assert!(!s.drag_to((LEFT + 9) as f32 + (WIDE - 18) as f32 * 0.8));
        s.release_slider();
        assert_eq!(s.query, "8 km to miles");
        assert_eq!(s.rows[0].title, "8 km = 4.97 miles");
        assert_eq!(s.converted(1).as_deref(), Some("4.97"));
        assert!(s.convert_step(1));
        assert_eq!(s.query, "8.1 km to miles");
        s.swap_units();
        assert!(s.query.ends_with("miles to km"), "{}", s.query);
    }
    #[test]
    fn the_card_takes_its_clicks() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0x182233, 0, false);
        let mut s = asked("5 km to miles");
        let v = draw(&ui, &s, &t)?;
        for id in [CONV, SWAP_UNITS, number_key("km"), number_key("mi")] {
            let (_, [x, y, w, h]) = *v.areas.iter().find(|a| a.0 == id).ok_or("area")?;
            assert_eq!(
                v.tree
                    .hit((x + w / 2) as i32, (y + h / 2) as i32, &v.targets),
                Some(id)
            );
        }
        assert_eq!(s.number_of(number_key("mi")), Some(1));
        s.edit(" x");
        assert!(draw(&ui, &s, &t)?.areas.iter().all(|a| a.0 != CONV));
        // The same unit twice: still two numbers.
        let s = asked("5 m to meters");
        let [a, b] = number_keys(s.converting().ok_or("a card")?);
        let v = draw(&ui, &s, &t)?;
        assert!(a != b && [a, b].iter().all(|id| v.targets.contains(id)));
        Ok(())
    }
    #[test]
    fn a_unit_typed_to_its_end_keeps_the_answer_and_its_layers() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0x182233, 0, false);
        let mut s = asked("5 km to mi");
        for letter in ["l", "e", "s"] {
            s.edit(letter);
            assert!(s.rows[0].target == Target::Answer, "{}", s.query);
            assert!(s.rows[0].title.starts_with("5 km = 3.11 mi"), "{}", s.query);
            assert_eq!(s.number_of(number_key("mi")), Some(1), "{}", s.query);
            let v = draw(&ui, &s, &t)?;
            assert!(v.tree.rect_of(unit_key(1, "mi")).is_some(), "{}", s.query);
        }
        Ok(())
    }
    #[test]
    fn a_swap_shows_the_short_number_everywhere() {
        let mut s = asked("3.3 km to miles");
        s.swap_units();
        assert_eq!(s.query, "2.05 miles to km");
        assert_eq!(s.rows[0].title, "2.05 miles = 3.3 km");
        assert_eq!(s.converted(1).as_deref(), Some("3.3"));
    }
    /// The numbers trade places round the swap button: none is seen through it on the way.
    #[test]
    fn the_numbers_pass_over_and_under_the_button() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0xe8ecf4, 0, false);
        let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
        let mut s = asked("3.3 km to miles");
        let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
        let mut o = Observer::proof(&host)?;
        film(&mut o, 400, "swap-before")?;
        for turn in 1..=2 {
            s.swap_units();
            host.half_turns(SWAP_ARROWS, turn, m)?;
            s.hop_numbers(&host, m);
            host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
            let mut way = vec![];
            for i in 0..6 {
                way.append(&mut film(&mut o, 30, &format!("swap-{turn}-{i}"))?);
            }
            way.append(&mut film(&mut o, 500, &format!("swap-{turn}-end"))?);
            let rest = way.last().ok_or("a frame")?.clone();
            // The button, but not the arrows that turn in its middle.
            let ring: Vec<usize> = (156..188)
                .flat_map(|y| (613..645).map(move |x: u32| (x, y)))
                .filter(|&(x, y): &(u32, u32)| {
                    let (dx, dy) = (x as f32 - 628.5, y as f32 - 171.5);
                    (12. ..16.).contains(&dx.hypot(dy))
                })
                .map(|(x, y)| ((y * W + x) * 4 + 1) as usize)
                .collect();
            let worst = (way.iter())
                .map(|px| {
                    ring.iter()
                        .filter(|&&i| px[i].abs_diff(rest[i]) > 60)
                        .count()
                })
                .max();
            assert!(way.len() > 10 && worst == Some(0), "{turn}: {worst:?}");
        }
        Ok(())
    }
    /// B140: the number that drops under the button runs into no unit word: in neither column
    /// does ink ever stand taller than a number.
    #[test]
    fn no_number_lies_on_a_unit_word() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0xe8ecf4, 0, false);
        let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
        // (slower, to see each step; 0.5 is the engine's slowest)
        let m = Motion { speed: 0.5, ..m };
        let mut s = asked("3.3 km to miles");
        let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
        let mut o = Observer::proof(&host)?;
        let still = film(&mut o, 400, "unit-before")?;
        let still = still.last().ok_or("a frame")?;
        // The longest run of rows with ink on them, in the column around `x`.
        let run = |px: &[u8], x: u32| {
            let (mut now, mut most) = (0, 0);
            for y in 150..236 {
                let plate = still[((y * W + x - 48) * 4 + 1) as usize];
                let inked = (x - 26..x + 26)
                    .any(|x| px[((y * W + x) * 4 + 1) as usize].abs_diff(plate) > 16);
                now = if inked { now + 1 } else { 0 };
                most = most.max(now);
            }
            most
        };
        // The number's own height, at rest.
        let tall = run(still, 531).max(run(still, 727));
        let mut worst = [0, 0];
        for turn in 1..=2 {
            s.swap_units();
            host.half_turns(SWAP_ARROWS, turn, m)?;
            s.hop_numbers(&host, m);
            host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
            for i in 0..30 {
                for px in film(&mut o, 30, &format!("unit-{turn}-{i}"))? {
                    worst = [worst[0].max(run(&px, 531)), worst[1].max(run(&px, 727))];
                }
            }
        }
        assert!(
            tall > 10 && worst.iter().all(|w| *w <= tall + 4),
            "a number is {tall} rows, the columns reach {worst:?}"
        );
        Ok(())
    }
    /// B113: the blue part moves with the knob, on every frame of a swap.
    #[test]
    fn the_blue_part_follows_the_knob() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0x182233, 0, false);
        let m = Motion::resolve(Preset::Snappy, "spotlight", |_| None, true, false, false);
        let mut s = asked("3.3 km to miles");
        let mut host = ui.host(Kind::Panel, &draw(&ui, &s, &t)?.tree, 100, false)?;
        let mut o = Observer::proof(&host)?;
        film(&mut o, 400, "blue-before")?;
        s.swap_units();
        host.animate_tree(draw(&ui, &s, &t)?.tree, m)?;
        let frames = film(&mut o, 400, "blue-after")?;
        let y = TOP_Y + control::SLIDER_H / 2;
        let mut places = vec![];
        for px in &frames {
            let at = |x: u32| {
                let i = ((y * W + x) * 4) as usize;
                [px[i], px[i + 1], px[i + 2]]
            };
            let row = LEFT..LEFT + WIDE;
            let white = |x: &u32| at(*x).iter().all(|v| *v > 225);
            let blue = |x: &u32| at(*x)[0] > at(*x)[2].saturating_add(90);
            let knob = row.clone().find(white).ok_or("the knob")?;
            let end = row.clone().rfind(white).ok_or("the knob")?;
            let last = row.clone().rfind(blue);
            assert!(
                last.map_or(knob <= LEFT + 2, |b| b + 3 >= knob && b <= end),
                "blue {last:?}, knob {knob}..{end}"
            );
            places.push(knob);
        }
        let (first, last) = (places[0], *places.last().ok_or("a frame")?);
        let between = |x: &u32| *x > first.min(last) + 2 && *x + 2 < first.max(last);
        assert!(places.iter().any(between), "{places:?}");
        Ok(())
    }
}
