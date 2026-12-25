//! About This Laptop (V1's approved v3 layout, enhanced) and What's New.
use crate::about::{Specs, gb, short_chip, short_gpu};
use crate::laptop::{Laptop, PICTURE, STAGE as SIZE, Spot};
use crate::{Act, BLUE, Frame, Look, MARGIN, Parts, Result, badge, center, rect, text};
use g14_model::Inside;
use glass_ui::{Appear, Node, Paint, Role, Ui};

pub const WIDTH: u32 = 448;
const PAD: u32 = 24;
const INNER: u32 = WIDTH - 2 * PAD;
pub const RADIUS: f32 = 26.;

struct Canvas<'a> {
    ui: &'a Ui,
    look: Look,
    hover: Option<usize>,
    parts: Parts,
    hits: Vec<(usize, [u32; 4], Act)>,
}
impl Canvas<'_> {
    fn add(&mut self, x: u32, y: u32, n: Node) {
        self.parts.push((x, y, n))
    }
    fn centered(&mut self, y: u32, n: Node) {
        let w = n.size().0;
        self.add(PAD + INNER.saturating_sub(w) / 2, y, n)
    }
    #[allow(clippy::too_many_arguments)]
    fn label(
        &mut self,
        key: usize,
        x: u32,
        y: u32,
        s: &str,
        size: f32,
        weight: i32,
        max: u32,
        muted: bool,
    ) -> Result<u32> {
        let ink = if muted {
            self.look.muted()
        } else {
            self.look.ink()
        };
        let n = text(self.ui, s, size, weight, max, ink)?.keyed(key);
        let w = n.size().0;
        self.add(x, y, n);
        Ok(w)
    }
    /// A pill button; `primary` is the blue default button.
    fn button(
        &mut self,
        key: usize,
        r: [u32; 4],
        title: &str,
        primary: bool,
        act: Act,
    ) -> Result<()> {
        let on = self.hover == Some(key);
        let (fill, ink) = match (primary, on) {
            (true, false) => (BLUE, 0xffffffff),
            (true, true) => (0xff0a6fd8, 0xffffffff),
            (false, false) => (self.look.tile(), self.look.ink()),
            (false, true) => (self.look.track(), self.look.ink()),
        };
        let label = text(self.ui, title, 13., 500, r[2] - 16, ink)?.keyed(key + 1);
        let n = rect(r[2], r[3], fill, r[3] as f32 / 2.)?
            .keyed(key)
            .accessible(title, Role::Button)
            .with_children(vec![center(0, 0, r[2], r[3], label)])?;
        self.add(r[0], r[1], n);
        self.hits
            .push((key, [r[0] + MARGIN, r[1] + MARGIN, r[2], r[3]], act));
        Ok(())
    }
    /// The red close dot; its × shows on hover (Mac).
    fn close(&mut self, key: usize) -> Result<()> {
        let on = self.hover == Some(key);
        let mut dot = rect(14, 14, 0xffff5f57, 7.)?.keyed(key + 1);
        if on {
            let x = self.ui.symbol('\u{e711}', 7., 0xc8500000)?.keyed(key + 2);
            dot = dot.with_children(vec![center(0, 0, 14, 14, x)])?;
        }
        let hit = rect(30, 30, 0, 15.)?
            .keyed(key)
            .accessible("Close", Role::Button)
            .with_children(vec![(8, 8, dot)])?;
        self.add(10, 10, hit);
        self.hits
            .push((key, [10 + MARGIN, 10 + MARGIN, 30, 30], Act::Close));
        Ok(())
    }
    fn finish(self, height: u32) -> Result<Frame> {
        Ok(Frame {
            tree: self.look.sheet(WIDTH, height, RADIUS, self.parts)?,
            hits: self.hits,
        })
    }
}

