//! About This Laptop (V1's approved v3 layout, enhanced) and What's New.
use crate::about::{Specs, gb, short_chip, short_gpu};
use crate::{Act, BLUE, Frame, Look, MARGIN, Parts, Result, badge, center, rect, text};
use glass_ui::{Node, Role, Ui};

pub const WIDTH: u32 = 448;
const PAD: u32 = 24;
const INNER: u32 = WIDTH - 2 * PAD;
const RADIUS: f32 = 26.;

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

/// One spec tile: coloured icon, small title, value, detail.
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
) -> Result<()> {
    let tile = rect(w, 72, c.look.tile(), 14.)?.keyed(key);
    c.add(x, y, tile);
    c.add(x + 12, y + 14, badge(c.ui, glyph, color, 32, key + 1)?);
    c.label(key + 3, x + 56, y + 11, title, 11., 400, w - 66, true)?;
    c.label(key + 4, x + 56, y + 27, value, 14., 600, w - 66, false)?;
    c.label(key + 5, x + 56, y + 47, sub, 11., 400, w - 66, true)?;
    Ok(())
}

pub fn about(ui: &Ui, look: Look, s: &Specs, hover: Option<usize>) -> Result<Frame> {
    let mut c = Canvas {
        ui,
        look,
        hover,
        parts: vec![],
        hits: vec![],
    };
    c.close(100)?;
    let icon = badge(ui, '\u{e7f8}', 0xff3478f6, 52, 110)?;
    c.add(PAD + 24, 28, icon);
    c.label(113, PAD + 90, 29, &s.model, 19., 600, INNER - 90, false)?;
    let edition = s.windows_short();
    c.label(
        114,
        PAD + 90,
        57,
        &format!("{edition} · Glass V2"),
        12.,
        400,
        INNER - 90,
        true,
    )?;

    let w = (INNER - 8) / 2;
    let (r, l) = (PAD, PAD + w + 8);
    let chip = short_chip(&s.chip);
    spec(
        &mut c,
        120,
        r,
        96,
        w,
        '\u{e950}',
        0xff0a84ff,
        "Chip",
        if chip.is_empty() { "–" } else { &chip },
        &format!("{} threads", s.threads),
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
        &mut c, 130, l, 96, w, '\u{e7fc}', 0xff30b158, "Graphics", &gpu, &gsub,
    )?;
    spec(
        &mut c,
        140,
        r,
        176,
        w,
        '\u{e964}',
        0xffaf52de,
        "Memory in use",
        &gb(s.memory.1, false),
        &format!("of {}", gb(s.memory.0, true)),
    )?;
    let (res, hz) = s.display.split_once(" · ").unwrap_or((&s.display, ""));
    spec(
        &mut c, 150, l, 176, w, '\u{e7f4}', 0xffff9500, "Display", res, hz,
    )?;

    // Storage and battery share one tile: two labelled bars.
    let y = 256;
    c.add(PAD, y, rect(INNER, 92, look.tile(), 14.)?.keyed(160));
    let (total, free) = s.storage;
    let used = if total == 0 {
        0.
    } else {
        1. - free as f32 / total as f32
    };
    c.label(161, PAD + 16, y + 12, "Storage", 13., 600, 120, false)?;
    let right = if total > 0 {
        format!("{} free of {}", gb(free, false), gb(total, true))
    } else {
        String::new()
    };
    let rn = text(ui, &right, 11., 400, 220, look.muted())?.keyed(162);
    let rw = rn.size().0;
    c.add(PAD + INNER - 16 - rw, y + 14, rn);
    c.add(
        PAD + 16,
        y + 34,
        rect(INNER - 32, 8, look.track(), 4.)?.keyed(163),
    );
    c.add(
        PAD + 16,
        y + 34,
        rect(INNER - 32, 8, 0xff0a84ff, 4.)?
            .filled(used.clamp(0., 1.))?
            .keyed(164),
    );
    c.label(165, PAD + 16, y + 52, "Battery", 13., 600, 120, false)?;
    let (level, state) = match s.battery {
        Some((p, true)) => (p, format!("{p}% · Charging")),
        Some((p, false)) => (p, format!("{p}%")),
        None => (0, "No battery".into()),
    };
    let bn = text(ui, &state, 11., 400, 220, look.muted())?.keyed(166);
    let bw = bn.size().0;
    c.add(PAD + INNER - 16 - bw, y + 54, bn);
    c.add(
        PAD + 16,
        y + 74,
        rect(INNER - 32, 8, look.track(), 4.)?.keyed(167),
    );
    let green = if level < 20 { 0xffff453a } else { 0xff30c759 };
    c.add(
        PAD + 16,
        y + 74,
        rect(INNER - 32, 8, green, 4.)?
            .filled(f32::from(level.min(100)) / 100.)?
            .keyed(168),
    );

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
    let mut top = y + 100;
    for (key, title, rows) in [
        (
            180,
            "Device specifications",
            &[
                ("Processor", chip_lines.0),
                ("Installed RAM", ram.as_str()),
                ("System type", s.system_type),
                ("Pen and touch", s.touch),
                ("BIOS version", s.firmware.as_str()),
            ][..],
        ),
        (
            200,
            "Windows specifications",
            &[
                ("Edition", edition.as_str()),
                ("Version", s.version.as_str()),
                ("OS build", s.build.as_str()),
            ][..],
        ),
    ] {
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
        let frame = about(&ui, look, &specs, None)?;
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
        assert_eq!(frame.hits.len(), 4);
        for (key, [x, y, width, height], _) in frame.hits {
            assert!(x + width <= w && y + height <= h);
            assert_eq!(about(&ui, look, &specs, Some(key))?.tree.size(), (w, h));
        }
    }
    Ok(())
}
