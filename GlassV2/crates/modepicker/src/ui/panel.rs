//! V1 ControlPanel: the home page (header, PlanHero, tiles, battery module) and its pages, with
//! the Optimise / planner / System check pages (V1 TunePage and friends). Same sizes as V1.
use super::look::*;
use super::{
    Act, DOT, Model, Status, View, all_chips, battery_line, day_time, mode_look, mode_title,
    pictures, plan_desc, plan_facts, plan_look, plan_title, reason_text, run_end_text, run_time,
    size, source_text, stat_cells,
};
use crate::core::{self, CHARGES, Plan};
use crate::extras::{Kind, Switch, Tab, switches};
use crate::planner::{check, plan as planner};
use crate::stats::RunEnd;
use glass_ui::{Role, Ui};
use std::time::Duration;

mod battery_graph;
mod blocks;
mod health_card;
mod lid;
pub(super) mod live_graph;
mod mode_preview;
mod run_use;
pub(super) mod space;
mod timed;
use battery_graph::session_graph;
pub use battery_graph::{BEAD, BEAD_W, SAYS, STEM, mode_at, touched};
pub use mode_preview::{Preview, line_label, time_label};
pub use run_use::{RunUse, moves as use_moves, sample as sample_use, started, stop as use_stop};
pub use timed::can_end;

pub const W: u32 = 420;
const PAD: u32 = 14;
const GAP: u32 = 12;
const INNER: u32 = W - 2 * PAD;
const RADIUS: f32 = 20.;
const ROW_H: u32 = 56;
const ROW_GAP: u32 = 8;
/// The fixed header of a page, and where its content starts (12 DIP below, the fade's room).
const HEAD: u32 = 68;
/// Room kept between the card and the work area's edges.
const MARGIN: u32 = 12;
/// Keys for parts that move between renders (FLIP follows them).
const HERO: usize = 10;
/// The hero's rim, one key per plan (900 + cell + 1; 900 = no plan).
const RIM: usize = 900;
/// The plan card's second line: only a hovered plan has words for it.
const SETS: usize = 12;
/// The header and tab strip of pages that are tabs of one another: the same keys on each, so
/// they stand still while what is under them turns, and the selected pill slides.
const CHROME: usize = 90_000;
/// The plan's name in the header and on its card, and the card's status: a key per word, so an
/// old word leaves before the new one shows (`Canvas::word`). 40 keys each.
const WORDS: usize = 98_000;
const BLOB: usize = 11;

/// The whole panel for `m.view`, at the bottom of a window `room` DIP high (0: its own height).
pub fn render(ui: &Ui, t: Theme, m: &Model, hover: Option<usize>, room: u32) -> Result<Frame> {
    let mut c = Canvas::new(ui, t, hover, 1000 * (m.view as usize + 1));
    c.page_out = m.motion.page_out;
    c.limit = m.max_h.saturating_sub(2 * MARGIN);
    let h = match m.view {
        View::Home => home(&mut c, m)?,
        View::Alerts | View::System | View::Animations | View::Hardware => settings(&mut c, m)?,
        View::Sound => sound_page(&mut c, m)?,
        View::Tools => super::pages2::tools(&mut c, m)?,
        View::Wifi => super::pages2::wifi(&mut c, m)?,
        View::LidPick => lid::pick_page(&mut c, m)?,
        v => draw_page(&mut c, m, &page(m, v))?,
    };
    c.finish(W, h, RADIUS, room)
}

fn header_button(c: &mut Canvas, slot: u32, g: char, act: Act, name: &str) -> Result<()> {
    let x = W - PAD - 28 * (slot + 1) - 4 * slot;
    let id = c.key();
    c.hover_rect(id, [x, 12, 28, 28], 0, c.t.card_hover, 14.)?;
    c.glyph([x, 12, 28, 28], g, 12., c.t.text)?;
    c.hit(id, [x, 12, 28, 28], act, name, Role::Button)
}

/// V1 ActiveTag: a pill with the accent dot and "Active" (or `label`). Always takes its keys.
fn active_tag(c: &mut Canvas, x: u32, y: u32, show: bool, label: &str) -> Result<u32> {
    let t = c.t;
    let (tw, _) = c.measure(label, TAG)?;
    let w = tw + 24;
    let k = [c.key(), c.key(), c.key()];
    if show {
        c.rect_keyed(k[0], [x, y, w, 18], t.card_on, 9., None)?;
        c.rect_keyed(k[1], [x + 8, y + 6, 6, 6], t.ink(GREEN), 3., None)?;
        let n = c.label(label, TAG, tw, t.text)?;
        let nh = n.size().1;
        c.put(k[2], x + 18, y + 18u32.saturating_sub(nh) / 2, n);
    }
    Ok(w)
}

// ---- Home ----

fn home(c: &mut Canvas, m: &Model) -> Result<u32> {
    let t = c.t;
    let plans = m.plans();
    let cur = m.current(&plans);
    let (accent, _) = look_of(m, &plans, pending(m, &plans).or(cur));
    // Centred in the name's band.
    c.rect(18, 14 + (24 - 8) / 2, 8, 8, t.hue(accent), 4.)?;
    c.text_mid(
        34,
        14,
        W - 34 - PAD - 5 * 32,
        24,
        &shown_title(m, &plans, cur),
        ROW_TITLE,
        t.text,
    )?;
    let named = pending(m, &plans)
        .or(cur)
        .map_or(0, |i| plans[i].0 as usize + 1);
    c.word(WORDS + named);
    header_button(c, 0, '\u{e711}', Act::Close, "Close (Esc)")?;
    header_button(c, 1, '\u{e713}', Act::Open(View::Alerts), "Settings")?;
    header_button(c, 2, '\u{e8a7}', Act::GHelper, "Open G-Helper")?;
    header_button(c, 3, '\u{e9d9}', Act::Open(View::Tune), "Optimise and plan")?;
    header_button(c, 4, '\u{e80a}', Act::Open(View::Tools), "Tools")?;
    // Under the header the home page scrolls on a short screen.
    c.head = 44;
    let mut y = 44 + FADE;
    hero(c, m, &plans, cur, y)?;
    y += 160 + GAP;
    tiles(c, m, y)?;
    y += 82 + GAP;
    sound(c, m, y)?;
    y += 84 + GAP;
    y += battery(c, m, y)? + GAP;
    c.section(700);
    small_tiles(c, m, y)?;
    y += 82 + GAP;
    // The AI features' suggestions (advisor::view).
    c.section(800);
    let advice = crate::advisor::view::home_row(m);
    y += option_row(c, PAD, y, INNER, ROW_H, &advice, false)? + 7;
    c.section(900);
    let id = c.key();
    let cx = W - PAD - 72;
    c.hover_rect(id, [cx, y, 72, 26], t.card, t.card_hover, 13.)?;
    c.text_center([cx, y, 72, 26], "History  ›", TILE_SUB, t.text)?;
    c.hit(
        id,
        [cx, y, 72, 26],
        Act::Open(View::History),
        "Recent mode changes (H)",
        Role::Button,
    )?;
    let (line, ink) = footer(m);
    c.text_mid(
        18,
        y,
        cx - 26,
        26,
        &line,
        FOOTER,
        ink.map_or(t.muted, |c| t.ink(c)),
    )?;
    Ok(y + 26 + 14)
}

fn look_of(m: &Model, plans: &[(Plan, i32)], cur: Option<usize>) -> (u32, char) {
    match cur {
        Some(i) => plan_look(plans[i].0),
        None => mode_look(
            &m.status
                .mode()
                .map(|x| m.status.name(x))
                .unwrap_or_default(),
        ),
    }
}

/// The plan being switched to.
fn pending(m: &Model, plans: &[(Plan, i32)]) -> Option<usize> {
    let s = m.switching.as_ref().filter(|s| !s.done)?;
    plans.iter().position(|p| p.0 == s.plan)
}
/// The name the header and the plan card show: the destination from the click on, else the
/// plan or mode in force.
fn shown_title(m: &Model, plans: &[(Plan, i32)], cur: Option<usize>) -> String {
    pending(m, plans)
        .or(cur)
        .map_or_else(|| m.friendly(), |i| plan_title(plans[i].0).to_owned())
}

/// The switch in progress, else unreadable settings, else why it is slow, else V1's last stretch
/// on battery (the keys are in the buttons' names). The line and its accent; None = muted.
fn footer(m: &Model) -> (String, Option<u32>) {
    if let Some(s) = &m.switching {
        return (s.line.clone(), (s.done && s.ok).then_some(GREEN));
    }
    if let Some(line) = m.status.settings_problem.or(m.settings_problem) {
        return (line.into(), None);
    }
    if let Some(line) = crate::ui::slow_line(m) {
        return (line, Some(AMBER));
    }
    match &m.status.last_session {
        Some(l) => (format!("Last on battery: {l}"), None),
        None => (String::new(), None),
    }
}

#[test]
fn home_footer_says_when_settings_could_not_be_read() {
    let mut m = Model::new(Default::default(), Default::default(), 1, false);
    m.status.last_session = Some("1h".into());
    assert_eq!(footer(&m).0, "Last on battery: 1h");
    m.status.settings_problem = Some("from state.txt");
    assert_eq!(footer(&m).0, "from state.txt");
    m.status.settings_problem = None;
    m.settings_problem = Some("from extras or ai");
    assert_eq!(footer(&m).0, "from extras or ai");
}

#[test]
fn home_footer_names_one_cause_of_slowness_in_order() {
    use crate::stats::{Battery, Memory, Timed};
    fn at<T>(value: T) -> Option<Timed<T>> {
        let at = std::time::Instant::now();
        Some(Timed { value, at })
    }
    let mut m = Model::new(Default::default(), Default::default(), 1, false);
    m.status.last_session = Some("1h".into());
    m.stats.battery = at(Battery {
        ac: Some(true),
        rate_mw: Some(-5000),
        ..Default::default()
    });
    m.stats.cpu_temp_c = at(96);
    m.stats.memory = at(Memory {
        load_pct: 93,
        avail_bytes: 0,
        total_bytes: 1,
    });
    assert_eq!(
        footer(&m).0,
        "Last on battery: 1h",
        "readings alone say nothing"
    );
    (m.stats.weak_charger, m.stats.cpu_hot, m.stats.memory_full) = (true, true, true);
    assert_eq!(footer(&m).0, "Charger too weak: battery still draining");
    m.status.trip = true;
    assert_eq!(footer(&m).0, "CPU very hot: 96 °C", "trip charge holds it");
    m.stats.cpu_hot = false;
    assert_eq!(footer(&m).0, "Memory almost full: 93%");
    m.status.settings_problem = Some("from state.txt");
    assert_eq!(footer(&m).0, "from state.txt", "settings beat slowness");
    m.switching = Some(crate::ui::Switching {
        plan: crate::core::Plan::Turbo,
        id: None,
        line: "Switching".into(),
        done: false,
        ok: false,
    });
    assert_eq!(footer(&m).0, "Switching");
    m.switching = None;
    m.status.settings_problem = None;
    m.status.game = true;
    assert_eq!(footer(&m).0, "Last on battery: 1h", "hidden in games");
    m.status.game = false;
    m.stats.memory = None;
    assert_eq!(footer(&m).0, "Last on battery: 1h", "no stale cause");
}

