use super::*;
use glass_sys::widget_data;
use grid::Tile;
use widgets::{Board, Data, NAMES};
const W: u32 = 410;
const TOP: u32 = 104;
const VIEW: usize = 6;
const ROWS: usize = 7;
fn preview_eq(host: &Host, data: &Data, o: &Options) -> Result<()> {
    if host.layer(901).is_ok() {
        let live =
            o.motion("widgets").live && data.snapshot.music.last().is_some_and(|s| s == "Playing");
        for i in 0..5 {
            crate::animations::bar(host, 901 + i, i, 30, live)?;
        }
    }
    Ok(())
}
fn button(ui: &Ui, id: usize, s: &str, w: u32, on: bool) -> Result<Node> {
    let label = text(ui, s, 13., w - 6, if on { 0xffffffff } else { WHITE })?;
    Ok(rect(
        w,
        30,
        if on {
            0xff276ac1
        } else if light() {
            0x16152336
        } else {
            0x19ffffff
        },
        14.,
    )?
    .keyed(id)
    .with_children(vec![((w - label.size().0) / 2, 6, label.keyed(id + 500))])?)
}
#[derive(Default)]
struct Picker {
    query: String,
    size: usize,
}
impl Picker {
    fn matches(&self) -> impl Iterator<Item = usize> + '_ {
        let q = self.query.trim().to_ascii_lowercase();
        (0..NAMES.len()).filter(move |i| NAMES[*i].to_ascii_lowercase().contains(&q))
    }
    fn tree(
        &self,
        ui: &Ui,
        d: &Data,
        a: &cue::Agenda,
        height: u32,
        edit: bool,
    ) -> Result<(Node, Vec<usize>)> {
        let mut keys = vec![2, 3, 4, 5, 8];
        let mut header = vec![
            (18, 16, text(ui, "Widgets", 21., 150, WHITE)?.keyed(9)),
            (
                272,
                16,
                button(ui, 2, if edit { "Done" } else { "Edit widgets" }, 120, edit)?,
            ),
            (
                18,
                58,
                rect(248, 32, 0x18ffffff, 12.)?
                    .keyed(8)
                    .with_children(vec![
                        (10, 8, ui.symbol('\u{e721}', 14., MUTED)?.keyed(10)),
                        (
                            34,
                            7,
                            text(
                                ui,
                                if self.query.is_empty() {
                                    "Search widgets"
                                } else {
                                    &self.query
                                },
                                13.,
                                204,
                                if self.query.is_empty() { MUTED } else { WHITE },
                            )?
                            .keyed(11),
                        ),
                    ])?,
            ),
        ];
        for (i, label) in ["S", "M", "L"].iter().enumerate() {
            header.push((
                276 + i as u32 * 40,
                59,
                button(ui, i + 3, label, 36, i == self.size)?,
            ))
        }
        let mut y = 0;
        let mut shelves = vec![];
        for k in self.matches() {
            let id = 20 + 10 * k;
            let t = Tile {
                kind: k,
                size: self.size,
                x: 0,
                y: 0,
            };
            let [w, source_h] = t.extent().map(|v| v as u32 / 2);
            let large = self.size == 2;
            let pw = [100, 174, W - 60][self.size];
            let h = if self.size == 0 { 96 } else { source_h };
            let mut rows = d.rows(k, a);
            if self.size == 0
                && let Some(first) = rows.first_mut()
            {
                match k {
                    0 => {
                        if let Some((day, date)) = first.split_once(' ') {
                            *first = format!("{} {date}", day.chars().take(3).collect::<String>());
                        }
                    }
                    2 | 3 | 7 => {
                        if let Some((name, value)) = first.split_once("  ") {
                            rows = vec![value.trim().into(), name.into()];
                        }
                    }
                    _ => {}
                }
            }
            let mut face = vec![(
                10,
                8,
                text(
                    ui,
                    NAMES[k],
                    11.,
                    pw - 20,
                    glass_sys::tint::hue(
                        if light() { BLUE } else { widgets::COLORS[k] },
                        ink(WHITE),
                    ),
                )?
                .keyed(id + 4),
            )];
            if k == 11 && !rows.is_empty() {
                let side = (h - 38).min(pw - 20);
                face.push((10, 27, widgets::album(d, ui, side)?.keyed(id + 5)));
                if pw > 130 {
                    face.push((
                        side + 20,
                        30,
                        text(ui, &rows[0], 14., pw - side - 30, WHITE)?.keyed(id + 6),
                    ))
                }
                for j in 0..5 {
                    let bh = [7, 14, 9, 16, 5][j];
                    face.push((
                        side + 18 + 4 * j as u32,
                        h - 12 - bh,
                        rect(3, bh, ink(WHITE), 1.5)?.keyed(901 + j),
                    ));
                }
            } else if k == 6 {
                let n = widgets::tile(ui, t, d, a, false, false)?;
                face.push((
                    10,
                    26,
                    Node::leaf(
                        pw - 20,
                        h - 32,
                        Paint::Image {
                            width: w * 2,
                            height: source_h * 2,
                            bgra: ui.offscreen(&n, 100)?.into(),
                        },
                    )?
                    .keyed(id + 5),
                ));
            } else {
                let hero = rows
                    .first()
                    .map_or(if k == 8 { "All done" } else { "—" }, String::as_str);
                face.push((
                    10,
                    26,
                    text(ui, hero, if large { 22. } else { 14. }, pw - 20, WHITE)?.keyed(id + 5),
                ));
                for (i, s) in rows
                    .iter()
                    .skip(1)
                    .take(if large { 2 } else { 1 })
                    .enumerate()
                {
                    face.push((
                        10,
                        if large { 62 + i as u32 * 20 } else { 49 },
                        text(ui, s, 11., pw - 20, MUTED)?.keyed(id + 6 + i),
                    ));
                }
            }
            let fill = if k == 11 {
                0x50000000
                    | (d.snapshot
                        .tint
                        .unwrap_or_else(|| glass_sys::tint::hue(widgets::COLORS[k], 0xff8e8e93))
                        & 0xffffff)
            } else if light() {
                thin(0xbeffffff)
            } else {
                thin(0x82121927)
            };
            let image = rect(pw, h, fill, 12.)?.keyed(id).with_children(face)?;
            let high = h + if large { 64 } else { 24 };
            shelves.push((
                0,
                y,
                rect(W - 36, high, 0x19ffffff, 17.)?
                    .keyed(id + 1)
                    .with_children(vec![
                        (12, 12, image),
                        (
                            if large { 16 } else { pw + 28 },
                            if large { high - 36 } else { high / 2 - 31 },
                            text(ui, NAMES[k], 16., 162, WHITE)?.keyed(id + 2),
                        ),
                        (
                            if large { 278 } else { pw + 28 },
                            if large { high - 42 } else { high / 2 + 1 },
                            button(ui, id + 3, "+ Add", 82, false)?,
                        ),
                    ])?,
            ));
            keys.extend([id, id + 3]);
            y += high + 12;
        }
        if y == 0 {
            let icon = ui.symbol('\u{e721}', 28., ink(MUTED))?;
            let line = text(ui, "No matching widgets", 15., 310, MUTED)?;
            let middle = |n: &Node| (W - 36).saturating_sub(n.size().0) / 2;
            shelves.push((middle(&icon), 40, icon.keyed(14)));
            shelves.push((middle(&line), 84, line.keyed(13)));
        }
        header.push((
            18,
            TOP,
            Node::leaf(W - 36, y.max(height - TOP), Paint::Empty)?
                .keyed(ROWS)
                .with_children(shelves)?
                .viewport(height - TOP)?
                .keyed(VIEW),
        ));
        Ok((glass(W, height, 1)?.with_children(header)?, keys))
    }
}
pub struct Gallery<'a> {
    focus: Option<glass_ui::MenuFocus>,
    pub s: Surface<'a>,
    tone: Tone,
    picker: Picker,
    feed: Option<widget_data::Feed>,
    data: Data,
    until: Option<Instant>,
    height: u32,
}
impl<'a> Gallery<'a> {
    pub fn open(ui: &'a Ui, b: &Board, a: &cue::Agenda, o: &Options) -> Result<Self> {
        Self::create(ui, b, a, o, true)
    }
    fn create(
        ui: &'a Ui,
        b: &Board,
        a: &cue::Agenda,
        o: &Options,
        interactive: bool,
    ) -> Result<Self> {
        let height = (b.area.height - 124).clamp(260, 620) as u32;
        let picker = Picker {
            size: 1,
            ..Default::default()
        };
        let data = if b.data.sample {
            Data::fixture()
        } else {
            Data {
                snapshot: b.data.snapshot.clone(),
                ..Default::default()
            }
        };
        let tone = look(origin(W), (W, height));
        wear(tone);
        let (tree, keys) = picker.tree(ui, &data, a, height, false)?;
        let mut host = ui.host(Kind::Popup, &tree, 0, false)?;
        host.place(origin(W), 22., 0)?;
        let mut input = Input::default();
        input.separate_space();
        // Its rows melt at the list's edges.
        input.soft_edges(16.);
        input.viewport(&host, TOP, Some((VIEW, ROWS)))?;
        host.arrive(1, [0., -18.], o.motion("widgets"))?;
        preview_eq(&host, &data, o)?;
        let focus = interactive.then(|| host.show_menu()).transpose()?;
        Ok(Self {
            focus,
            s: Surface { input, host, keys },
            tone,
            picker,
            feed: (!data.sample)
                .then(|| widget_data::start_selected(preview::wake(), &widgets::KEYS)),
            data,
            until: None,
            height,
        })
    }
    pub fn wait(&self) -> Duration {
        self.until.map_or(Duration::from_secs(60), |t| {
            t.saturating_duration_since(Instant::now())
        })
    }
    pub fn update(
        &mut self,
        ui: &Ui,
        b: &mut Board,
        a: &cue::Agenda,
        o: &Options,
        event: Option<Event>,
    ) -> Result<bool> {
        if self.focus.as_ref().is_some_and(|f| f.lost()) {
            return Ok(false);
        }
        let mut dirty = false;
        // Edit mode ends by itself after 30 s (V1); the gallery stays.
        if self.until.is_some() && self.wait().is_zero() {
            (b.edit, b.dirty, self.until, dirty) = (false, true, None, true);
        }
        match event {
            Some(Event::Close) => return Ok(false),
            Some(Event::Character(c)) => {
                if c == 8 {
                    self.picker.query.pop();
                } else if let Some(ch) = char::from_u32(c.into())
                    && !ch.is_control()
                    && self.picker.query.len() < 32
                {
                    self.picker.query.push(ch)
                }
                dirty = true;
            }
            Some(Event::Activate(2)) => {
                b.edit = !b.edit;
                b.dirty = true;
                self.until = b.edit.then(|| Instant::now() + Duration::from_secs(30));
                dirty = true;
            }
            Some(Event::Activate(id @ 3..=5)) => {
                self.picker.size = id - 3;
                dirty = true;
            }
            Some(Event::Activate(id)) if id >= 20 && id % 10 == 3 => {
                b.add((id - 20) / 10, self.picker.size, [0, 0])
            }
            Some(Event::Release(id)) if id >= 20 && id % 10 == 0 => {
                let [x, y] = self.s.input.position();
                if x < 0. || x >= W as f32 || y < 0. || y >= self.height as f32 {
                    let [ox, oy] = b.area.logical(origin(W));
                    b.add(
                        (id - 20) / 10,
                        self.picker.size,
                        [ox + x as i32, oy + y as i32],
                    );
                }
            }
            Some(Event::Wheel(_, delta)) => {
                if let Some(scroll) = self.s.input.scroller() {
                    scroll.wheel(
                        delta as i32,
                        delta % 120 != 0,
                        self.s.host.scale(),
                        o.motion("scroll"),
                    )?;
                }
            }
            _ => {}
        }
        if let Some(f) = &self.feed
            && let Ok(snapshot) = f.try_recv()
        {
            b.pending = Some(snapshot.clone());
            self.data.snapshot = snapshot;
            dirty = true
        }
        if dirty {
            wear(self.tone);
            let (tree, keys) = self.picker.tree(ui, &self.data, a, self.height, b.edit)?;
            self.s.host.animate_tree(tree, o.motion("widgets"))?;
            preview_eq(&self.s.host, &self.data, o)?;
            self.s.keys = keys;
            self.s
                .input
                .viewport(&self.s.host, TOP, Some((VIEW, ROWS)))?;
        }
        Ok(true)
    }
}
/// Exercise the actual gallery reducer without giving a fixture keyboard focus.
pub fn exercise<'a>(ui: &'a Ui, b: &mut Board<'a>, a: &cue::Agenda, o: &Options) -> Result<()> {
    let mut g = Gallery::create(ui, b, a, o, false)?;
    let count = b.hosts.len();
    for e in [
        Event::Character(119),
        Event::Character(101),
        Event::Character(8),
        Event::Activate(5),
        Event::Activate(33),
        Event::Activate(2),
    ] {
        if !g.update(ui, b, a, o, Some(e))? {
            return Err("gallery closed".into());
        }
        b.tick(ui, o, a, false)?;
    }
    if !b.edit || b.hosts.len() != count + 1 || b.tiles[count].size != 2 {
        return Err("gallery add".into());
    }
    b.event(count, Event::Activate(40), a);
    b.tick(ui, o, a, false)?;
    if b.hosts.len() != count || !g.update(ui, b, a, o, Some(Event::Activate(2)))? || b.edit {
        return Err("gallery remove".into());
    }
    b.tick(ui, o, a, false)?;
    for e in [
        Event::Drag(1, 96, 48),
        Event::Release(1),
        Event::Context(1),
        Event::Context(1),
        Event::Context(1),
        Event::Activate(1),
    ] {
        b.event(1, e, a);
        b.tick(ui, o, a, false)?;
    }
    if b.data.city != 1 || b.tiles[1].size != 0 {
        return Err("widget cycle".into());
    }
    b.tick(ui, o, a, true)?;
    if !b.hosts.is_empty() {
        return Err("sharing".into());
    }
    b.tick(ui, o, a, false)?;
    if b.hosts.len() != count {
        return Err("restore".into());
    }
    Ok(())
}
pub fn preview(ui: &Ui, d: &Data, a: &cue::Agenda) -> Result<Node> {
    Ok(Picker {
        size: 1,
        ..Default::default()
    }
    .tree(ui, d, a, 466, false)?
    .0)
}
pub fn pictures(ui: &Ui) -> Result<()> {
    let mut a = cue::Agenda::default();
    a.update(cue::sample(feed::now()));
    let mut preview: Option<Host<'_>> = None;
    let mut input = Input::default();
    for (size, q, name) in [(1, "", "gallery"), (2, "wea", "search"), (0, "", "small")] {
        let (tree, _) = Picker {
            query: q.into(),
            size,
        }
        .tree(ui, &Data::fixture(), &a, 620, false)?;
        picture(ui, name, &tree)?;
        if let Some(h) = &mut preview {
            h.animate_tree(tree, Options::default().motion("widgets"))?
        } else {
            preview = Some(ui.host(Kind::Popup, &tree, 100, false)?)
        }
        input.viewport(preview.as_ref().ok_or("preview")?, TOP, Some((VIEW, ROWS)))?;
    }
    Ok(())
}
#[test]
fn filters() {
    assert_eq!(
        Picker {
            query: " cLo ".into(),
            size: 1
        }
        .matches()
        .collect::<Vec<_>>(),
        [2, 10]
    )
}

#[test]
fn done_ends_editing_and_keeps_the_gallery() -> Result<()> {
    let ui = Ui::new_proof()?;
    let o = Options::default();
    let a = cue::Agenda::default();
    let mut b = Board::new(false, &o)?;
    let mut g = Gallery::create(&ui, &b, &a, &o, false)?;
    assert!(g.update(&ui, &mut b, &a, &o, Some(Event::Activate(2)))? && b.edit);
    g.until = Some(Instant::now());
    assert!(g.update(&ui, &mut b, &a, &o, None)? && !b.edit, "30 s");
    assert!(g.until.is_none());
    assert!(g.update(&ui, &mut b, &a, &o, Some(Event::Activate(2)))? && b.edit);
    assert!(
        g.update(&ui, &mut b, &a, &o, Some(Event::Activate(2)))? && !b.edit,
        "Done"
    );
    Ok(())
}
