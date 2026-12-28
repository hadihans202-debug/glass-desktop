//! The card that grows out of the island when he plugs in: a liquid battery, the watts going
//! in and the time left. It is drawn once; only its words and waves change while it is up.
use super::activity_draw::{CARD_W, card_plate};
use super::*;
use glass_sys::ports::Plug;
use glass_sys::status::Cell;

pub(crate) const FRAME: usize = 5300;
pub(crate) const LIQUID: usize = 5301;
pub(crate) const WAVES: [usize; 2] = [5302, 5303];
const BODY: usize = 5304;
pub(crate) const PERCENT: usize = 5310;
const LINES: usize = 5311;
const SOCKET: usize = 5320;
const NUB: usize = 5305;
pub(crate) const RIM: usize = 5306;
pub(crate) const STREAK: usize = 5307;
pub(crate) const GLEAM: usize = 5308;
/// The glass cell, in DIP.
pub(crate) const CELL: [u32; 2] = [64, 92];
/// One wave is this long; its strip holds three.
pub(crate) const WAVE: u32 = 64;
const WAVE_H: u32 = 8;
const GREEN: u32 = 0xff23d762;
const AMBER: u32 = 0xffffb020;

/// What the card says.
#[derive(Debug, PartialEq)]
pub(crate) struct Says {
    pub percent: u8,
    pub lines: Vec<String>,
    /// The charger gives less than the laptop uses.
    pub weak: bool,
}

/// "25 min", "1 h 10": rounded to 5 minutes above 20.
fn span(minutes: f64) -> String {
    let mut m = (minutes.round() as u64).max(1);
    if m > 20 {
        m = (m + 2) / 5 * 5;
    }
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m:02}"),
    }
}

/// Minutes from where it is to `percent` of full. Above 80 % it goes in at half the power.
// shortcut: a fixed taper; read the real curve if the times are felt to be wrong.
fn minutes(cell: &Cell, rate_mw: f64, percent: u8) -> Option<f64> {
    let full = f64::from(cell.full_mwh);
    let now = f64::from(cell.now_mwh);
    let to = full * f64::from(percent) / 100.;
    let knee = full * 0.8;
    let fast = (to.min(knee) - now).max(0.);
    let slow = (to - now.max(knee)).max(0.);
    let total = (fast + 2. * slow) / rate_mw * 60.;
    (total > 0.).then_some(total)
}

/// `paused`: ModePicker holds the charge back while the laptop is hot.
pub(crate) fn says(cell: Option<Cell>, limit: Option<u8>, paused: bool) -> Option<Says> {
    let cell = cell.filter(|c| c.full_mwh > 0)?;
    let percent = cell.percent.unwrap_or_else(|| {
        (f64::from(cell.now_mwh) / f64::from(cell.full_mwh) * 100.)
            .round()
            .min(100.) as u8
    });
    let cap = limit.unwrap_or(100);
    let mut says = Says {
        percent,
        lines: Vec::new(),
        weak: false,
    };
    let watts = |mw: i32| (f64::from(mw.unsigned_abs()) / 1000.).round() as u32;
    match cell.rate_mw {
        Some(mw) if mw < 0 && cell.ac != Some(false) => {
            says.weak = true;
            says.lines.push(format!(
                "Uses {} W more than the charger gives",
                watts(mw).max(1)
            ));
        }
        _ if paused && cell.ac != Some(false) => {
            says.lines.push("Charging rests: the laptop is hot".into());
        }
        _ if limit.is_some() && percent >= cap && cell.rate_mw.is_none_or(|mw| mw < 1000) => {
            says.lines.push("Plugged in · resting at your limit".into());
        }
        Some(mw) if mw > 0 => {
            says.lines.push(format!("{} W into the battery", watts(mw)));
            let rate = f64::from(mw);
            let first = cap.min(80);
            if percent < first
                && let Some(m) = minutes(&cell, rate, first)
            {
                says.lines.push(format!("{first} % in about {}", span(m)));
            }
            if limit.is_some() {
                says.lines.push(format!("Stops at {cap} %"));
            } else if let Some(m) = minutes(&cell, rate, 100).filter(|_| percent < 100) {
                says.lines.push(format!("Full in about {}", span(m)));
            }
        }
        _ => says.lines.push("Reading the charger...".into()),
    }
    Some(says)
}