/// V1 PlanHero: the plan in force, its facts, and every plan as an icon in a track.
fn hero(
    c: &mut Canvas,
    m: &Model,
    plans: &[(Plan, i32)],
    cur: Option<usize>,
    y0: u32,
) -> Result<()> {
    let t = c.t;
    let (x0, w, h) = (PAD, INNER, 160);
    let pending = pending(m, plans);
    // Preview the destination immediately. Only the Active badge requires readback.
    let tint = t.hue(look_of(m, plans, pending.or(cur)).0);
    let plan = cur.map(|i| plans[i].0);
    let destination = pending.map(|i| plans[i].0).or(plan);
    // The fill is retained (a plan change tints it); the plan's rim is its own node per plan,
    // so the old rim fades out as the new one fades in.
    let fill = alpha(tint, if t.light { 0x2a } else { 0x3c });
    c.rect_keyed(HERO, [x0, y0, w, h], fill, 20., None)?;
    c.put(704, x0, y0, super::art::falloff(w, h, t)?);
    super::art::draw(c, destination, tint, x0, y0)?;
    let rim = glass_ui::Node::leaf(
        w,
        h,
        glass_ui::Paint::Rect {
            argb: 0,
            radius: 20.,
            border: Some(alpha(tint, 0x50)),
        },
    )?;
    c.put(RIM + pending.or(cur).map_or(0, |i| i + 1), x0, y0, rim);
    c.marks.tints = vec![(HERO, fill)];
    c.marks.plan = pending.or(cur);

    // Keep the sculpture clear of both copy and status indicators.
    let s = &m.status;
    let mut iy = y0 + 12;
    for (on, g) in [
        (m.ac(), '\u{e83e}'),
        (s.trip, '\u{e7c1}'),
        (s.calib > 0, '\u{e9d9}'),
    ] {
        let keys = [c.key(), c.key()];
        if on {
            let ix = x0 + w - 36;
            c.rect_keyed(keys[0], [ix, iy, 24, 24], t.card_on, 12., None)?;
            let icon = c.icon(g, 11., t.text)?;
            let (iw, ih) = icon.size();
            c.put(
                keys[1],
                ix + 24u32.saturating_sub(iw) / 2,
                iy + 24u32.saturating_sub(ih) / 2,
                icon,
            );
            iy += 32;
        }
    }

    let tx = x0 + 20;
    let copy = 184;
    let failed = m.switching.as_ref().is_some_and(|s| s.done && !s.ok);
    let timed_on = timed::on(m).filter(|_| pending.is_none());
    let ends = timed_on.map(|t| timed::words(&t, m.now_ms, s.game));
    let (says, rest, dot) = if pending.is_some() {
        (0, "Switching…", t.ink(AMBER))
    } else if failed {
        (1, "Not confirmed", t.ink(AMBER))
    } else if let Some(ends) = &ends {
        (2, ends.as_str(), t.ink(GREEN))
    } else if cur.is_some() {
        (3, "Active plan", t.ink(GREEN))
    } else {
        (4, "Current mode", t.muted)
    };
    c.rect(tx, y0 + 19, 6, 6, dot, 3.)?;
    let detail = if m.ac() {
        Some(format!("Limit {}", Status::pct(s.stop_at())))
    } else {
        pending
            .map(|i| plans[i].1)
            .or_else(|| s.mode())
            .and_then(|mode| m.time_left(mode))
            .map(|left| format!("{left} left"))
    };
    let time_key = c.key();

    let title = shown_title(m, plans, cur);
    let large = Font(24., 600);
    let font = if c.measure(&title, large)?.0 <= copy {
        large
    } else {
        TITLE
    };
    c.text_mid(tx, y0 + 32, copy, 36, &title, font, t.text)?;
    let name = WORDS + 40 + destination.map_or(0, |p| p as usize + 1);
    c.word(name);
    c.marks.names.push(name);
    // Its row of end times is open: that plan's icon leads the widened track.
    let picking = timed::picking(m, plans);
    let mut facts = destination.map_or_else(
        || {
            if plans.is_empty() {
                "G-Helper unavailable"
            } else {
                "Pick a plan below"
            }
            .to_owned()
        },
        |p| plan_facts(p).join(DOT),
    );
    if let Some(i) = picking {
        facts = format!("{} for how long?", plan_title(plans[i].0));
        if c.measure(&facts, FOOTER)?.0 > copy {
            facts = "For how long?".into();
        }
    }
    let line_key = c.key();
    c.marks.names.push(line_key);
    let rest_texts = [facts, String::new(), detail.unwrap_or_default()];
    let preview = Preview::new(m, plans, cur, [line_key, SETS, time_key], rest_texts);
    let mut taken = 0;
    for time in preview.times() {
        taken = taken.max(c.measure(time, FOOTER)?.0.min(mode_preview::TIME_W));
    }
    // The track: one cell per plan, the blob under the plan in force (or the one being asked for).
    let n = plans.len() as u32;
    let (kx, ky, width) = (x0 + 16, y0 + h - 52, (44 * n + 8).min(192));
    let blob = pending.or(cur);
    c.marks.blob = blob;
    // Divide the whole span at shared boundaries so even a three-plan
    // strip has no gaps or overlapping hit areas after integer rounding.
    let edge = |i: usize| kx + 4 + (width - 8) * i as u32 / n.max(1);
    let (cell_w, wide) = (
        edge(1) - edge(0),
        if picking.is_some() { w - 32 } else { width },
    );
    if n > 0 {
        let track = c.key();
        let well = if t.light { 0x50ffffff } else { 0xaa0d0d17 };
        if let Some(i) = picking {
            let next = c.keys_from(timed::KEYS);
            timed::choices(c, m, plans[i].0, [kx, ky, wide], wide - width)?;
            c.keys_from(next);
        }
        c.card(
            track,
            [kx, ky, wide, 40],
            if t.material.is_some() {
                thin(well)
            } else {
                well
            },
            14.,
            Some(alpha(t.text, 0x20)),
        )?;
    }
    if let Some(i) = blob {
        let tail = m.motion.blob_tail.filter(|j| *j < plans.len()).unwrap_or(i);
        let (left, right) = match picking {
            Some(_) => (kx + 4, kx + 4 + cell_w),
            None => (edge(i.min(tail)), edge(i.max(tail) + 1)),
        };
        let selected = mix(
            if t.light { 0xffffffff } else { 0xff161621 },
            tint,
            if t.light { 0.24 } else { 0.40 },
        );
        c.rect_keyed(
            BLOB,
            [left, ky + 4, right - left, 32],
            selected,
            10.,
            Some(alpha(0xffffffff, 0x48)),
        )?;
        c.marks.tints.push((BLOB, selected));
    }
    let mut hovered = None;
    for (i, (p, mode)) in plans.iter().enumerate() {
        let id = c.key();
        let mut cell = [edge(i), ky + 4, edge(i + 1) - edge(i), 32];
        let lit = picking.or(blob) == Some(i);
        if let Some(of) = picking {
            if of != i {
                // The others keep their keys for when the row closes.
                let _ = [c.key(), c.key(), c.key()];
                continue;
            }
            cell = [kx + 4, ky + 4, cell_w, 32];
            c.marks.leads = Some((id, edge(i) - edge(0)));
        }
        if c.hover == Some(id) {
            hovered = Some(*p);
        }
        c.marks.plan_icons.push(id);
        let on = if lit { 0 } else { t.card_hover };
        c.hover_rect(id, cell, 0, on, 10.)?;
        c.glyph(
            cell,
            plan_look(*p).1,
            16.,
            if lit { t.text } else { t.muted },
        )?;
        let of = timed_on.as_ref().filter(|t| t.mode == *mode);
        let hue = t.hue(plan_look(*p).0);
        timed::ring(c, cell, of.map(|t| (t, hue)), m.now_ms)?;
        c.hit(
            id,
            cell,
            Act::Plan(*p),
            &preview.says(*p).map_or_else(
                || format!("{} ({}) · {}", plan_title(*p), i + 1, plan_desc(*p)),
                |sets| {
                    let name = plan_title(*p);
                    format!("{name} ({}) · {} · sets {sets}", i + 1, plan_desc(*p))
                },
            ),
            Role::Button,
        )?;
    }
    // What the hovered plan would set, in place of the facts and the time.
    let [line, sets, time] = preview.texts(hovered);
    let sets = line_label(c.ui, t, sets)?;
    let (line, time) = (line_label(c.ui, t, line)?, time_label(c.ui, t, time)?);
    let (lh, th) = (line.size().1, time.size().1);
    let ly = y0 + 67 + 22u32.saturating_sub(lh) / 2;
    c.put(line_key, tx, ly, line);
    c.put(SETS, tx, ly + 15, sets);
    c.put(
        time_key,
        tx + copy - mode_preview::TIME_W,
        y0 + 12 + 20u32.saturating_sub(th) / 2,
        time,
    );
    c.marks.preview = preview;
    // The dot's words are always the plan in force's: a hover never touches them.
    let lw = copy - 12 - taken - 6;
    c.text_mid(tx + 12, y0 + 12, lw, 20, rest, FOOTER, t.muted)?;
    c.word(WORDS + 80 + says);
    Ok(())
}

/// V1's big tiles: Stay awake, Full charge, Optimize, Wi-Fi fix.
fn tiles(c: &mut Canvas, m: &Model, y: u32) -> Result<()> {
    let s = &m.status;
    let w = (INNER - 3 * GAP) / 4;
    let x = |i: u32| PAD + i * (w + GAP);
    let awake = m.more.awake;
    let timed = m.more.v2.awake.map(|r| r.line(m.now_ms));
    let on = awake.is_some() || timed.is_some();
    let speed = timed.unwrap_or_else(|| awake.map_or("Off".into(), |v| format!("{v:.1} MB/s")));
    tile(
        c,
        x(0),
        y,
        w,
        '\u{e708}',
        "Stay awake",
        &speed,
        on,
        Act::Open(View::Awake),
    )?;
    let trip = if s.calib > 0 {
        "Calibrating".to_owned()
    } else if s.trip {
        format!("On{DOT}100%")
    } else {
        "For a trip".to_owned()
    };
    let act = if s.calib > 0 {
        Act::CalibAsk
    } else {
        Act::Trip(!s.trip)
    };
    tile(c, x(1), y, w, '\u{e83e}', "Full charge", &trip, s.trip, act)?;
    tile(
        c,
        x(2),
        y,
        w,
        '\u{e90f}',
        "Optimize",
        "Temp files",
        false,
        Act::Optimize,
    )?;
    tile(
        c,
        x(3),
        y,
        w,
        '\u{e701}',
        "Wi-Fi fix",
        "Check and fix",
        false,
        Act::Open(View::Wifi),
    )
}

/// V1's small tiles: Shaders, Calibrate, Game clips, Notes, Snippets.
fn small_tiles(c: &mut Canvas, m: &Model, y: u32) -> Result<()> {
    let s = &m.status;
    let x = &m.more;
    c.rect(PAD, y, INNER, 82, c.t.card, 16.)?;
    let w = INNER / 5;
    let at = |i: u32| PAD + 1 + i * w;
    let counting = |b: Option<u64>, none: &str| match b {
        None => "Counting…".to_owned(),
        Some(0) => none.to_owned(),
        Some(b) => crate::extras::gb(b),
    };
    let shaders = counting(x.shaders, "0.0 GB");
    tile(
        c,
        at(0),
        y,
        w,
        '\u{e74d}',
        "Shaders",
        &shaders,
        false,
        Act::Open(View::Cleanup),
    )?;
    let cal = if s.calib > 0 {
        format!("Step {} of 3", s.calib)
    } else {
        m.stats
            .health_pct()
            .map_or("Battery gauge".into(), |h| format!("Health {h}%"))
    };
    tile(
        c,
        at(1),
        y,
        w,
        '\u{e9d9}',
        "Calibrate",
        &cal,
        s.calib > 0,
        Act::CalibAsk,
    )?;
    let clips = counting(x.clips, "None yet");
    tile(
        c,
        at(2),
        y,
        w,
        '\u{e714}',
        "Game clips",
        &clips,
        false,
        Act::Open(View::Clips),
    )?;
    tile(
        c,
        at(3),
        y,
        w,
        '\u{e70b}',
        "Notes",
        "Ctrl+Alt+N",
        false,
        Act::Open(View::Notes),
    )?;
    let saved = match x.v2.snippets.len() {
        0 => "Ctrl+Alt+V".to_owned(),
        n => format!("{n} saved"),
    };
    tile(
        c,
        at(4),
        y,
        w,
        '\u{e70f}',
        "Snippets",
        &saved,
        false,
        Act::Open(View::Snippets),
    )
}

/// V1 sound module (laid out like Control Center's sound tile): the speaker, "Sound", the
/// output and the level on one line with the way to the mixer, a plain track under it.
fn sound(c: &mut Canvas, m: &Model, y: u32) -> Result<()> {
    let t = c.t;
    c.rect(PAD, y, INNER, 84, t.card, 18.)?;
    // Not read yet: no number and an empty track, never a made-up 0 %.
    let level = m.more.sound.as_ref().map(|s| s.volume);
    let s = m.more.sound.clone().unwrap_or_default();
    let g = level_glyph(c.ui, t, s.muted)?;
    let glyph = c.key();
    let (gw, gh) = g.size();
    let gy = y + 10 + 24u32.saturating_sub(gh) / 2;
    c.put(glyph, PAD + 16 + 20u32.saturating_sub(gw) / 2, gy, g);
    let tw = c.text_mid(PAD + 40, y + 10, 60, 24, "Sound", MENU_BOLD, t.text)?;
    let id = c.key();
    let bx = PAD + INNER - 8 - 28;
    let ox = PAD + 40 + tw + 8;
    c.text_mid(ox, y + 10, bx - 48 - ox, 24, &s.output, TILE_SUB, t.muted)?;
    let k = c.key();
    if let Some(level) = level {
        let label = level_label(c.ui, t, level)?;
        let lh = label.size().1;
        c.put(k, bx - 44, y + 10 + 24u32.saturating_sub(lh) / 2, label);
    }
    c.hover_rect(id, [bx, y + 8, 28, 28], 0, t.card_hover, 14.)?;
    c.glyph([bx, y + 8, 28, 28], '\u{e76c}', 10., t.text)?;
    c.hit(
        id,
        [bx, y + 8, 28, 28],
        Act::Open(View::Sound),
        "Volume mixer",
        Role::Button,
    )?;
    volume_pill(
        c,
        [PAD + 16, y + 44, INNER - 32, 26],
        level,
        Act::Volume(None),
        if s.muted { "Volume, muted," } else { "Volume" },
        (glyph, k),
    )
}

/// Stat number `i` as the battery card draws it, at its cell's full width so a count-up that
/// gains a digit repaints only its sprite (no re-layout).
pub fn count_label(ui: &Ui, t: Theme, i: usize, s: &str) -> Result<glass_ui::Node> {
    let w = [44, 40, 60, 68][i];
    Ok(ui
        .label(s, MENU_BOLD.0, MENU_BOLD.1, w, true, t.text)?
        .fixed_width(w, glass_ui::Align::Start)?)
}
/// A volume row's "42%", right-aligned in a fixed 40 DIP (a drag repaints only its sprite).
pub fn level_label(ui: &Ui, t: Theme, level: u8) -> Result<glass_ui::Node> {
    Ok(ui
        .label(
            &format!("{level}%"),
            ROW_DESC.0,
            ROW_DESC.1,
            40,
            true,
            t.muted,
        )?
        .fixed_width(40, glass_ui::Align::End)?)
}
/// The speaker that says whether the sound is muted; the level beside it stays the level (as in
/// Control Center).
pub fn speaker(muted: bool) -> char {
    if muted { '\u{e74f}' } else { '\u{e767}' }
}
pub fn level_glyph(ui: &Ui, t: Theme, muted: bool) -> Result<glass_ui::Node> {
    let g = speaker(muted);
    // Updated in place while dragging. Host::replace requires a single leaf.
    Ok(ui.symbol(g, SMALL_ICON, t.text)?)
}