/// The 3D laptop's place: drag to turn it. Its keys run up to `STAGE + 99`.
pub const STAGE: usize = 300;
/// The picture that is replaced for every frame of a turn.
pub const LAPTOP: usize = 301;
const LIT: usize = 310;
const SPOT: usize = 330;
const NAME: usize = 350;
const CHIP: usize = 120;
const GRAPHICS: usize = 130;
const MEMORY: usize = 140;
const DISPLAY: usize = 150;
const STORAGE: usize = 230;
const BATTERY: usize = 240;
pub fn on_laptop(key: usize) -> bool {
    (STAGE..STAGE + 100).contains(&key)
}
/// The light on the laptop, in the same blue as the icons.
pub fn accent() -> u32 {
    glass_sys::tint::hue(0xff0a84ff, 0xff8e8e93)
}
pub fn picture(l: &Laptop, lit: Option<Spot>) -> Result<Node> {
    let [width, height] = l.pixels();
    let bgra = lit.map_or_else(|| l.still(), |s| l.draw(Some(s)));
    Ok(Node::leaf(
        PICTURE[0],
        PICTURE[1],
        Paint::Image {
            width,
            height,
            bgra,
        },
    )?
    .keyed(lit.map_or(LAPTOP, |s| LIT + s.index())))
}
/// The part a card or the laptop itself points at.
fn pointed(hover: Option<usize>, boxes: &[(Spot, [u32; 4])]) -> Option<Spot> {
    let want = match hover? {
        CHIP => Spot::In(Inside::Chip),
        GRAPHICS => Spot::In(Inside::Graphics),
        MEMORY => Spot::In(Inside::Memory),
        STORAGE => Spot::In(Inside::Storage),
        BATTERY => Spot::In(Inside::Battery),
        DISPLAY => Spot::Screen,
        key => return boxes.iter().map(|b| b.0).find(|s| SPOT + s.index() == key),
    };
    boxes.iter().map(|b| b.0).find(|s| *s == want)
}
/// The laptop with its parts to point at; the one pointed at gives light and shows its name. Adds the hits to
/// `late` (they come last for the keyboard) and says which part is lit.
fn stage(
    c: &mut Canvas,
    l: &Laptop,
    top: u32,
    late: &mut Vec<(usize, [u32; 4], Act)>,
) -> Result<Option<Spot>> {
    let left = (SIZE[0] - PICTURE[0]) / 2;
    let boxes = if l.at_rest() { l.boxes() } else { vec![] };
    let lit = pointed(c.hover, &boxes);
    let mut kids = vec![(left, 0, picture(l, None)?)];
    if let Some(spot) = lit {
        let fade = |a| Appear { scale: 1., ..a };
        let part = picture(l, Some(spot))?
            .entering(fade(Appear::ENTER))
            .leaving(fade(Appear::EXIT));
        kids.push((left, 0, part));
    }
    let mut hit = |key, [x, y, w, h]: [u32; 4], act| {
        late.push((key, [PAD + MARGIN + x, top + MARGIN + y, w, h], act))
    };
    hit(STAGE, [0, 0, SIZE[0], SIZE[1]], Act::Turn);
    for (spot, [x, y, w, h]) in boxes {
        let key = SPOT + spot.index();
        let act = match spot {
            Spot::In(Inside::Chip | Inside::Graphics | Inside::Memory) => Act::Tasks,
            Spot::In(Inside::Storage) => Act::Storage,
            Spot::In(Inside::Battery) => Act::Battery,
            Spot::Screen => Act::Display,
            Spot::Port(_) => Act::Turn,
        };
        hit(key, [left + x, y, w, h], act);
        let node = Node::leaf(w, h, Paint::Empty)?
            .keyed(key)
            .accessible(spot.name(), Role::Button);
        kids.push((left + x, y, node));
    }
    if let Some(spot) = lit {
        let key = NAME + 3 * spot.index();
        let [x, y] = l.anchor(spot).map(|v| v as u32);
        let (x, y) = (left + x, y.clamp(10, SIZE[1] - 10));
        let name = text(c.ui, spot.name(), 12., 600, left - 12, c.look.ink())?.keyed(key);
        let (w, h) = name.size();
        // On the side the part is on: the name, a thin line, a dot on the part.
        let (at, from, to) = if x < SIZE[0] / 2 {
            (left - 8 - w, left - 4, x)
        } else {
            let at = left + PICTURE[0] + 8;
            (at, x, at - 4)
        };
        let line = rect(to.saturating_sub(from).max(1), 1, accent(), 0.)?.keyed(key + 1);
        kids.push((from, y, line));
        kids.push((
            x.saturating_sub(2),
            y - 2,
            rect(5, 5, accent(), 2.5)?.keyed(key + 2),
        ));
        kids.push((at, y.saturating_sub(h / 2), name));
    }
    let node = Node::leaf(SIZE[0], SIZE[1], Paint::Empty)?
        .keyed(STAGE)
        .accessible("Laptop model, drag to turn", Role::Button)
        .with_children(kids)?;
    c.add(PAD, top, node);
    Ok(lit)
}