/// Where the liquid's top lies under the top of the cell, in DIP.
pub(crate) fn top(percent: u8) -> u32 {
    top_in(CELL[1], percent)
}
/// [`top`] in a glass `tall` DIP high.
pub(crate) fn top_in(tall: u32, percent: u8) -> u32 {
    let room = tall - WAVE_H / 2;
    tall - room * u32::from(percent.min(100)) / 100
}

/// A wave strip three waves long, drawn once: the liquid's colour under a sine edge.
fn wave(argb: u32, phase: f32) -> Result<Node> {
    let (w, h) = (3 * WAVE * 2, WAVE_H * 2);
    let key = [8, argb, phase.to_bits(), w, h, 0, 0];
    let bgra = cached(key, || {
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let turn = (x as f32 / (2 * WAVE) as f32 + phase) * std::f32::consts::TAU;
                let edge = h as f32 * 0.5 - turn.sin() * h as f32 * 0.3;
                let a = ((y as f32 + 0.5 - edge).clamp(0., 1.) * (argb >> 24) as f32) as u32;
                bgra.extend([0, 8, 16].map(|s| (((argb >> s) & 255) * a / 255) as u8));
                bgra.push(a as u8);
            }
        }
        bgra
    });
    Ok(Node::leaf(
        3 * WAVE,
        WAVE_H,
        Paint::Image {
            width: w,
            height: h,
            bgra,
        },
    )?)
}

/// The liquid: everything below `top`, with two waves that drift against each other. It is a
/// layer of its own, as tall as the cell, so it rises and sloshes as one.
pub(crate) fn liquid([w, h]: [u32; 2], percent: u8, colour: u32) -> Result<Node> {
    let y = top_in(h, percent);
    let mut parts = Vec::new();
    let body = y + WAVE_H / 2;
    if body < h {
        parts.push((
            0,
            body,
            shape(rect(0, 0, w, h - body), colour & 0xd9ffffff, 0., None)?.keyed(BODY),
        ));
    }
    for (i, (id, phase)) in WAVES.into_iter().zip([0., 0.5]).enumerate() {
        let alpha = [0xd9, 0x73][i];
        let strip = wave(colour & 0x00ffffff | alpha << 24, phase)?.keyed(id);
        parts.push((
            0,
            (y + WAVE_H / 2 - WAVE_H).min(h - WAVE_H),
            strip.horizontal_viewport(w)?,
        ));
    }
    Ok(Node::leaf(w, h, Paint::Empty)?
        .keyed(LIQUID)
        .transparent()
        .with_children(parts)?)
}