/// V1 VolumeRow: a pill track filled to the level; the fill's end is where the pointer is, so a
/// drag follows it 1:1 (the speaker and the level are on the line above). Without a level it is
/// only the track.
fn volume_pill(
    c: &mut Canvas,
    [x, y, w, h]: [u32; 4],
    level: Option<u8>,
    act: Act,
    name: &str,
    (glyph, label): (usize, usize),
) -> Result<()> {
    let t = c.t;
    let id = c.key();
    c.hover_rect(id, [x, y, w, h], t.card_on, t.card_hover, h as f32 / 2.)?;
    let fill = c.key();
    let Some(level) = level else {
        // (Without its `Slider` a press does nothing.)
        return c.hit(id, [x, y, w, h], act, name, Role::Slider);
    };
    let s = super::look::Slider {
        hit: id,
        fill,
        knob: None,
        label: Some(label),
        glyph: Some(glyph),
        x,
        w,
        min: 0,
        level,
    };
    // A full-width fill: a drag moves it with `fill_track`, no re-render.
    let fill = glass_ui::Node::leaf(
        w,
        h,
        glass_ui::Paint::Rect {
            argb: t.on,
            radius: h as f32 / 2.,
            border: None,
        },
    )?
    .filled(s.share(level))?;
    c.put(s.fill, x, y, fill);
    c.marks.sliders.push(s);
    c.hit(
        id,
        [x, y, w, h],
        act,
        &format!("{name} {level}%"),
        Role::Slider,
    )
}

#[allow(clippy::too_many_arguments)]
fn tile(
    c: &mut Canvas,
    x: u32,
    y: u32,
    w: u32,
    g: char,
    title: &str,
    status: &str,
    active: bool,
    act: Act,
) -> Result<()> {
    let t = c.t;
    let id = c.key();

    let (fill, ink) = if active {
        (t.on, t.on_ink)
    } else {
        (t.card_on, t.text)
    };
    if w < 80 {
        let color = match g {
            '\u{e74d}' => 0xffffad67,
            '\u{e9d9}' => 0xff64e5be,
            '\u{e714}' => 0xff82baff,
            '\u{e70b}' => 0xffffce64,
            _ => 0xffc7a7ff,
        };
        let color = t.hue(color);
        let icon = [x + (w - 32) / 2, y + 6, 32, 32];
        c.hover_rect(id, [x + 2, y + 3, w - 4, 76], 0, t.card_hover, 13.)?;
        c.bevel(icon, if active { fill } else { alpha(color, 0x30) }, 10.)?;
        c.glyph(icon, g, TILE_ICON, if active { ink } else { t.ink(color) })?;
        c.text_center([x + 2, y + 43, w - 4, 16], title, KEY, t.text)?;
        c.text_center([x + 2, y + 60, w - 4, 16], status, TILE_SUB, t.muted)?;
    } else {
        c.hover_rect(id, [x, y, w, 82], t.card, t.card_hover, 16.)?;
        c.disc(x + 10, y + 10, 30, fill, Some(g), TILE_ICON, ink)?;
        c.text(x + 10, y + 46, w - 20, title, MENU_BOLD, t.text)?;
        c.text(x + 10, y + 63, w - 20, status, TILE_SUB, t.muted)?;
    }
    c.hit(
        id,
        [x, y, w, 82],
        act,
        &format!("{title}: {status}"),
        Role::Button,
    )
}

/// One raster per current gauge, shared by hover, transitions and stat refreshes.
fn charge_arc(pct: u8, color: u32) -> std::sync::Arc<[u8]> {
    type Gauge = (u8, u32, std::sync::Arc<[u8]>);
    thread_local! {static GAUGE:std::cell::RefCell<Option<Gauge>>=const{std::cell::RefCell::new(None)};}
    let pct = pct.min(100);
    GAUGE.with_borrow_mut(|slot| {
        if let Some((level, ink, pixels)) = slot
            && (*level, *ink) == (pct, color)
        {
            return pixels.clone();
        }
        let pixels = std::sync::Arc::<[u8]>::from(raster_arc(pct, color));
        *slot = Some((pct, color, pixels.clone()));
        pixels
    })
}

fn raster_arc(pct: u8, color: u32) -> Vec<u8> {
    let mut pixels = vec![0; 84 * 84 * 4];
    let end = std::f32::consts::TAU * f32::from(pct.min(100)) / 100.;
    for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (i % 84) as f32 - 41.5;
        let y = (i / 84) as f32 - 41.5;
        let opacity = (4. - ((x * x + y * y).sqrt() - 37.5).abs()).clamp(0., 1.);
        if opacity == 0. {
            continue;
        }
        let angle = x.atan2(-y).rem_euclid(std::f32::consts::TAU);
        let ink = if angle < end { color } else { 0x40808080 };
        let a = ((ink >> 24) as f32 * opacity).round() as u32;
        p.copy_from_slice(&[
            ((ink & 255) * a / 255) as u8,
            (((ink >> 8) & 255) * a / 255) as u8,
            (((ink >> 16) & 255) * a / 255) as u8,
            a as u8,
        ]);
    }
    pixels
}

fn temperature_chart(c: &mut Canvas, m: &Model, by: u32) -> Result<()> {
    // The CPU temperature over the last 10 minutes, right of "CPU".
    let t = c.t;
    let temps = &m.stats.temps;
    if temps.len() >= 2 && m.stats.cpu_temp_c.is_some() {
        // A real chart: 16 DIP tall with a soft fill, 4 °C span at least (a flat line otherwise).
        let (sw, sh) = (30, 16);
        let (lo, hi) = temps
            .iter()
            .fold((u8::MAX, 0), |(a, b), &v| (a.min(v), b.max(v)));
        let span = f32::from(hi.saturating_sub(lo)).max(4.);
        let pts: Vec<(f32, f32)> = temps
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                (
                    1. + (sw as f32 - 2.) * i as f32 / (temps.len() - 1) as f32,
                    1. + (sh as f32 - 2.) * (1. - f32::from(v - lo) / span),
                )
            })
            .collect();
        let ink = alpha(t.muted, 0xc0);
        let (pw, ph, px) = line_image(sw, sh, &pts, ink, alpha(ink, 0x38), &[], 3);
        c.image([PAD + 104, by + 10, sw, sh], pw, ph, px)?;
    } else {
        c.key();
    }

    Ok(())
}

/// Pulse keeps the four live counters in their original update order. The limit moves up
/// alongside charge and health. Additional connected devices wrap inside the scrolling body.
fn battery(c: &mut Canvas, m: &Model, y: u32) -> Result<u32> {
    let t = c.t;
    let chips = all_chips(m);
    let h = 106 + 30 * chips.len().div_ceil(2) as u32;
    c.rect(PAD, y, INNER, h, t.card, 18.)?;
    let log = c.key();
    let log_box = [PAD + 4, y + 4, INNER - 118, 54];
    c.hover_rect(log, log_box, 0, t.card_hover, 14.)?;
    let pct = m.percent();
    let accent = t.ink(if pct.is_some_and(|p| p <= 20) {
        AMBER
    } else {
        0xff65dfba
    });
    let cell = pictures::on(m, "anim_cell");
    // The cell's own keys are taken either way, so what follows keeps its keys.
    let parts = [c.key(), c.key(), c.key()];
    let gauge = c.key();
    let (at, ink) = if cell {
        pictures::cell(c, m, [PAD + 12, y + 10], parts, gauge)?
    } else {
        c.put(
            gauge,
            PAD + 12,
            y + 10,
            glass_ui::Node::leaf(
                42,
                42,
                glass_ui::Paint::Image {
                    width: 84,
                    height: 84,
                    bgra: charge_arc(pct.unwrap_or(0), accent),
                },
            )?,
        );
        ([PAD + 12, y + 10, 42, 42], accent)
    };
    if m.stats
        .battery
        .is_some_and(|b| b.value.charging == Some(true))
        && pct.is_some_and(|v| v < 100)
    {
        c.pulse = Some(gauge);
    }
    c.glyph(
        at,
        if m.stats.battery.is_some_and(|b| b.value.ac == Some(true)) {
            '\u{e945}'
        } else {
            '\u{e83f}'
        },
        if cell { 16. } else { 18. },
        ink,
    )?;
    let source = crate::ui::source_line(m.stats.battery.map(|b| b.value));
    c.text_mid(
        PAD + 62,
        y + 10,
        114,
        24,
        &pct.map_or("—".into(), |n| format!("{n}%")),
        TITLE,
        t.text,
    )?;
    c.text_mid(PAD + 62, y + 34, 114, 16, &source, TILE_SUB, t.muted)?;
    c.text_mid(PAD + 180, y + 11, 82, 16, "Health", TILE_SUB, t.muted)?;
    c.text_mid(
        PAD + 180,
        y + 28,
        82,
        22,
        &m.stats.health_pct().map_or("—".into(), |n| format!("{n}%")),
        MENU_BOLD,
        t.text,
    )?;
    c.hit(
        log,
        log_box,
        Act::Open(View::Session),
        &format!("Battery log · {}", battery_line(m)),
        Role::Button,
    )?;
    c.rect(PAD + 12, y + 62, INNER - 24, 1, t.line, 0.)?;
    let by = y + 65;
    let views = [View::Cpu, View::Mem, View::Gpu, View::Limit];
    for (i, (v, l)) in stat_cells(m).iter().enumerate() {
        let shown = match &m.more.count {
            Some((p, from)) => crate::extras::count_text(&from[i], v, *p),
            None => v.clone(),
        };
        let id = c.key();
        let (bounds, x, top) = if i == 3 {
            let cx = PAD + INNER - 110;
            let bounds = [cx, y + 7, 100, 48];
            c.hover_rect(id, bounds, t.card_on, t.card_hover, 12.)?;
            c.glyph([cx + 78, y + 7, 18, 48], '\u{e76c}', 10., t.text)?;
            c.text_mid(cx + 10, y + 31, 72, 18, l, TAG, t.muted)?;
            (bounds, cx + 10, y + 13)
        } else {
            let cx = PAD + [6, 153, 270][i];
            let bounds = [cx, by, [145, 117, 116][i], 36];
            c.hover_rect(id, bounds, 0, t.card_hover, 10.)?;
            c.glyph(
                [cx + 5, by, 16, 36],
                ['\u{e9ca}', '\u{e950}', '\u{e7f4}'][i],
                SMALL_ICON,
                t.text,
            )?;
            let name = ["CPU", "Memory", "GPU"][i];
            let width = c.text_mid(cx + 25, by, 48, 36, name, TILE_SUB, t.muted)?;
            (bounds, cx + 30 + width, by + 9)
        };
        let k = c.key();
        c.put(k, x, top, count_label(c.ui, t, i, &shown)?);
        c.marks.counts.push(k);
        if i == 0 {
            temperature_chart(c, m, by)?;
        }
        c.hit(
            id,
            bounds,
            Act::Open(views[i]),
            &format!("{l} {v}"),
            Role::Button,
        )?;
    }
    let first_device = chips.len() - m.more.bt.len();
    c.section(500);
    for (i, chip) in chips.iter().enumerate() {
        let x = PAD + 10 + 188 * (i as u32 % 2);
        let top = y + 103 + 30 * (i as u32 / 2);
        if let Some((name, level)) = i.checked_sub(first_device).and_then(|j| m.more.bt.get(j)) {
            if i == first_device {
                c.section(600);
            }
            c.glyph([x, top, 20, 24], '\u{e702}', SMALL_ICON, t.text)?;
            let mut text = fit(name, 18);
            while text.chars().count() > 1 && c.measure(&text, TILE_SUB)?.0 > 91 {
                text = fit(name, text.chars().count() - 1);
            }
            c.text_mid(x + 23, top, 91, 24, &text, TILE_SUB, t.muted)?;
            c.text_mid(x + 118, top, 32, 24, &format!("{level}%"), KEY, t.text)?;
            c.bar(
                [x + 152, top + 10, 26, 4],
                t.card_on,
                t.ink(if *level <= 20 { AMBER } else { 0xff65dfba }),
                f32::from(*level) / 100.,
            )?;
        } else {
            let icon = match chip.as_str() {
                "Staying awake" => '\u{e708}',
                "Mic muted" => '\u{ec54}',
                "Alerts snoozed" => '\u{e7ed}',
                "Trip charge" => '\u{e7c1}',
                s if s.ends_with("pinned") => '\u{e718}',
                _ => '\u{e9d9}',
            };
            c.glyph([x, top, 20, 24], icon, SMALL_ICON, t.text)?;
            c.text_mid(x + 23, top, 155, 24, chip, TILE_SUB, t.text)?;
        }
    }
    Ok(h)
}

// ---- Pages ----