/// One spec tile, a button to its Windows page: coloured icon, small title, value, detail.
#[allow(clippy::too_many_arguments)]
fn spec(
    c: &mut Canvas,
    key: usize,
    x: u32,
    y: u32,
    w: u32,
    glyph: char,
    color: u32,
    title: &str,
    value: &str,
    sub: &str,
    act: Act,
) -> Result<()> {
    // Its words are inside, so a press moves the whole tile.
    let mut kids = vec![(12, 14, badge(c.ui, glyph, color, 32, key + 1)?)];
    for (i, (top, s, size, weight, ink)) in [
        (11, title, 11., 400, c.look.muted()),
        (27, value, 14., 600, c.look.ink()),
        (47, sub, 11., 400, c.look.muted()),
    ]
    .into_iter()
    .enumerate()
    {
        let label = text(c.ui, s, size, weight, w - 66, ink)?.keyed(key + 3 + i);
        kids.push((56, top, label));
    }
    let tile = rect(w, 72, c.look.tile(), 14.)?
        .keyed(key)
        .accessible(title, Role::Button)
        .with_children(kids)?;
    c.add(x, y, tile);
    c.hits.push((key, [x + MARGIN, y + MARGIN, w, 72], act));
    Ok(())
}
/// Storage or Battery: name, words on the right and a bar, a button to its Windows page.
fn level(
    c: &mut Canvas,
    key: usize,
    y: u32,
    title: &str,
    words: &str,
    (fill, colour): (f32, u32),
    act: Act,
) -> Result<()> {
    let (w, bar) = (INNER, INNER - 32);
    let name = text(c.ui, title, 13., 600, 120, c.look.ink())?.keyed(key + 1);
    let words = text(c.ui, words, 11., 400, 220, c.look.muted())?.keyed(key + 2);
    let right = w - 16 - words.size().0;
    let row = Node::leaf(w, 40, Paint::Empty)?
        .keyed(key)
        .accessible(title, Role::Button)
        .with_children(vec![
            (16, 6, name),
            (right, 8, words),
            (16, 28, rect(bar, 8, c.look.track(), 4.)?.keyed(key + 3)),
            (
                16,
                28,
                rect(bar, 8, colour, 4.)?.filled(fill)?.keyed(key + 4),
            ),
        ])?;
    c.add(PAD, y, row);
    c.hits.push((key, [PAD + MARGIN, y + MARGIN, w, 40], act));
    Ok(())
}