/// The card. A click anywhere on it opens the Battery menu.
pub(crate) fn charge_card(
    ui: &Ui,
    s: &Settings,
    says: &Says,
    charger: Option<Plug>,
) -> Result<Node> {
    let light = s.enabled(LIGHT);
    let colour = if says.weak { AMBER } else { GREEN };
    let (fill, ink, _) = album_plate(colour, light, true);
    let [w, h] = CELL;
    let mut c = Scene::new(rect(10, 10, CARD_W, 1000));
    let (x, y) = (32, 30);
    // The nub, then the glass cell: a rim and one streak of light, nothing behind the words.
    c.add(
        rect(x + w / 2 - 12, y - 5, 24, 6),
        NUB,
        quiet(ink, 0x8c),
        3.,
    )?;
    let cell = rect(x, y, w, h);
    c.place(
        x,
        y,
        Node::leaf(
            w,
            h,
            Paint::Rect {
                argb: 0,
                radius: 14.,
                border: None,
            },
        )?
        .keyed(FRAME)
        .transparent()
        // Its round corners cut the liquid and the waves that run past its sides.
        .continuous(true)
        .with_children(vec![(0, 0, liquid(CELL, says.percent, colour)?)])?,
    )?;
    c.place(
        x,
        y,
        shape(cell, 0x10ffffff, 14., Some(quiet(ink, 0x8c)))?.keyed(RIM),
    )?;
    c.add(rect(x + 9, y + 10, 5, h - 24), STREAK, 0x38ffffff, 2.5)?;
    c.place(x, y, glass_ui::face_gleam(w, 14., GLEAM)?)?;
    let left = x + w + 20;
    let room = 10 + CARD_W - 20 - left;
    c.place(left, y - 6, percent(ui, says.percent, ink)?)?;
    let mut line = y + 40;
    for (i, text) in says.lines.iter().enumerate() {
        let ink = match i {
            0 if says.weak => AMBER,
            0 => ink,
            _ => quiet(ink, 0xd9),
        };
        let words = ui.label(text, 13., if i == 0 { 600 } else { 400 }, room, true, ink)?;
        let tall = words.size().1;
        c.place(left, line, words.keyed(LINES + i))?;
        line += tall + 2;
    }
    let mut bottom = (y + h).max(line);
    if let Some(plug) = charger {
        bottom += 8;
        let side = glass_ui::laptop_side(plug.socket(), ink, GREEN, SOCKET)?;
        let (sw, sh) = side.size();
        c.place(x, bottom, side)?;
        let words = ui.label(
            plug.title(),
            12.,
            400,
            10 + CARD_W - 20 - x - sw - 12,
            true,
            quiet(ink, 0xd9),
        )?;
        let tall = words.size().1;
        c.place(
            x + sw + 12,
            bottom + sh.saturating_sub(tall) / 2,
            words.keyed(SOCKET + 20),
        )?;
        bottom += sh.max(tall);
    }
    let end = bottom + 26;
    card_plate(s, c, end, fill, colour)
}

/// Once, when the card comes: the liquid rises and sloshes, the waves drift for as long as the
/// card stays, and one band of light crosses the glass.
pub(crate) fn motion(
    host: &mut glass_ui::Host,
    percent: u8,
    motion: glass_ui::Motion,
    fps: u32,
) -> Result<()> {
    if !motion.live || motion.instant || motion.fade {
        return Ok(());
    }
    let under = (CELL[1] - top(percent)) as f32;
    host.arrive(LIQUID, [0., under], motion)?;
    let slosh = [
        ([1., 1.], 250.),
        ([1.04, 0.96], 420.),
        ([0.98, 1.02], 600.),
        ([1., 1.], 800.),
    ];
    host.squash_keys(LIQUID, [0.5, 1.], &slosh, motion)?;
    drift(host, fps)?;
    host.gleam_sweep(GLEAM, motion)?;
    Ok(())
}
/// One drift of the waves takes this long.
pub(crate) const DRIFT_MS: u64 = 6_000;
/// Each wave travels one whole wavelength, so starting again from its place shows no seam.
pub(crate) fn drift(host: &glass_ui::Host, fps: u32) -> Result<()> {
    let fps = if fps >= 60 { 60 } else { 30 };
    let (x, linear, one) = (glass_ui::Axis::X, glass_ui::Curve::Linear, WAVE as f32);
    let seconds = DRIFT_MS as f32 / 1000.;
    // One call each: a second animation on the same property would replace the first (B107).
    host.roll_from(WAVES[0], x, [0., -one], seconds, linear, fps)?;
    host.roll_from(WAVES[1], x, [-one, 0.], seconds, linear, fps)?;
    Ok(())
}
/// The big percent, alone in its layer so that it can count up.
pub(crate) fn percent(ui: &Ui, value: u8, ink: u32) -> Result<Node> {
    Ok(ui
        .label(&format!("{value}%"), 34., 600, 160, true, ink)?
        .keyed(PERCENT))
}
/// The ink of the card's words.
pub(crate) fn ink(s: &Settings, weak: bool) -> u32 {
    album_plate(if weak { AMBER } else { GREEN }, s.enabled(LIGHT), true).1
}
/// Where the count-up starts: a little below, with as many digits (its layer keeps its size).
pub(crate) fn count_from(to: u8) -> u8 {
    let floor = match to {
        100 => 100,
        10.. => 10,
        _ => 0,
    };
    to.saturating_sub(18).max(floor)
}