/// One V1 OptionRow on a page.
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub glyph: Option<char>,
    /// An app's own icon, in place of the glyph.
    pub icon: Option<glass_sys::pilot_data::Image>,
    pub title: String,
    pub desc: String,
    pub current: bool,
    pub act: Option<Act>,
    /// Opens another page (a chevron at the end).
    pub go: bool,
    pub estimate: Option<String>,
    /// The `current` pill's word; None = "Active".
    pub tag: Option<&'static str>,
    /// A delete button at the end of the row.
    pub remove: Option<Act>,
    /// A small button there instead: its word ("Try", "Calm"), what it does.
    pub tries: Option<(&'static str, Act)>,
    /// The green leaf on the row's icon: a calmed app.
    pub leaf: bool,
    /// Rows that change places keep their own keys, so each one slides to its new place.
    pub key: Option<usize>,
    /// The lid light's strip after the words: where its keys start, how full it is.
    pub strip: Option<(usize, u8)>,
    /// A thin bar along the row's foot: its share of the whole, 0 to 1.
    pub share: Option<f32>,
}
pub fn row(g: char, title: impl Into<String>, desc: impl Into<String>) -> Row {
    Row {
        glyph: Some(g),
        title: title.into(),
        desc: desc.into(),
        ..Row::default()
    }
}
impl Row {
    pub fn act(mut self, a: Act) -> Self {
        self.act = Some(a);
        self
    }
    pub fn go(mut self, v: View) -> Self {
        self.act = Some(Act::Open(v));
        self.go = true;
        self
    }
    pub fn current(mut self, on: bool) -> Self {
        self.current = on;
        self
    }
}

pub struct Page {
    pub overline: String,
    pub heading: String,
    pub rows: Vec<Row>,
    pub footer: String,
    pub graph: bool,
}
fn simple(overline: &str, heading: &str, rows: Vec<Row>, footer: &str) -> Page {
    Page {
        overline: overline.into(),
        heading: heading.into(),
        rows,
        footer: footer.into(),
        graph: false,
    }
}
fn looking(text: &str) -> Row {
    row('\u{e895}', "Looking…", text)
}
const BACK: &str = "Esc to go back";

/// V1 AddText: long text as rows of two wrapped lines, at most `max` rows.
fn add_text(rows: &mut Vec<Row>, g: char, text: &str, max: usize) {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(l) if l.chars().count() + 1 + word.chars().count() <= 44 => {
                l.push(' ');
                l.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    if lines.len() > max * 2 {
        lines.truncate(max * 2);
        if let Some(l) = lines.last_mut() {
            l.push('…');
        }
    }
    for pair in lines.chunks(2) {
        rows.push(row(
            g,
            pair[0].clone(),
            pair.get(1).cloned().unwrap_or_default(),
        ));
    }
}
/// V1 Fit.
fn fit(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        s.chars().take(n - 1).chain(['…']).collect()
    }
}

/// The Tune page's "Gemini key" row. `ready` = any AI provider has a key, not only Gemini.
fn key_line(saved: bool, ready: bool) -> String {
    if saved {
        format!("Saved{DOT}planner and system check use it")
    } else if ready {
        format!("Optional{DOT}adds web search to System check")
    } else {
        "Add one so AI can help".into()
    }
}
#[test]
fn key_row_knows_about_other_providers() {
    assert!(key_line(true, false).starts_with("Saved"));
    assert!(key_line(true, true).starts_with("Saved"));
    assert_eq!(
        key_line(false, true),
        "Optional · adds web search to System check"
    );
    assert_eq!(key_line(false, false), "Add one so AI can help");
}

const SENT: &str = "Sent to Gemini or another AI you have a key for: loads, settings, process names, event-log text, file paths, drivers, startup commands. Secrets, addresses, serials, network and account names are masked first. Free tiers may use this data.";

/// Some AI provider has a key (not only Gemini), outside preview.
pub(super) fn cloud(m: &Model) -> bool {
    m.advice.ready && m.tune.ai_off != Some(crate::planner::ai::Problem::Preview)
}

pub fn page(m: &Model, v: View) -> Page {
    let s = &m.status;
    let apps = m.stats.apps.as_ref().map(|a| a.value.clone());
    match v {
        // Drawn by home, settings and sound_page.
        View::Home
        | View::Alerts
        | View::System
        | View::Animations
        | View::Hardware
        | View::Sound
        | View::LidPick => simple("", "", Vec::new(), ""),
        View::Lid => lid::page(m),
        View::Fans => fans_page(m),
        View::Admin => admin_page(m),
        View::Services | View::Devices | View::Dns => {
            let rows = match &m.more.admin_rows {
                None => vec![looking("Reading Windows")],
                Some(list) if list.is_empty() => vec![row(
                    '\u{e946}',
                    if v == View::Dns {
                        "No single active connection"
                    } else {
                        "No available items"
                    },
                    "Check Windows and reopen this tab",
                )],
                Some(list) => list.clone(),
            };
            simple(
                "ADMIN",
                "Admin tools",
                rows,
                if v == View::Dns {
                    "Active connection · IPv4 only · confirm before changing DNS"
                } else {
                    "Review the effect before confirming a change"
                },
            )
        }
        View::Advice
        | View::Ask
        | View::Ai
        | View::AiFeatures
        | View::AiFeatures2
        | View::AiShared => crate::advisor::view::page_for(m, v),
        View::Tools
        | View::Wifi
        | View::Awake
        | View::Cleanup
        | View::Notes
        | View::Snippets
        | View::AlertLog
        | View::Refresh
        | View::Bluetooth
        | View::Apps
        | View::Hotkeys
        | View::Clips
        | View::Layouts
        | View::Outputs => super::pages2::page_of(m, v),
        View::Space => space::page(m),
        View::Cpu | View::Mem => {
            let cpu = v == View::Cpu;
            let over = if cpu {
                m.stats
                    .cpu_temp_c
                    .map_or("CPU".into(), |t| format!("CPU{DOT}{}°C", t.value))
            } else {
                m.stats.memory.map_or("MEMORY".into(), |r| {
                    format!("MEMORY{DOT}{}% USED", r.value.load_pct)
                })
            };
            let rows = match apps {
                None => vec![looking("Measuring for a second")],
                Some(a) => {
                    let mut rows = live_graph::app_rows(m, &a, v);
                    if rows.is_empty() {
                        rows.push(row(
                            '\u{e930}',
                            "Nothing busy",
                            "No app is using much right now",
                        ));
                    }
                    rows
                }
            };
            simple(
                &over,
                if cpu { "Busiest apps" } else { "Biggest apps" },
                rows,
                BACK,
            )
        }
        View::Gpu => {
            let g = s.gpu();
            let mut rows = vec![
                row(
                    '\u{e708}',
                    "Eco",
                    format!("RTX 4070 off{DOT}cooler, longest battery"),
                )
                .current(g == core::ECO)
                .act(Act::Gpu(core::ECO)),
                row(
                    '\u{e7f4}',
                    "Standard",
                    "Switches to the RTX 4070 when needed",
                )
                .current(g == core::STANDARD)
                .act(Act::Gpu(core::STANDARD)),
                row(
                    '\u{e945}',
                    "Ultimate",
                    format!("RTX 4070 drives the screen{DOT}needs a restart"),
                )
                .current(g == core::ULTIMATE)
                .act(Act::Gpu(core::ULTIMATE)),
            ];
            rows.extend(keeps_awake(g, apps.as_deref()));
            if let Some(a) = apps {
                let mut a = (*a).clone();
                // (A reading from before Eco still names the apps it had.)
                a.gpu = a.gpu.filter(|_| g != core::ECO);
                rows.extend(live_graph::app_rows(m, &a, v));
            }
            simple(
                "GPU MODE",
                "Graphics",
                rows,
                &format!("Not while a game is running{DOT}{BACK}"),
            )
        }
        View::Limit => {
            let mut rows = vec![
                power_row(m),
                row(
                    '\u{e9d2}',
                    "Battery log",
                    "Real time on battery, last 7 unplugs",
                )
                .go(View::Session),
            ];
            for p in CHARGES {
                let desc = match p {
                    100 => format!("Full charge{DOT}for a trip"),
                    ..=60 => format!("Gentlest on the battery{DOT}mostly plugged in"),
                    80 => "Good everyday balance".into(),
                    _ => format!("Charges to {p}%"),
                };
                rows.push(
                    row('\u{ebaa}', format!("{p}%"), desc)
                        .current(p == s.limit && !s.held())
                        .act(Act::Limit(p)),
                );
            }
            simple(
                &format!("CHARGE LIMIT{DOT}NOW {}", Status::pct(s.limit)),
                "Stop charging at",
                rows,
                BACK,
            )
        }
        View::Session => session_page(m),
        View::History => {
            let rows = if s.history.is_empty() {
                vec![row(
                    '\u{e823}',
                    "No changes yet",
                    "Confirmed changes from this session appear here.",
                )]
            } else {
                s.history
                    .iter()
                    .map(|ch| {
                        // The glyph goes by the slot's own name.
                        let glyph = mode_look(mode_title(&s.name(ch.mode))).1;
                        let name = m.title_on(ch.mode, ch.ac);
                        row(
                            glyph,
                            format!("{name} enabled"),
                            format!(
                                "{}{DOT}{}",
                                reason_text(ch.reason),
                                super::ago(m.now_ms, ch.at_ms)
                            ),
                        )
                    })
                    .collect()
            };
            simple(
                "MODE HISTORY",
                "Recent mode changes",
                rows,
                &format!("Up to five confirmed changes this session{DOT}{BACK}"),
            )
        }
        View::Tune => {
            let gem = m.tune.ai_off.is_none() || cloud(m);
            let rows = vec![
                row(
                    '\u{e9d9}',
                    "Suggest a plan",
                    if gem {
                        format!("AI looks at what's running{DOT}you approve it first")
                    } else {
                        format!("Rules look at what's running{DOT}you approve it first")
                    },
                )
                .go(View::Plan),
                row(
                    '\u{e945}',
                    "Performance",
                    format!("Ask big apps to close, free memory{DOT}Turbo"),
                )
                .go(View::Perf),
                row(
                    '\u{e708}',
                    "Battery",
                    format!("Ask busy apps to close, free memory{DOT}Silent"),
                )
                .go(View::Batt),
                row(
                    '\u{e721}',
                    "System check",
                    if gem {
                        format!("AI reads logs, drivers, disks{DOT}fixes ask first")
                    } else {
                        format!("Reads logs, drivers, disks{DOT}no AI")
                    },
                )
                .go(View::Check),
                row(
                    '\u{e72e}',
                    "Gemini key",
                    key_line(m.tune.key_saved, m.advice.ready),
                )
                .go(View::Key),
            ];
            simple(
                "OPTIMISE",
                "Tune this laptop",
                rows,
                &format!("Nothing closes or changes until you confirm{DOT}{BACK}"),
            )
        }
        View::Perf | View::Batt => tune_apps(m, v == View::Perf),
        View::Plan => plan_page(m),
        View::Review => review_page(m),
        View::Key => {
            let has = m.tune.key_saved;
            let mut rows = vec![
                row(
                    if has { '\u{e73e}' } else { '\u{e72e}' },
                    if has { "Key saved" } else { "No key yet" },
                    m.tune.key_note.clone().unwrap_or_else(|| {
                        "Kept in Windows Credential Manager, only for this app".into()
                    }),
                ),
                row(
                    '\u{e77f}',
                    "Use the key on the clipboard",
                    format!("Copy it first, then tap here{DOT}clears the clipboard"),
                )
                .act(Act::PasteKey),
            ];
            if has {
                rows.push(
                    row('\u{e895}', "Test the key", "Sends one word to Gemini").act(Act::TestKey),
                );
                rows.push(
                    row('\u{e74d}', "Remove the key", "Gemini is no longer used")
                        .act(Act::RemoveKey),
                );
            }
            add_text(&mut rows, '\u{e946}', SENT, 4);
            let foot = if has && m.tune.paused {
                "Paused for 6 hours after a rate limit"
            } else {
                BACK
            };
            simple("GEMINI", "Planner key", rows, foot)
        }
        View::Check => check_page(m),
        View::Finding => finding_page(m),
        View::Snap => {
            let mut rows = Vec::new();
            match &m.tune.check.snap {
                Some(sn) => {
                    for (k, v) in &sn.summary {
                        rows.push(row('\u{e9d9}', fit(k, 40), fit(v, 54)));
                    }
                    rows.push(
                        row(
                            '\u{e8a5}',
                            "See exactly what is sent",
                            "Opens the masked text in Notepad",
                        )
                        .act(Act::ShowSent),
                    );
                }
                None => rows.push(row('\u{e946}', "Nothing read yet", "Run the check first")),
            }
            simple(
                "SYSTEM CHECK",
                "Raw snapshot",
                rows,
                &format!("App names, paths, event text, drivers{DOT}masked"),
            )
        }
    }
}

/// One line that says why no app keeps the RTX awake; None: some do, and their rows say so.
fn keeps_awake(gpu: i32, apps: Option<&crate::stats::Apps>) -> Option<Row> {
    let line = |title: &str, desc: &str| Some(row('\u{e7c4}', title, desc));
    if gpu == core::ECO {
        return line("Nothing keeps the RTX awake", "Eco has turned it off");
    }
    let Some(apps) = apps else {
        return Some(looking("Checking what keeps the RTX awake"));
    };
    match apps.gpu.as_deref() {
        None => line(
            "Can't tell what keeps the RTX awake",
            "Windows gives no reading right now",
        ),
        Some([]) if gpu == core::ULTIMATE => line(
            "The screen keeps the RTX awake",
            "In Ultimate it draws everything you see",
        ),
        Some([]) => line(
            "Nothing keeps the RTX awake",
            "It sleeps until an app needs it",
        ),
        Some(_) => None,
    }
}