/// With `model` the 3D laptop stands on top. The sheet keeps its size: the build moves up to the subtitle and the
/// Windows card and two device rows go.
pub fn about(
    ui: &Ui,
    look: Look,
    s: &Specs,
    hover: Option<usize>,
    model: Option<&Laptop>,
) -> Result<Frame> {
    let mut c = Canvas {
        ui,
        look,
        hover,
        parts: vec![],
        hits: vec![],
    };
    let edition = s.windows_short();
    let mut late = vec![];
    let down = if let Some(l) = model {
        let lit = stage(&mut c, l, 6, &mut late)?;
        c.centered(
            190,
            text(ui, &s.model, 19., 600, INNER, look.ink())?.keyed(113),
        );
        let words = format!("{edition} {} · {} · Glass V2", s.version, s.build);
        let (key, words) = match lit {
            Some(Spot::In(_)) => (115, "Part places are a drawing"),
            _ => (114, words.as_str()),
        };
        c.centered(
            218,
            text(ui, words, 12., 400, INNER, look.muted())?.keyed(key),
        );
        150
    } else {
        let icon = badge(ui, '\u{e7f8}', 0xff3478f6, 52, 110)?;
        c.add(PAD + 24, 28, icon);
        c.label(113, PAD + 90, 29, &s.model, 19., 600, INNER - 90, false)?;
        let words = format!("{edition} · Glass V2");
        c.label(114, PAD + 90, 57, &words, 12., 400, INNER - 90, true)?;
        0
    };
    // After the laptop, whose stage reaches under the dot: the one on top takes the click.
    c.close(100)?;

    let w = (INNER - 8) / 2;
    let (r, l) = (PAD, PAD + w + 8);
    let chip = short_chip(&s.chip);
    spec(
        &mut c,
        CHIP,
        r,
        96 + down,
        w,
        '\u{e950}',
        0xff0a84ff,
        "Chip",
        if chip.is_empty() { "–" } else { &chip },
        &format!("{} threads", s.threads),
        Act::Tasks,
    )?;
    let (gpu, gsub) = match s.graphics.as_slice() {
        [] => ("–".to_owned(), String::new()),
        [(name, mem), rest @ ..] => {
            let mut sub = if *mem > 0 {
                gb(*mem, true)
            } else {
                String::new()
            };
            if rest.is_empty() && !sub.is_empty() {
                sub += " memory"
            } else if let Some((other, _)) = rest.first() {
                sub = [sub, short_gpu(other)]
                    .into_iter()
                    .filter(|v| !v.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
            }
            (short_gpu(name), sub)
        }
    };
    spec(
        &mut c,
        GRAPHICS,
        l,
        96 + down,
        w,
        '\u{e7fc}',
        0xff30b158,
        "Graphics",
        &gpu,
        &gsub,
        Act::Tasks,
    )?;
    spec(
        &mut c,
        MEMORY,
        r,
        176 + down,
        w,
        '\u{e964}',
        0xffaf52de,
        "Memory in use",
        &gb(s.memory.1, false),
        &format!("of {}", gb(s.memory.0, true)),
        Act::Tasks,
    )?;
    let (res, hz) = s.display.split_once(" · ").unwrap_or((&s.display, ""));
    spec(
        &mut c,
        DISPLAY,
        l,
        176 + down,
        w,
        '\u{e7f4}',
        0xffff9500,
        "Display",
        res,
        hz,
        Act::Display,
    )?;

    // Storage and battery share one tile: two labelled bars.
    let y = 256 + down;
    c.add(PAD, y, rect(INNER, 92, look.tile(), 14.)?.keyed(160));
    let (total, free) = s.storage;
    let used = if total == 0 {
        0.
    } else {
        1. - free as f32 / total as f32
    };
    let right = if total > 0 {
        format!("{} free of {}", gb(free, false), gb(total, true))
    } else {
        String::new()
    };
    let used = (used.clamp(0., 1.), accent());
    level(
        &mut c,
        STORAGE,
        y + 6,
        "Storage",
        &right,
        used,
        Act::Storage,
    )?;
    let (percent, state) = match s.battery {
        Some((p, true)) => (p, format!("{p}% · Charging")),
        Some((p, false)) => (p, format!("{p}%")),
        None => (0, "No battery".into()),
    };
    let green = if percent < 20 {
        0xffff453a
    } else {
        glass_sys::tint::hue(0xff30c759, 0xff8e8e93)
    };
    let charge = (f32::from(percent.min(100)) / 100., green);
    level(
        &mut c,
        BATTERY,
        y + 46,
        "Battery",
        &state,
        charge,
        Act::Battery,
    )?;

    let ram = match (s.installed, s.memory.0) {
        (0, 0) => String::new(),
        (0, usable) => format!("{} usable", gb(usable, false)),
        (installed, 0) => gb(installed, false),
        (installed, usable) => format!("{} ({} usable)", gb(installed, false), gb(usable, false)),
    };
    // The full processor string often includes its integrated GPU. Measure in
    // the actual font and give that suffix a second line instead of clipping it.
    let mut chip_lines = (s.chip.as_str(), "");
    let fits = |v: &str| -> Result<bool> {
        Ok(text(ui, v, 12., 500, 2048, look.ink())?.size().0 <= INNER - 136)
    };
    if !fits(&s.chip)? {
        for (idx, _) in s.chip.match_indices(' ').rev() {
            let (left, right) = s.chip.split_at(idx);
            if fits(left)? && fits(right.trim())? {
                chip_lines = (left, right.trim());
                if right.starts_with(" w/ ")
                    || right.starts_with(" with ")
                    || right.starts_with(" @ ")
                {
                    break;
                }
                if left.len() <= right.len() {
                    break;
                }
            }
        }
    }
    let mut device = vec![
        ("Processor", chip_lines.0),
        ("Installed RAM", ram.as_str()),
        ("System type", s.system_type),
        ("Pen and touch", s.touch),
        ("BIOS version", s.firmware.as_str()),
    ];
    let windows = [
        ("Edition", edition.as_str()),
        ("Version", s.version.as_str()),
        ("OS build", s.build.as_str()),
    ];
    let mut cards = vec![];
    if model.is_some() {
        device.drain(2..4);
    } else {
        cards.push((200, "Windows specifications", &windows[..]));
    }
    cards.insert(0, (180, "Device specifications", &device[..]));
    let mut top = y + 100;
    for (key, title, rows) in cards {
        let extra = if key == 180 && !chip_lines.1.is_empty() {
            20
        } else {
            0
        };
        let height = 42 + 20 * rows.len() as u32 + extra;
        c.add(PAD, top, rect(INNER, height, look.tile(), 14.)?.keyed(key));
        c.label(
            key + 1,
            PAD + 16,
            top + 9,
            title,
            13.,
            600,
            INNER - 32,
            false,
        )?;
        for (i, &(label, value)) in rows.iter().enumerate() {
            let k = key + 2 + 2 * i;
            let line = top + 32 + 20 * i as u32 + if i == 0 { 0 } else { extra };
            if i == 0 && extra > 0 {
                c.label(
                    195,
                    PAD + 120,
                    line + 20,
                    chip_lines.1,
                    12.,
                    500,
                    INNER - 136,
                    false,
                )?;
            }
            c.label(k, PAD + 16, line, label, 12., 400, 100, true)?;
            c.label(
                k + 1,
                PAD + 120,
                line,
                if value.is_empty() { "–" } else { value },
                12.,
                500,
                INNER - 136,
                false,
            )?;
        }
        top += height + 8;
    }
    let bw = (INNER - 16) / 3;
    for (i, (name, act)) in [
        ("Storage", Act::Storage),
        ("Battery", Act::Battery),
        ("Display", Act::Display),
    ]
    .into_iter()
    .enumerate()
    {
        c.button(
            170 + i * 2,
            [PAD + i as u32 * (bw + 8), top, bw, 32],
            name,
            false,
            act,
        )?;
    }
    c.hits.extend(late);
    c.finish(top + 32 + PAD)
}

/// What V2 brings, in the owner's words where possible. Short lines: one each.
pub const FEATURES: [(char, u32, &str, &str); 6] = [
    (
        '\u{e945}',
        0xffff9500,
        "Smooth, everywhere",
        "Spring animations can reverse mid-motion",
    ),
    (
        '\u{e790}',
        0xff0a84ff,
        "One liquid glass",
        "Bar, Dock, menus and panels share one tint table",
    ),
    (
        '\u{e9d9}',
        0xff30b158,
        "Light on the laptop",
        "Unused panels release their graphics resources",
    ),
    (
        '\u{ea8f}',
        0xffff375f,
        "Notifications, rebuilt",
        "Grouped stacks, real buttons and inline Reply",
    ),
    (
        '\u{e81e}',
        0xffaf52de,
        "A fuller Dock",
        "Genie minimise, the stack fan and Quick Look",
    ),
    (
        '\u{e72e}',
        0xff8e8e93,
        "Private by design",
        "Kept out of screen shares, nothing personal logged",
    ),
];

pub fn whats_new(ui: &Ui, look: Look, hover: Option<usize>) -> Result<Frame> {
    let mut c = Canvas {
        ui,
        look,
        hover,
        parts: vec![],
        hits: vec![],
    };
    c.close(100)?;
    c.centered(32, badge(ui, '\u{e734}', 0xffff9f0a, 64, 110)?);
    c.centered(
        108,
        text(ui, "What's New in Glass", 22., 600, INNER, look.ink())?.keyed(113),
    );
    c.centered(
        140,
        text(
            ui,
            "Version 2 · rebuilt in Rust for a smoother desktop",
            12.,
            400,
            INNER,
            look.muted(),
        )?
        .keyed(114),
    );
    let mut y = 184;
    for (i, (glyph, color, title, line)) in FEATURES.iter().enumerate() {
        let key = 120 + i * 6;
        c.add(PAD + 4, y + 4, badge(ui, *glyph, *color, 36, key)?);
        c.label(key + 2, PAD + 56, y + 3, title, 13., 600, INNER - 60, false)?;
        c.label(key + 3, PAD + 56, y + 23, line, 11.5, 400, INNER - 60, true)?;
        y += 52;
    }
    c.button(
        200,
        [PAD + (INNER - 200) / 2, y + 16, 200, 36],
        "Continue",
        true,
        Act::Close,
    )?;
    c.finish(y + 16 + 36 + PAD)
}

#[test]
fn live_about_fits_at_double_scale() -> Result<()> {
    let specs = Specs::read();
    assert!(!specs.build.is_empty() && !specs.system_type.is_empty());
    let ui = Ui::new()?;
    for tone in [0xffffff, 0x101014] {
        let look = Look::new(|_| None, tone);
        let frame = about(&ui, look, &specs, None, None)?;
        let (w, h) = frame.tree.size();
        if tone == 0xffffff
            && let Some(dir) = std::env::var_os("GLASS_V6_PROOF")
        {
            let pixels = ui.offscreen(&frame.tree, 200)?;
            glass_ui::diagnostics::png(
                &std::path::PathBuf::from(dir).join("about6.png"),
                w * 2,
                h * 2,
                pixels,
            )?;
        }
        assert!(w * 2 <= 2880 && h * 2 <= 1800 - 120);
        assert_eq!(frame.hits.len(), 10);
        for (key, [x, y, width, height], _) in frame.hits {
            assert!(x + width <= w && y + height <= h);
            assert_eq!(
                about(&ui, look, &specs, Some(key), None)?.tree.size(),
                (w, h)
            );
        }
    }
    Ok(())
}

/// The laptop costs no height, its parts win the pointer over what they lie on, and pointing at a card lights them.
#[test]
fn the_laptop_is_a_map_and_about_keeps_its_size() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (look, specs) = (Look::new(|_| None, 0x101014), Specs::fixture());
    let mut laptop = Laptop::new(1., accent(), true);
    let render = |l: &Laptop, hover| about(&ui, look, &specs, hover, Some(l));
    let plain = about(&ui, look, &specs, None, None)?.tree.size();
    let frame = render(&laptop, None)?;
    let (w, h) = frame.tree.size();
    assert!(w == plain.0 && h <= plain.1, "{h} {}", plain.1);
    assert_eq!(frame.hits[0].2, Act::Close);
    let keys = frame.keys();
    let first = keys.iter().position(|k| on_laptop(*k)).ok_or("stage")?;
    assert!(keys[first..].iter().all(|k| on_laptop(*k)), "last for Tab");
    for (key, act) in [
        (CHIP, Act::Tasks),
        (GRAPHICS, Act::Tasks),
        (MEMORY, Act::Tasks),
        (DISPLAY, Act::Display),
        (STORAGE, Act::Storage),
        (BATTERY, Act::Battery),
    ] {
        assert_eq!(frame.act(key), Some(act));
        let lit = render(&laptop, Some(key))?;
        assert_eq!(lit.tree.size(), (w, h));
        let spot = pointed(Some(key), &laptop.boxes()).ok_or("spot")?;
        assert!(lit.tree.rect_of(LIT + spot.index()).is_some());
        assert_eq!(lit.act(SPOT + spot.index()), Some(act), "same page");
    }
    for (spot, _) in laptop.boxes() {
        let [x, y] = laptop.anchor(spot).map(|v| v as i32);
        let [left, top, ..] = frame.tree.rect_of(LAPTOP).ok_or("picture")?;
        let hit = frame.tree.hit(left as i32 + x, top as i32 + y, &keys);
        if matches!(spot, Spot::Port(_)) {
            assert_eq!(frame.act(SPOT + spot.index()), Some(Act::Turn));
        }
        assert_eq!(hit, Some(SPOT + spot.index()), "{spot:?}");
    }
    // Every point of the red dot closes, although the stage reaches under it.
    let [x, y, dw, dh] = frame.tree.rect_of(101).ok_or("dot")?.map(|v| v as i32);
    for at in [[0, 0], [dw / 2, dh / 2], [dw - 1, dh - 1]] {
        let hit = frame.tree.hit(x + at[0], y + at[1], &keys);
        assert_eq!(hit.and_then(|k| frame.act(k)), Some(Act::Close), "{at:?}");
    }
    // The bare stage is held to turn it; it is not a way out of About.
    let [x, y, ..] = frame.tree.rect_of(STAGE).ok_or("stage")?;
    let corner = frame.tree.hit(x as i32 + 1, y as i32 + 60, &keys);
    assert_eq!(corner.and_then(|k| frame.act(k)), Some(Act::Turn));
    // Nothing is named while it turns.
    laptop.drag(40., 0.);
    let turning = render(&laptop, Some(CHIP))?;
    assert!(!turning.keys().iter().any(|k| *k >= SPOT && on_laptop(*k)));
    assert!(turning.tree.rect_of(LIT).is_none());
    Ok(())
}