#[cfg(test)]
fn cell(percent: u8, rate_mw: Option<i32>) -> Cell {
    Cell {
        percent: Some(percent),
        ac: Some(true),
        charging: rate_mw.is_some_and(|r| r > 0),
        rate_mw,
        now_mwh: u32::from(percent) * 700,
        full_mwh: 70_000,
    }
}
#[test]
fn the_time_left_slows_over_eighty_and_stops_at_the_limit() {
    let of = |p, r, limit| {
        says(Some(cell(p, r)), limit, false)
            .expect("a battery")
            .lines
    };
    let hot = says(Some(cell(60, Some(0))), Some(40), true).expect("a battery");
    assert_eq!(hot.lines, ["Charging rests: the laptop is hot"]);
    assert_eq!(
        of(40, Some(60_000), None),
        [
            "60 W into the battery",
            "80 % in about 30 min",
            "Full in about 55 min"
        ]
    );
    assert_eq!(
        of(90, Some(30_000), None),
        ["30 W into the battery", "Full in about 30 min"],
        "over 80 at half power"
    );
    assert_eq!(
        of(40, Some(60_000), Some(80)),
        [
            "60 W into the battery",
            "80 % in about 30 min",
            "Stops at 80 %"
        ]
    );
    assert_eq!(
        of(40, Some(60_000), Some(60)),
        [
            "60 W into the battery",
            "60 % in about 14 min",
            "Stops at 60 %"
        ]
    );
    assert_eq!(
        of(80, Some(0), Some(80)),
        ["Plugged in · resting at your limit"]
    );
    assert_eq!(of(40, None, None), ["Reading the charger..."]);
    assert_eq!(of(40, Some(0), None), ["Reading the charger..."]);
    let weak = says(Some(cell(40, Some(-8_000))), None, false).expect("a battery");
    assert!(weak.weak);
    assert_eq!(weak.lines, ["Uses 8 W more than the charger gives"]);
    let mut gone = cell(40, Some(60_000));
    gone.full_mwh = 0;
    assert_eq!(says(Some(gone), None, false), None);
    assert_eq!(says(None, None, false), None);
    assert_eq!(span(70.), "1 h 10");
    assert_eq!(span(120.), "2 h");
}
#[test]
fn the_charge_card_holds_its_words_and_its_liquid() -> Result<()> {
    let ui = Ui::new_proof()?;
    for percent in [100, 75, 25, 4] {
        for light in [false, true] {
            let mut s = Settings::default();
            if light {
                s.options.insert("bar_light".into(), "1".into());
            }
            for rate in [Some(62_000), Some(-200_000), None] {
                let says = says(Some(cell(percent, rate)), Some(80), false).expect("a battery");
                for scale in [100, 200] {
                    // (Placing fails when something does not fit the plate.)
                    let tree = charge_card(&ui, &s, &says, Some(Plug::Barrel))?;
                    let host = ui.host(glass_ui::Kind::Bar, &tree, scale, false)?;
                    for id in [FRAME, LIQUID, WAVES[0], WAVES[1], PERCENT, GLEAM] {
                        assert!(host.layer(id).is_ok(), "{id} at {percent}");
                    }
                    assert!(host.layer(FRAME)?.Clip().is_ok());
                    // The waves can be set off again and again while the card stays.
                    drift(&host, 60)?;
                    drift(&host, 30)?;
                }
            }
        }
    }
    assert!(top(75) < top(25), "a fuller cell stands higher");
    assert_eq!(count_from(100), 100);
    assert_eq!(count_from(12), 10);
    assert_eq!(count_from(64), 46);
    Ok(())
}