/// The power that flows right now, as measured: the battery's own rate, or the processor's
/// while the charger runs everything (Windows has no number for the whole laptop then).
fn power_row(m: &Model) -> Row {
    if m.status.heat_pause {
        let back = format!("Goes back to {} when it cools", Status::pct(m.status.limit));
        return row('\u{e945}', "Charging paused: the laptop is hot", back);
    }
    let b = m.stats.battery.map(|b| b.value);
    let title = super::source_line(b);
    let desc = match b.map(|b| (b.ac, super::battery_flow(b))) {
        Some((Some(true), Some(r))) if r > 0 => "Going into the battery now",
        Some((Some(true), Some(_))) => "The charger can't keep up: the battery helps",
        Some((_, Some(_))) => "The whole laptop, from the battery, now",
        Some((Some(true), None)) => "On the charger: the battery rests",
        _ => "No power reading right now",
    };
    row('\u{e945}', title, desc)
}

/// The battery log: the last stretches on battery in real time, newest first; tap one to graph it.
fn session_page(m: &Model) -> Page {
    let runs = &m.stats.runs;
    let picked = m.run().map(|r| r.0);
    let mut rows: Vec<Row> = m
        .visible_runs()
        .rev()
        .map(|i| {
            let r = &runs[i];
            let first = r.points.first().map_or(0, |p| p.percent);
            let last = r.points.last().map_or(first, |p| p.percent);
            let glyph = match r.end {
                None => char::from_u32(0xe850 + u32::from(last.min(99)) / 10).unwrap_or('\u{e850}'),
                Some(RunEnd::Plugged) => '\u{e83e}',
                Some(RunEnd::Died) => '\u{e850}',
                Some(RunEnd::Unknown) => '\u{e9ce}',
            };
            let start = r.points.first().map_or(r.seen, |p| p.when);
            let mut desc = format!("{}{DOT}{}", run_end_text(r.end), day_time(start));
            if r.asleep >= Duration::from_secs(60) {
                let slept = core::duration(r.asleep.as_secs_f64() / 60.);
                desc += &format!("{DOT}{slept} asleep");
            }
            Row {
                estimate: Some(run_time(r)),
                tag: Some(if r.end.is_none() { "Now" } else { "Shown" }),
                ..row(glyph, format!("{first}% → {last}%"), desc)
                    .current(picked == Some(i))
                    .act(Act::PickRun(i))
            }
        })
        .collect();
    let none = rows.is_empty();
    rows.insert(0, power_row(m));
    if none {
        rows.push(row(
            '\u{e9d2}',
            "Nothing logged yet",
            "Unplug the charger: the time on battery is logged",
        ));
    }
    let overline = match runs.last().filter(|r| r.end.is_none()) {
        Some(r) => format!("ON BATTERY{DOT}{} SO FAR", run_time(r).to_uppercase()),
        None => "BATTERY LOG".into(),
    };
    Page {
        overline,
        heading: "Time on battery".into(),
        rows,
        footer: format!("Elapsed time includes sleep{DOT}{BACK}"),
        graph: !runs.is_empty(),
    }
}

fn tune_apps(m: &Model, perf: bool) -> Page {
    let heading = if perf { "Performance" } else { "Battery" };
    let Some(apps) = m.stats.apps.as_ref().map(|a| a.value.clone()) else {
        return simple(
            "OPTIMISE",
            heading,
            vec![looking("Measuring for a second")],
            BACK,
        );
    };
    let mach = super::machine(m, "");
    let list = planner::closeable(
        &mach,
        if perf { &apps.memory } else { &apps.cpu },
        perf,
        6,
        true,
    );
    let mut rows = Vec::new();
    for h in &list {
        let keep = m.tune.kept.iter().any(|k| k.eq_ignore_ascii_case(&h.name));
        let use_ = if perf {
            format!("{} of memory", size(h.bytes))
        } else {
            format!("{}% of the CPU", h.cpu.round().max(1.))
        };
        let desc = if keep {
            format!("Staying open{DOT}tap to include it again")
        } else {
            format!("{use_}{DOT}asks to close first")
        };
        rows.push(
            row(
                if keep { '\u{e73e}' } else { '\u{e711}' },
                h.label.clone(),
                desc,
            )
            .act(Act::Keep(h.name.clone())),
        );
    }
    if list.is_empty() {
        rows.push(row(
            '\u{e930}',
            "No background apps to close",
            if perf {
                "Nothing big is running"
            } else {
                "Nothing is using the CPU"
            },
        ));
    }
    let go = list
        .iter()
        .filter(|h| !m.tune.kept.iter().any(|k| k.eq_ignore_ascii_case(&h.name)))
        .count();
    rows.push(
        row(
            if perf { '\u{e945}' } else { '\u{e708}' },
            if go > 0 {
                format!("Ask {go} to close and free memory")
            } else {
                "Free memory".into()
            },
            if perf {
                "Then Turbo mode"
            } else {
                "Then Silent mode"
            },
        )
        .act(Act::Tune(perf)),
    );
    simple(
        if perf { "PERFORMANCE" } else { "BATTERY" },
        if perf {
            "Biggest background apps"
        } else {
            "Busiest background apps"
        },
        rows,
        &format!("Tap an app to keep it open{DOT}you confirm before anything closes"),
    )
}

fn plan_page(m: &Model) -> Page {
    if m.status.game || matches!(m.tune.suggestion, Some(None)) {
        return simple(
            "PLAN",
            "Not now",
            vec![row(
                '\u{e7fc}',
                "Game running",
                "A game is running, so nothing will be changed",
            )],
            BACK,
        );
    }
    let Some(Some(sg)) = &m.tune.suggestion else {
        let wait = if m.stats.apps.is_none() {
            "Measuring for a second".to_owned()
        } else if m.tune.ai_off.is_none() || cloud(m) {
            format!("Asking AI{DOT}up to 12 seconds")
        } else {
            "Reading what's running".to_owned()
        };
        return simple("PLAN", "Suggested plan", vec![looking(&wait)], BACK);
    };
    let mut rows: Vec<Row> = sg
        .plan
        .steps
        .iter()
        .map(|st| row('\u{e930}', st.title.clone(), st.why.clone()))
        .collect();
    if m.tune.review.is_some() && sg.plan.steps.iter().any(|s| s.can_apply()) {
        rows.push(row('\u{e70f}', "Review changes", "Choose what to apply").go(View::Review));
    }
    let source = if m.ac() {
        "PLUGGED IN".to_owned()
    } else {
        format!(
            "ON BATTERY {}%",
            m.percent().map_or("—".into(), |p| p.to_string())
        )
    };
    Page {
        overline: format!(
            "PLAN{DOT}{source}{DOT}{}",
            source_text(&sg.source).to_uppercase()
        ),
        heading: "Suggested plan".into(),
        rows,
        footer: format!("Nothing changes until you tap Apply{DOT}{BACK}"),
        graph: false,
    }
}

fn review_page(m: &Model) -> Page {
    if m.tune.applying {
        return simple(
            "PLAN",
            "Applying changes",
            Vec::new(),
            "Waiting for the result",
        );
    }
    let Some(p) = m.tune.review.as_ref().filter(|_| !m.status.game) else {
        return simple(
            "PLAN",
            "Plan unavailable",
            Vec::new(),
            "Go back to see your suggested plan",
        );
    };
    let mut rows = Vec::new();
    for (i, st) in p.steps.iter().enumerate() {
        if !st.can_apply() {
            rows.push(row(
                '\u{e73e}',
                st.title.clone(),
                format!("Unchanged{DOT}{}", st.why),
            ));
            continue;
        }
        use crate::planner::plan::Action;
        // Use the captured plan, not a second reading of the current settings.
        let (title, value) = if matches!(&st.action, Some(Action::Close(_))) {
            (st.title.as_str(), Some("Optional"))
        } else if let Some((name, change)) = st.title.split_once(": ") {
            (name, Some(change))
        } else {
            (st.title.as_str(), None)
        };
        let mut choice = row(
            if st.selected { '\u{e73e}' } else { '\u{e739}' },
            title,
            st.why.clone(),
        )
        .current(st.selected)
        .act(Act::ToggleStep(i));
        choice.estimate = value.map(str::to_owned);
        rows.push(choice);
    }
    let n = p.changes();
    if n > 0 {
        let close = p.closing().is_some();
        rows.push(
            row(
                '\u{e930}',
                format!("Apply {n} {}", if n == 1 { "change" } else { "changes" }),
                if close {
                    "Confirm before closing apps"
                } else {
                    "Applies only the selected changes"
                },
            )
            .act(Act::ApplyAsk),
        );
    } else {
        rows.push(row('\u{e930}', "No changes selected", ""));
    }
    simple(
        "PLAN",
        &format!("Review changes{DOT}{}", m.friendly()),
        rows,
        if n == 0 {
            "Select a change to continue"
        } else {
            "Nothing changes until you apply"
        },
    )
}

fn check_page(m: &Model) -> Page {
    let ck = &m.tune.check;
    let over = if ck.result.as_ref().is_some_and(|r| r.searched) {
        format!("SYSTEM CHECK{DOT}WEB SEARCH")
    } else {
        "SYSTEM CHECK".into()
    };
    let mut rows = Vec::new();
    if let Some(stage) = &ck.stage {
        rows.push(looking(stage));
        return simple(
            &over,
            "System check",
            rows,
            &format!("Nothing changes by itself{DOT}{BACK}"),
        );
    }
    if ck.snap.is_none() && ck.result.is_none() {
        if let Some(n) = &ck.note {
            rows.push(row('\u{e7ba}', "Not finished", n.clone()));
        }
        rows.push(
            row(
                '\u{e721}',
                "Run system check",
                format!("Sends app names, paths, logs, drivers{DOT}about 20 s"),
            )
            .act(Act::RunCheck),
        );
        add_text(&mut rows, '\u{e946}', SENT, 4);
        return simple(
            &over,
            "System check",
            rows,
            &format!("Nothing is sent until you tap Run{DOT}{BACK}"),
        );
    }
    match &ck.result {
        Some(r) => {
            let note = ck.note.clone().unwrap_or_else(|| {
                if r.searched {
                    "Checked against web search".into()
                } else {
                    String::new()
                }
            });
            rows.push(row(
                '\u{e9ce}',
                fit(r.summary.as_deref().unwrap_or("AI's reading"), 44),
                note,
            ));
            if r.findings.is_empty() {
                rows.push(row(
                    '\u{e930}',
                    "No problems found",
                    "Nothing in the snapshot looks wrong",
                ));
            }
            for (i, f) in r.findings.iter().enumerate() {
                let kind = if f.fix.is_some() {
                    "Fix available"
                } else {
                    "Advice"
                };
                let mut rw = row(
                    if f.fix.is_some() {
                        '\u{e90f}'
                    } else {
                        '\u{e946}'
                    },
                    fit(&f.problem, 44),
                    fit(
                        &format!("{kind}{DOT}{}", f.why.as_deref().unwrap_or("")),
                        54,
                    ),
                );
                rw.act = Some(Act::Finding(i));
                rw.go = true;
                rows.push(rw);
            }
        }
        None => rows.push(row(
            '\u{e7ba}',
            "AI unavailable",
            fit(
                &format!(
                    "{}{DOT}raw snapshot below",
                    ck.note.as_deref().unwrap_or("")
                ),
                54,
            ),
        )),
    }
    rows.push(row('\u{e8a5}', "Raw snapshot", "What was read and sent").go(View::Snap));
    rows.push(row('\u{e72c}', "Run again", "Reads this PC once more").act(Act::RunCheck));
    simple(
        &over,
        "System check",
        rows,
        &format!("Each fix asks first{DOT}never during a game{DOT}{BACK}"),
    )
}

fn finding_page(m: &Model) -> Page {
    let ck = &m.tune.check;
    let (Some(r), Some(f)) = (
        &ck.result,
        ck.pick.and_then(|i| ck.result.as_ref()?.findings.get(i)),
    ) else {
        return simple(
            "SYSTEM CHECK",
            "Finding",
            vec![row(
                '\u{e946}',
                "Nothing selected",
                "Go back and pick a finding",
            )],
            BACK,
        );
    };
    let mut rows = Vec::new();
    if let Some(w) = &f.why {
        add_text(&mut rows, '\u{e946}', w, 2);
    }
    if let Some(a) = &f.advice {
        add_text(
            &mut rows,
            '\u{e82f}',
            &format!("AI suggestion, not checked: {a}"),
            3,
        );
    }
    for s in check::sources_for(f, r) {
        let title = if s.title.is_empty() {
            "Source"
        } else {
            &s.title
        };
        rows.push(
            row('\u{e774}', fit(title, 40), "Opens in your browser")
                .act(Act::Source(s.uri.clone())),
        );
    }
    if f.fix.is_some() {
        let (what, warn) = check::fix_info(f);
        rows.push(row('\u{e90f}', fit(&what, 40), fit(&warn, 54)).act(Act::FixAsk));
    }
    let foot = if f.fix.is_some() {
        format!("The fix asks again before it runs{DOT}{BACK}")
    } else {
        format!("Advice only, nothing to run{DOT}{BACK}")
    };
    simple("SYSTEM CHECK", &fit(&f.problem, 32), rows, &foot)
}

/// A page: header, optional graph, rows, footer. Returns the height (a long page scrolls).
fn draw_page(c: &mut Canvas, m: &Model, p: &Page) -> Result<u32> {
    let live = super::is_live(m.view);
    c.band = live || matches!(m.view, View::Session | View::Apps);
    let head = |c: &mut Canvas| page_head(c, &p.overline, &p.heading);
    let mut y = match m.view {
        View::Services | View::Devices | View::Dns => {
            tabbed(c, m, CHROME + 200, head, &super::admin::TABS)?
        }
        View::Cleanup | View::Space if m.more.settings.feature("spacemap") => {
            tabbed(c, m, CHROME + 400, head, &space::TABS)?
        }
        _ => head(c)?,
    };
    if p.graph {
        y = session_graph(c, m, y)? + GAP;
    }
    if live {
        y = live_graph::live_graph(c, m, y)? + GAP;
    }
    if m.view == View::Session {
        y = run_use::run_use(c, m, y)?;
        y = health_card::health_card(c, m, y)?;
    } else if m.view == View::Cleanup {
        y = blocks::clean_blocks(c, m, y)?;
    } else if m.view == View::Space {
        y = space::picture(c, m, y)?;
    }
    if m.view == View::Fans && pictures::on(m, "anim_fans") {
        y = pictures::fan_deck(c, m, PAD, y)? + GAP;
    }
    if m.view == View::Gpu && pictures::on(m, "anim_chip") {
        y = pictures::chip_board(c, m, PAD, y)? + GAP;
    }
    // A live page keeps one height, however many apps it has now: more of them scroll.
    // (GPU: with more than 4 the turn back to Home showed an empty lower half.)
    let rows = if m.view == View::Gpu { 4 } else { 8 };
    let end = y + rows * (ROW_H + ROW_GAP);
    for r in &p.rows {
        let keep = r.key.map(|k| c.keys_from(k));
        y += option_row(c, PAD, y, INNER, ROW_H, r, false)? + ROW_GAP;
        if let Some(keep) = keep {
            c.keys_from(keep);
        }
    }
    if live {
        y = y.max(end);
    }
    let full = page_foot(c, y.saturating_sub(ROW_GAP), &p.footer)?;
    if live {
        c.limit = c.limit.min(end + full - y);
    }
    Ok(full)
}

/// A leaf's place among its row's keys, past the ones the row counts.
pub(super) const LEAF: usize = 60;

/// Stands for an app without an icon.
pub const APP: char = '\u{e71d}';
/// A sign that is lost on this look's rows: all but white in light, all but black in dark.
fn unseen(bgra: &[u8], light: bool) -> bool {
    let (mut all, mut lost) = (0usize, 0usize);
    for &[b, g, r, a] in bgra.as_chunks::<4>().0 {
        if a <= 40 {
            continue;
        }
        // (the picture is premultiplied)
        let full = |v: u8| u32::from(v) * 255 / u32::from(a);
        let (lo, hi) = (full(b.min(g).min(r)), full(b.max(g).max(r)));
        all += 1;
        lost += usize::from(if light { lo > 215 } else { hi < 56 });
    }
    all > 0 && lost * 20 >= all * 19
}
#[test]
fn a_sign_as_light_or_dark_as_the_look_is_unseen() {
    // Two rows of the ground, one of the sign, one of its half see-through edge (premultiplied).
    let icon = |ground: [u8; 4], sign: [u8; 4]| {
        let edge = sign.map(|v| v / 2);
        [ground, ground, sign, edge].map(|c| [c; 8]).concat()
    };
    let (nothing, white, black) = ([0; 4], [255; 4], [0, 0, 0, 255]);
    for (name, px, [light, dark]) in [
        ("white on nothing", icon(nothing, white), [true, false]),
        ("black on nothing", icon(nothing, black), [false, true]),
        ("orange", icon([0, 140, 255, 255], white), [false; 2]),
        (
            "white in a dark square",
            icon([40, 30, 30, 255], white),
            [false; 2],
        ),
        ("empty", icon(nothing, nothing), [false; 2]),
    ] {
        let px = px.concat();
        assert_eq!(
            [unseen(&px, true), unseen(&px, false)],
            [light, dark],
            "{name}"
        );
    }
}
/// An app's own icon; one that can't be seen in this look gets a small plate behind it.
fn app_picture(i: &glass_sys::pilot_data::Image, size: u32, light: bool) -> Result<glass_ui::Node> {
    let image = glass_ui::Paint::Image {
        width: i.width,
        height: i.height,
        bgra: i.pixels.clone(),
    };
    if !unseen(&i.pixels, light) {
        return Ok(glass_ui::Node::leaf(size, size, image)?);
    }
    let plate = glass_ui::Paint::Rect {
        argb: if light { 0xff2b_303b } else { 0xfff2_f4f8 },
        radius: size as f32 / 4.,
        border: None,
    };
    let (inner, edge) = (size * 3 / 4, size / 8);
    let sign = glass_ui::Node::leaf(inner, inner, image)?;
    Ok(glass_ui::Node::leaf(size, size, plate)?.with_children(vec![(edge, edge, sign)])?)
}

/// V1 OptionRow: card, circle with glyph, title (+ Active), description, estimate or chevron.
/// At least `h` tall; text that does not fit one line wraps and the row grows. Returns its height.
pub fn option_row(
    c: &mut Canvas,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    r: &Row,
    compact: bool,
) -> Result<u32> {
    let t = c.t;
    // The room the text gets: right of the disc, left of the chevron and the estimate.
    // Room the delete button takes from the row's text and its own hit.
    let cut = match (&r.remove, &r.tries) {
        (Some(_), _) => 36,
        (_, Some(_)) => 60,
        _ => 0,
    };
    let mut right = x + w - 16 - cut;
    if r.go {
        right -= c.ui.symbol('\u{e76c}', 10., t.text)?.size().0 + 12;
    }
    let check = matches!(&r.act, Some(Act::ToggleStep(_)));
    let tagged = r.current && !check;
    let limit = if check { 144 } else { 90 };
    let mut estimate = r.estimate.as_deref();
    let mut heading = std::borrow::Cow::Borrowed(r.title.as_str());
    if let Some(e) = estimate {
        let width = c.measure(e, MENU_BOLD)?.0;
        if check && width > limit {
            heading = std::borrow::Cow::Owned(format!("{}: {e}", r.title));
            estimate = None;
        } else {
            right = right.saturating_sub(width.min(limit) + 10);
        }
    }
    let label = r.tag.unwrap_or("Active");
    let tag = if tagged {
        c.measure(label, TAG)?.0 + 32
    } else {
        0
    };
    let room = right.saturating_sub(x + 64);
    let titles = c.wrap(&heading, ROW_TITLE, room.saturating_sub(tag))?;
    let descs = c.wrap(&r.desc, ROW_DESC, room)?;
    let body = titles.len() as u32 * 19
        + if descs.is_empty() {
            0
        } else {
            4 + descs.len() as u32 * 15
        };
    let pad = if compact { 8 } else { 10 };
    let h = h.max(body + 2 * pad);
    let id = c.key();
    let live = r.act.is_some();
    let over = if live { t.card_hover } else { t.card };
    c.hover_rect(id, [x, y, w, h], t.card, over, 14.)?;
    let (circle, lit) = if r.current {
        (t.on, t.on)
    } else if live {
        // Stronger on the hovered card, which is all but white in light.
        (t.card_on, if t.light { 0x300e1a32 } else { 0x4cffffff })
    } else {
        (t.card_on, t.card_on)
    };
    let disc = [x + 16, y + (h - 36) / 2, 36, 36];
    c.hover_rect(id, disc, circle, lit, 18.)?;
    match r.glyph {
        _ if let Some(i) = &r.icon => {
            let k = c.key();
            c.put(k, disc[0] + 6, disc[1] + 6, app_picture(i, 24, t.light)?);
        }
        Some(g) => c.glyph(disc, g, 15., if r.current { t.on_ink } else { t.text })?,
        None => {
            c.key();
        }
    }
    if r.leaf {
        c.leaf([disc[0] + 22, disc[1] + 20], id + LEAF)?;
    }
    let mut right = x + w - 16 - cut;
    let gk = c.key();
    if r.go {
        let n = c.ui.symbol('\u{e76c}', 10., t.text)?;
        let (nw, nh) = n.size();
        c.put(
            gk,
            right.saturating_sub(nw),
            y + h.saturating_sub(nh) / 2,
            n,
        );
        right = right.saturating_sub(nw + 12);
    }
    if let Some(e) = estimate {
        c.text_right(right, y, limit, h, e, MENU_BOLD, t.text)?;
    } else {
        c.key();
    }
    let mut ty = y + (h - body) / 2;
    let mut first = None;
    for line in &titles {
        let size = c.text(
            x + 64,
            ty,
            room.saturating_sub(tag),
            line,
            ROW_TITLE,
            t.text,
        )?;
        first.get_or_insert((ty, size));
        ty += 19;
    }
    let (fy, (tw, th)) = first.unwrap_or((ty, (0, 19)));
    active_tag(
        c,
        x + 64 + tw + 8,
        fy + th.saturating_sub(18) / 2,
        tagged,
        label,
    )?;
    ty += 4;
    let mut end = 0;
    for line in &descs {
        end = c.text(x + 64, ty, room, line, ROW_DESC, t.muted)?.0;
        ty += 15;
    }
    if let Some((keys, level)) = r.strip {
        let keep = c.keys_from(keys);
        c.strip(x + 64 + end + 8, ty - 9, level)?;
        c.keys_from(keep);
    }
    if let Some(share) = r.share {
        let share = share.clamp(0., 1.);
        let fill = c.bar([x + 64, y + h - 7, w - 80, 3], t.card_on, t.muted, share)?;
        c.marks.glides.push((fill, share));
    }
    if let Some(a) = &r.act {
        if check {
            let state = if r.current { "Selected" } else { "Skipped" };
            let value = r.estimate.as_deref().unwrap_or("");
            c.hit(
                id,
                [x, y, w, h],
                a.clone(),
                &format!("{} {value}{DOT}{state}", r.title),
                Role::CheckBox,
            )?;
        } else {
            c.hit(id, [x, y, w - cut, h], a.clone(), &r.title, Role::Button)?;
        }
    } else if r.key.is_some() {
        // One layer, as with a click: an app that goes quiet keeps its row and its words' place.
        c.group(id, [x, y, w - cut, h])?;
    }
    if let Some(a) = &r.remove {
        let k = c.key();
        let b = [x + w - 40, y + (h - 28) / 2, 28, 28];
        c.hover_rect(k, b, 0, t.card_on, 14.)?;
        c.glyph(b, '\u{e74d}', 12., t.text)?;
        c.hit(k, b, a.clone(), "Delete note", Role::Button)?;
    } else if let Some((word, a)) = &r.tries {
        let k = c.key();
        let b = [x + w - 62, y + (h - 28) / 2, 48, 28];
        c.hover_rect(k, b, t.card_on, t.card_hover, 14.)?;
        c.text_center(b, word, TILE_SUB, t.text)?;
        c.hit(
            k,
            b,
            a.clone(),
            &format!("{word}: {}", r.title),
            Role::Button,
        )?;
    }
    Ok(h)
}

// ---- Settings and Sound (V1 SettingsPage, SoundPage) ----

const TABS: [(View, &str, Tab); 4] = [
    (View::Alerts, "Alerts", Tab::Alerts),
    (View::System, "System", Tab::System),
    (View::Animations, "Motion", Tab::Animations),
    (View::Hardware, "Hardware", Tab::Hardware),
];

pub(super) fn is_settings_tab(v: View) -> bool {
    TABS.iter().any(|t| t.0 == v)
}

/// A page's fixed header: a back chevron before the overline and title, Close at the right.
/// What is below the header scrolls when the page is taller than the screen allows. A long
/// overline wraps (the header grows). Returns where the page's content starts.
pub(super) fn page_head(c: &mut Canvas, overline: &str, heading: &str) -> Result<u32> {
    let t = c.t;
    let id = c.key();
    let b = [PAD - 4, 20, 32, 32];
    c.hover_rect(id, b, 0, t.card_hover, 16.)?;
    c.glyph(b, '\u{e76b}', 13., t.text)?;
    c.hit(id, b, Act::Back, "Back (Esc)", Role::Button)?;
    let tx = PAD + 34;
    // One layer for the words: alone, a title that changes stands in its new place at once
    // while the header still slides there, over the old rows and the tabs.
    let words = c.key();
    let over = c.paragraph(tx, 16, W - tx - 52, overline, OVERLINE, t.muted)?;
    let hy = 16 + over.max(14);
    let (_, tall) = c.text(tx, hy, W - tx - 52, heading, TITLE, t.text)?;
    c.group(words, [tx, 16, W - tx - 52, hy + tall - 16])?;
    header_button(c, 0, '\u{e711}', Act::Close, "Close (Esc)")?;
    c.head = hy + HEAD - 30;
    Ok(c.head + FADE)
}
/// The page's note under its rows, wrapped; key hints ("Esc to go back") are left out, the
/// header's chevron says it. Returns the page's height.
pub(super) fn page_foot(c: &mut Canvas, y: u32, text: &str) -> Result<u32> {
    let text = text
        .split(DOT)
        .filter(|p| !p.is_empty() && !p.starts_with("Esc to "))
        .collect::<Vec<_>>()
        .join(DOT);
    let h = c.paragraph(18, y + 12, W - 36, &text, FOOTER, c.t.muted)?;
    Ok(y + if h == 0 { 16 } else { 12 + h + 14 })
}

/// A page's header and tab strip on keys the other tabs share; returns where its content starts.
fn tabbed<T>(
    c: &mut Canvas,
    m: &Model,
    keys: usize,
    head: impl FnOnce(&mut Canvas) -> Result<u32>,
    tabs: &[(View, &str, T)],
) -> Result<u32> {
    let own = c.keys_from(keys);
    let y = head(c)?;
    tab_strip(c, m, PAD, y, tabs)?;
    // Part of the fixed header on short and long pages alike: in the scrolling band it was
    // measured from another parent, and another tab flew it in from the top of the window.
    // (A little under the strip, so the rows' soft edge does not lie on it.)
    c.head = y + 34 + 2;
    c.keys_from(own);
    Ok(y + 34 + GAP)
}

/// Under the pointer beside a selected pill: clearly less than the pill itself.
fn faint(t: Theme) -> u32 {
    alpha(t.text, 0x12)
}

fn tab_strip<T>(
    c: &mut Canvas,
    m: &Model,
    sx: u32,
    sy: u32,
    tabs: &[(View, &str, T)],
) -> Result<()> {
    let t = c.t;
    let tw = (INNER - 6) / tabs.len() as u32;
    c.rect(sx, sy, INNER, 34, t.card, 17.)?;
    // One pill, always this key: another tab slides it across.
    let sel = tabs.iter().position(|x| x.0 == m.view).unwrap_or(0) as u32;
    let pill = c.drop_pill([sx + 3 + sel * tw, sy + 3, tw, 28], 14.)?;
    for (i, (v, label, _)) in tabs.iter().enumerate() {
        let id = c.key();
        let x = sx + 3 + i as u32 * tw;
        let on = *v == m.view;
        let over = if on { 0 } else { faint(t) };
        c.hover_rect(id, [x, sy + 3, tw, 28], 0, over, 14.)?;
        let ink = if on { t.text } else { t.muted };
        c.text_center([x, sy + 3, tw, 28], label, MENU_BOLD, ink)?;
        if on {
            c.marks.drops.push((pill, "tabs", c.last_key()));
        }
        c.hit(id, [x, sy + 3, tw, 28], Act::Open(*v), label, Role::Button)?;
    }
    Ok(())
}

/// V1 SettingsPage: the tab strip, then each group's switches in a card (a long tab scrolls).
fn settings(c: &mut Canvas, m: &Model) -> Result<u32> {
    let t = c.t;
    let (_, name, tab) = TABS
        .iter()
        .copied()
        .find(|x| x.0 == m.view)
        .unwrap_or(TABS[0]);
    let head = |c: &mut Canvas| page_head(c, "SETTINGS", name);
    let top = tabbed(c, m, CHROME, head, &TABS)?;
    let s = &m.more.settings;
    // A Windows setting this PC doesn't offer (the taskbar while Glass runs) is left out.
    let shown: Vec<(usize, &Switch)> = switches(tab)
        .iter()
        .enumerate()
        .filter(|(_, w)| {
            // (Nor the lid light on a laptop without one.)
            (w.key != "lid" || m.more.lid.host.as_ref().is_some_and(|h| h.present))
                && (w.kind != Kind::Tweak
                    || s.tweaks.as_ref().is_none_or(|tw| tw.contains_key(w.key)))
        })
        .collect();
    let mut y = top + 4;
    let mut i = 0;
    while i < shown.len() {
        let group = shown[i].1.group;
        let n = shown[i..].iter().take_while(|x| x.1.group == group).count();
        c.text(
            PAD + 16,
            y,
            INNER - 32,
            &group.to_uppercase(),
            OVERLINE,
            t.muted,
        )?;
        y += 20;
        let rows = shown[i..i + n]
            .iter()
            .map(|(idx, w)| Ok((*idx, *w, toggle_fit(c, w)?)))
            .collect::<Result<Vec<_>>>()?;
        let card: u32 = rows.iter().map(|r| r.2.h).sum();
        c.rect(PAD, y, INNER, card + 8, t.card, 16.)?;
        let mut ry = y + 4;
        for (j, (idx, w, fit)) in rows.iter().enumerate() {
            toggle_row(c, m, ry, *idx, w, fit, j + 1 < n)?;
            ry += fit.h;
        }
        y += card + 8 + GAP + 4;
        i += n;
    }
    page_foot(c, y - GAP - 4, "")
}

/// How a settings row lays out: its height, and whether its control sits on its own line under
/// the text (a segmented control too wide to share the line).
struct Fit {
    h: u32,
    below: bool,
    title: Vec<String>,
    desc: Vec<String>,
    /// The text's width.
    room: u32,
    seg_w: u32,
}
/// Text inset in a settings card, and a segmented control's height.
const CARD_PAD: u32 = 16;
const SEG_H: u32 = 28;

fn options(w: &Switch) -> &'static [(&'static str, &'static str)] {
    match w.kind {
        Kind::Speed => &crate::extras::SPEEDS,
        Kind::Pick(o) => o,
        _ => &[],
    }
}

// Keep the whole row clickable. Give each setting a visual landmark and
// put the actual multiplier in the control instead of repeating a legend.
fn setting_mark(w: &Switch) -> (char, u32) {
    let g = match w.key {
        "plug" => '\u{e945}',
        "battery" | "health" | "anim_battery_simple" => '\u{e83f}',
        "heat" | "heatpause" => '\u{e9ca}',
        "memory" | "gpu" | "fans" => '\u{e950}',
        "btlow" => '\u{e702}',
        "sleep" | "hibernate" | "dark" => '\u{e708}',
        "break" => '\u{e823}',
        "disk" | "spacemap" => '\u{eda2}',
        "restart" => '\u{e777}',
        "cleanup" | "shaders" => '\u{e74d}',
        "headphones" => '\u{e7f6}',
        "quiet" => '\u{e74f}',
        "healthlog" => '\u{e83f}',
        "cleanblocks" => '\u{e74d}',
        "modechips" => '\u{e8ab}',
        "slash" | "lid" | "dim" | "screenoff" => '\u{e706}',
        "mouse" => '\u{e962}',
        "gamebar" | "windowed" | "anim_game_pause" => '\u{e7fc}',
        "helper" | "admin" => '\u{ea18}',
        "winaccent" => '\u{e790}',
        "hotkeys" => '\u{e765}',
        "anim_plan" => '\u{e8ab}',
        "anim_popups" => '\u{e7f4}',
        "anim_numbers" => '\u{e8ef}',
        "anim_tray" => '\u{e74a}',
        k if k.starts_with("kb_") => '\u{e765}',
        k if k.starts_with("anim") => '\u{e768}',
        _ => '\u{e7f4}',
    };
    let color = match w.group {
        "Gaming" | "Fans and GPU" => 0xffbb91ff,
        "Reminders" | "OLED care" => 0xffffb858,
        "Sound and lights" | "Keyboard light" | "Lid light" => 0xff55d5c7,
        "Admin" => 0xffff8b7c,
        _ => 0xff79baff,
    };
    (g, color)
}
const MARK_SPACE: u32 = 40;
fn toggle_fit(c: &Canvas, w: &Switch) -> Result<Fit> {
    let opts = options(w);
    let mut seg_w = 0;
    for (label, _) in opts {
        seg_w = seg_w.max(c.measure(label, TILE_SUB)?.0 + 20);
    }
    let seg_w = seg_w.max(44);
    let text = INNER - 2 * CARD_PAD - MARK_SPACE;
    let control = match w.kind {
        _ if !opts.is_empty() => seg_w * opts.len() as u32,
        Kind::Page(_) => 16,
        _ => 40,
    };
    let beside = text.saturating_sub(control + 12);
    let fits = |s: &str, f| Ok::<_, Box<dyn std::error::Error>>(c.measure(s, f)?.0 <= beside);
    let below = !opts.is_empty() && (!fits(w.title, MENU_BOLD)? || !fits(w.desc, ROW_DESC)?);
    let room = if below { text } else { beside };
    let title = c.wrap(w.title, MENU_BOLD, room)?;
    let desc = if w.kind == Kind::Speed {
        Vec::new()
    } else {
        c.wrap(w.desc, ROW_DESC, room)?
    };
    let body = title.len() as u32 * 17
        + if desc.is_empty() {
            0
        } else {
            2 + desc.len() as u32 * 15
        };
    let h = if below {
        body + 10 + SEG_H + 24
    } else {
        (body + 24).max(52)
    };
    let seg_w = if below {
        (text + MARK_SPACE) / opts.len().max(1) as u32
    } else {
        seg_w
    };
    Ok(Fit {
        h,
        below,
        title,
        desc,
        room,
        seg_w,
    })
}

/// V1 ToggleRow: a switch (on: accent with a white knob, off: grey), a chevron to a page, or a
/// segmented control whose selection pill slides to the picked option.
fn toggle_row(
    c: &mut Canvas,
    m: &Model,
    y: u32,
    idx: usize,
    w: &Switch,
    fit: &Fit,
    line: bool,
) -> Result<()> {
    let t = c.t;
    let x = PAD;
    let opts = options(w);
    let speed = !opts.is_empty();
    let h = fit.h;
    let id = c.key();
    let over = if speed { 0 } else { t.card_hover };
    c.hover_rect(id, [x + 4, y, INNER - 8, h], 0, over, 12.)?;
    let body = fit.title.len() as u32 * 17
        + if fit.desc.is_empty() {
            0
        } else {
            2 + fit.desc.len() as u32 * 15
        };
    let mut ty = if fit.below {
        y + 12
    } else {
        y + (h - body) / 2
    };
    let (glyph, color) = setting_mark(w);
    let color = t.hue(color);
    c.disc(
        x + CARD_PAD,
        ty + (body.saturating_sub(30)) / 2,
        30,
        (color & 0xffffff) | 0x26000000,
        Some(glyph),
        14.,
        t.ink(color),
    )?;
    for l in &fit.title {
        c.text(
            x + CARD_PAD + MARK_SPACE,
            ty,
            fit.room,
            l,
            MENU_BOLD,
            t.text,
        )?;
        ty += 17;
    }
    ty += 2;
    for l in &fit.desc {
        c.text(
            x + CARD_PAD + MARK_SPACE,
            ty,
            fit.room,
            l,
            ROW_DESC,
            t.muted,
        )?;
        ty += 15;
    }
    c.rect(
        x + CARD_PAD,
        y + h - 1,
        INNER - 2 * CARD_PAD,
        1,
        if line { t.line } else { 0 },
        0.,
    )?;
    let s = &m.more.settings;
    if speed {
        let sel = s.picked(w).min(opts.len() - 1);
        let total = fit.seg_w * opts.len() as u32;
        let (sx, sy) = if fit.below {
            (x + CARD_PAD, y + h - 12 - SEG_H)
        } else {
            (x + INNER - CARD_PAD - total, y + (h - SEG_H) / 2)
        };
        c.rect(sx, sy, total, SEG_H, t.card_on, 9.)?;
        // One pill, always this key: a new pick FLIPs it across on the spring.
        let picked = [
            sx + sel as u32 * fit.seg_w + 2,
            sy + 2,
            fit.seg_w - 4,
            SEG_H - 4,
        ];
        let pill = c.drop_pill(picked, 7.)?;
        for (seg, (label, _)) in opts.iter().enumerate() {
            let k = c.key();
            let cx = sx + seg as u32 * fit.seg_w;
            let r = [cx, sy, fit.seg_w, SEG_H];
            let over = if seg == sel { 0 } else { faint(t) };
            c.hover_rect(k, [cx + 2, sy + 2, fit.seg_w - 4, SEG_H - 4], 0, over, 7.)?;
            let ink = if seg == sel { t.text } else { t.muted };
            let visible = if w.kind == Kind::Speed {
                ["0.75×", "1×", "1.35×"][seg]
            } else {
                *label
            };
            c.text_center(r, visible, TILE_SUB, ink)?;
            if seg == sel {
                c.marks.drops.push((pill, w.key, c.last_key()));
            }
            let a = Act::Setting(m.view, idx, seg);
            c.hit(k, r, a, &format!("{} {label}", w.title), Role::Button)?;
        }
        return Ok(());
    }
    if let Kind::Page(v) = w.kind {
        c.glyph(
            [x + INNER - CARD_PAD - 16, y + (h - 28) / 2, 16, 28],
            '\u{e76c}',
            11.,
            t.text,
        )?;
        return c.hit(id, [x, y, INNER, h], Act::Open(v), w.title, Role::Button);
    }
    let on = s.on(w);
    let sx = x + INNER - CARD_PAD - 40;
    let sy = y + (h - 24) / 2;
    let (fill, knob, kx) = match on {
        Some(true) => (t.accent, 0xffffffff, sx + 18),
        Some(false) => (t.switch_off, 0xffffffff, sx + 2),
        None => (t.switch_off, 0x99ffffff, sx + 2),
    };
    c.rect(sx, sy, 40, 24, fill, 12.)?;
    // Held down, the knob stretches towards the side it will move to (V1 stretchy knob); the
    // release FLIPs it across on the spring.
    let (kx, kw) = match (m.motion.pressed == Some(id), on) {
        (true, Some(true)) => (kx - 5, 25),
        (true, _) => (kx, 25),
        _ => (kx, 20),
    };
    let knob_key = c.key();
    c.rect_keyed(knob_key, [kx, sy + 2, kw, 20], knob, 10., Some(0x1a000000))?;
    c.marks.knobs.push((id, knob_key));
    let state = match on {
        Some(true) => "on",
        Some(false) => "off",
        None => "reading",
    };
    let a = Act::Setting(m.view, idx, 0);
    c.hit(
        id,
        [x, y, INNER, h],
        a,
        &format!("{}: {state}", w.title),
        Role::CheckBox,
    )
}

/// V1 SoundPage: all sound and every app that has played, then Windows' mixer.
fn sound_page(c: &mut Canvas, m: &Model) -> Result<u32> {
    let t = c.t;
    let s = m.more.sound.clone().unwrap_or_default();
    let over = if s.output.is_empty() {
        "SOUND".to_owned()
    } else {
        format!("SOUND{DOT}{}", s.output.to_uppercase())
    };
    let mut y = page_head(c, &over, "Volume")?;
    let all = m.more.sound.as_ref().map(|s| s.volume);
    let mut rows = vec![(None, "All sound".to_owned(), all)];
    let app = |(pid, n, v): &(u32, String, u8)| (Some(*pid), n.clone(), Some(*v));
    rows.extend(s.apps.iter().map(app));
    let n = rows.len() as u32;
    c.rect(PAD, y, INNER, n * 44 + 8, t.card, 14.)?;
    for (i, (target, name, level)) in rows.iter().enumerate() {
        let ry = y + 4 + i as u32 * 44;
        let icon = target.and_then(|pid| m.more.sound_icons.iter().find(|ic| ic.0 == pid));
        slider_row(
            c,
            ry,
            (
                name,
                icon,
                if target.is_some() {
                    '\u{ed35}'
                } else {
                    speaker(s.muted)
                },
            ),
            *level,
            Act::Volume(*target),
            i + 1 < rows.len(),
        )?;
    }
    y += n * 44 + 8 + GAP;
    let mixer = row(
        '\u{e9e9}',
        "Outputs, EQ and mic",
        "Devices, presets, each app's output",
    )
    .go(View::Outputs);
    y += option_row(c, PAD, y, INNER, 64, &mixer, false)? + ROW_GAP;
    let fix = row(
        '\u{e90f}',
        "Fix audio",
        "For crackling, distortion or no sound",
    )
    .act(Act::FixAudio);
    y += option_row(c, PAD, y, INNER, 64, &fix, false)?;
    let foot = if s.apps.is_empty() {
        "Apps show up here once they've played sound"
    } else {
        BACK
    };
    page_foot(c, y, foot)
}

/// One V1 volume row: the app's icon (else a glyph), name, a thin track with a knob, the percentage.
fn slider_row(
    c: &mut Canvas,
    y: u32,
    (name, icon, glyph): (&str, Option<&crate::ui::AppIcon>, char),
    level: Option<u8>,
    act: Act,
    line: bool,
) -> Result<()> {
    let t = c.t;
    let x = PAD;
    let id = c.key();
    // One key either way, so a late icon doesn't shift the keys after it.
    let mut speaker_key = None;
    match icon {
        Some((_, w, h, px)) => {
            let k = c.key();
            let img = glass_ui::Node::leaf(
                20,
                20,
                glass_ui::Paint::Image {
                    width: *w,
                    height: *h,
                    bgra: px.clone(),
                },
            )?;
            c.put(k, x + 14, y + 12, img);
        }
        // The master row's speaker is the one a drag swaps (`slide_paint`).
        None if matches!(act, Act::Volume(None)) => {
            let k = c.key();
            let n = level_glyph(c.ui, t, glyph == speaker(true))?;
            let (nw, nh) = n.size();
            c.put(
                k,
                x + 14 + 20u32.saturating_sub(nw) / 2,
                y + 12 + 20u32.saturating_sub(nh) / 2,
                n,
            );
            speaker_key = Some(k);
        }
        None => c.glyph([x + 14, y + 12, 20, 20], glyph, 14., t.text)?,
    }
    c.text_mid(x + 42, y, 100, 44, name, MENU_BOLD, t.text)?;
    let (tx, tw) = (x + 150, INNER - 150 - 58);
    c.rect(
        x + 14,
        y + 43,
        INNER - 28,
        1,
        if line { t.line } else { 0 },
        0.,
    )?;
    c.hover_rect(id, [tx, y + 19, tw, 6], t.card_on, t.card_hover, 3.)?;
    let [fill, knob, label] = [c.key(), c.key(), c.key()];
    let Some(level) = level else {
        return c.hit(id, [tx, y, tw, 44], act, name, Role::Slider);
    };
    let s = super::look::Slider {
        hit: id,
        fill,
        knob: Some(knob),
        label: Some(label),
        glyph: speaker_key,
        x: tx,
        w: tw,
        min: 0,
        level,
    };
    let fill = glass_ui::Node::leaf(
        tw,
        6,
        glass_ui::Paint::Rect {
            argb: t.on,
            radius: 3.,
            border: None,
        },
    )?
    .filled(s.share(level))?;
    c.put(s.fill, tx, y + 19, fill);
    c.rect_keyed(
        knob,
        [tx + s.knob_x(level), y + 15, 14, 14],
        0xffffffff,
        7.,
        None,
    )?;
    let words = level_label(c.ui, t, level)?;
    let ly = y + 44u32.saturating_sub(words.size().1) / 2;
    c.put(label, x + INNER - 54, ly, words);
    c.marks.sliders.push(s);
    c.hit(
        id,
        [tx, y, tw, 44],
        act,
        &format!("{name} {level}%"),
        Role::Slider,
    )
}

/// Fans and the RTX clock: what the firmware and nvidia-smi report; writes ask first.
fn fans_page(m: &Model) -> Page {
    // Every row stands in its place from the first frame; the readings land inside them.
    let fans = m.more.fans.as_ref();
    let mut rows = Vec::new();
    for (i, name) in ["CPU fan", "GPU fan"].iter().enumerate() {
        let Some(f) = fans else {
            rows.push(row('\u{e9ca}', *name, "Reading the fan"));
            continue;
        };
        let speed = f.rpm[i].map_or("Not reported".into(), |r| {
            if r == 0 {
                "Stopped".to_owned()
            } else {
                format!("{r} rpm")
            }
        });
        let curve = f.curves[i].map_or("Curve not readable on this model".into(), |c| {
            (0..8)
                .step_by(2)
                .map(|j| format!("{}°→{}%", c[j], c[j + 8]))
                .collect::<Vec<_>>()
                .join("  ")
        });
        rows.push(row('\u{e9ca}', format!("{name}{DOT}{speed}"), curve));
    }
    rows.push(
        row(
            '\u{e945}',
            "Fans at full speed",
            "Coolest and loudest · until the next mode change",
        )
        .act(Act::FanMaxAsk),
    );
    rows.push(
        row(
            '\u{e72c}',
            "G-Helper's fan curves",
            "Puts this mode's own curves back",
        )
        .act(Act::FanRestore),
    );
    let gpu = match fans.map(|f| f.clocks) {
        None => "Reading the clock".into(),
        Some(None) => "Not read: the RTX is idle or off".into(),
        Some(Some((now, cap))) => format!("{now} MHz now{DOT}up to {cap} MHz"),
    };
    rows.push(row('\u{e7f4}', "RTX clock", gpu));
    use crate::helper::Action as A;
    rows.push(
        row(
            '\u{e9f5}',
            "Cap the RTX at 1500 MHz",
            "Cooler and quieter · until the next mode change",
        )
        .act(Act::AdminAsk(A::GpuClock(1500))),
    );
    rows.push(
        row('\u{e777}', "Remove the clock cap", "Full RTX speed").act(Act::Admin(A::GpuClock(0))),
    );
    simple(
        "FANS AND GPU",
        "Fans",
        rows,
        "G-Helper sets fans and clocks again at each mode change",
    )
}

/// Admin jobs and the "Always run as admin" list.
fn admin_page(m: &Model) -> Page {
    use crate::helper::Action as A;
    let (running, installed) = m.more.helper;
    let state = if running {
        "Admin helper on · these run without a prompt"
    } else if installed {
        "Admin helper off · each asks Windows first"
    } else {
        "Install ModePicker V2 in Program Files to use admin jobs"
    };
    let mut rows = vec![
        row('\u{e90f}', "Admin tools", "Services, devices and DNS").go(View::Services),
        row(
            '\u{e90f}',
            "Restart the sound service",
            "Fixes crackling or missing sound",
        )
        .act(Act::FixAudio),
        row(
            '\u{e74d}',
            "Clean Windows' temp folder",
            "Files over 3 days and empty folders",
        )
        .act(Act::Admin(A::CleanWindowsTemp)),
        row('\u{e968}', "Flush DNS", "Websites that stopped opening").act(Act::Admin(A::DnsFlush)),
        row(
            '\u{e895}',
            "Reset the network",
            "Winsock and TCP/IP · needs a restart after",
        )
        .act(Act::AdminAsk(A::NetReset)),
        row(
            '\u{e769}',
            "Pause Windows Update for 7 days",
            "No updates or restarts this week",
        )
        .act(Act::Admin(A::PauseUpdates(7))),
        row('\u{e768}', "Resume Windows Update", "Updates as usual")
            .act(Act::Admin(A::ResumeUpdates)),
        row(
            '\u{e74c}',
            "Clean up Windows components",
            "DISM · takes several minutes",
        )
        .act(Act::AdminAsk(A::DismCleanup)),
    ];
    for p in &m.more.allowed {
        let name = p
            .file_stem()
            .map_or(String::new(), |s| s.to_string_lossy().into_owned());
        rows.push(
            row(
                '\u{e7ef}',
                format!("{name}{DOT}always as admin"),
                "Click to remove from the list",
            )
            .act(Act::Admin(A::AllowRemove(p.clone()))),
        );
    }
    simple("ADMIN TOOLS", "Admin", rows, state)
}

#[test]
fn pulse_arc_tracks_charge_and_caps_out_of_range_samples() {
    let ink = 0xff65dfba;
    let lit = |q| {
        charge_arc(q, ink)
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 64)
            .count()
    };
    let first = charge_arc(42, ink);
    assert!(std::sync::Arc::ptr_eq(&first, &charge_arc(42, ink)));
    assert!(!std::sync::Arc::ptr_eq(&first, &charge_arc(42, 0xff123456)));
    assert_eq!(std::sync::Arc::strong_count(&first), 1);
    assert_eq!(lit(0), 0);
    assert!(lit(1) > 0);
    assert!(lit(79) < lit(80));
    assert!(lit(99) < lit(100));
    assert_eq!(charge_arc(100, ink), charge_arc(255, ink));
}

#[cfg(test)]
#[test]
fn the_header_names_the_plan_the_card_shows() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut m = super::tests::model(true);
    let t = Theme::new(false);
    // The name's width in the header (an ellipsis never fits here).
    let named = |m: &Model| -> Result<u32> {
        let f = render(&ui, t, m, None, 0)?;
        let rows = f.tree.children().last().ok_or("rows")?;
        let name = (rows.children().iter()).find(|n| n.origin().0 == OUTER + 34);
        Ok(name.ok_or("name")?.size().0)
    };
    let width = |s: &str| -> Result<u32> {
        Ok(ui
            .label(s, ROW_TITLE.0, ROW_TITLE.1, 400, true, t.text)?
            .size()
            .0)
    };
    let now = m.friendly();
    assert_eq!(named(&m)?, width(&now)?);
    let to = Plan::LowPowerCharging;
    assert_ne!(now, plan_title(to));
    m.switching = Some(crate::ui::Switching {
        plan: to,
        id: None,
        line: String::new(),
        done: false,
        ok: false,
    });
    assert_eq!(named(&m)?, width(plan_title(to))?, "with the card, at once");
    // Refused: both go back to the mode in force.
    m.switching = m
        .switching
        .map(|s| crate::ui::Switching { done: true, ..s });
    assert_eq!(named(&m)?, width(&now)?);
    Ok(())
}
#[cfg(test)]
#[test]
fn the_stats_row_has_even_gaps() -> Result<()> {
    let ui = Ui::new_proof()?;
    let m = super::tests::model(true);
    let t = Theme::new(false);
    let f = render(&ui, t, &m, None, 0)?;
    let rows = f.tree.children().last().ok_or("rows")?;
    let cells = stat_cells(&m);
    let mut end = 0;
    for (i, view) in [View::Cpu, View::Mem, View::Gpu].into_iter().enumerate() {
        let id = f.find(&Act::Open(view)).ok_or("cell")?.id;
        let cell = rows.children().iter().find(|n| n.key() == Some(id));
        let cell = cell.ok_or("cell node")?;
        // Hover fill, icon, name, number, and the CPU's small graph: one press group.
        let kids = cell.children();
        assert_eq!(kids.len(), if i == 0 { 5 } else { 4 }, "{view:?}");
        let x = cell.origin().0;
        let right = |k: usize| x + kids[k].origin().0 + kids[k].size().0;
        let left = |k: usize| x + kids[k].origin().0;
        assert!(left(1) >= end + 8, "{view:?}: icon after {end}");
        assert!(left(2) >= right(1) + 4, "{view:?}: icon to name");
        assert!(left(3) >= right(2) + 4, "{view:?}: name to number");
        let number = |s: &str| ui.label(s, MENU_BOLD.0, MENU_BOLD.1, 400, true, t.text);
        end = left(3) + number(&cells[i].0)?.size().0;
        if i == 0 {
            assert!(left(4) >= end + 6, "number to graph");
            end = right(4);
        }
        assert!(end <= x + cell.size().0, "{view:?}: inside its cell");
    }
    Ok(())
}
#[cfg(test)]
#[test]
fn every_plan_name_fits_on_the_card() -> Result<()> {
    let ui = Ui::new_proof()?;
    for ac in [true, false] {
        let m = super::tests::model(ac);
        for (p, _) in m.plans() {
            let f = render(&ui, Theme::new(false), &m, None, 0)?;
            let [line, sets, _] = f.marks.preview.texts(Some(p));
            for s in [line, sets] {
                let need = ui.label(s, 12., 400, 400, true, 0xff000000)?.size().0;
                assert!(need <= mode_preview::LINE_W, "{p:?}: {need}");
            }
        }
    }
    Ok(())
}
