//! V1 PickerForm: the corner popups. Plug/unplug show every plan as a tile (PlanTiles); warnings,
//! GPU and charge answers and the planner's confirms show buttons or rows. Same sizes as V1.
use super::look::*;
use super::panel::{Row, option_row};
use super::{Act, DOT, Model, Switching, plan_look, plan_title};
use crate::core::{self, GpuStep, LimitError, Notice, Plan, SessionStats};
use crate::planner::check::{FixOutcome, Refused};
use crate::planner::plan::Applied;
use glass_ui::{Role, Ui};

pub const W: u32 = 373;
pub const PLAN_W: u32 = 448;
const PAD: u32 = 12;
const RADIUS: f32 = 15.;
/// The header's texts are centred in this band (top, height).
const HEAD: [u32; 2] = [7, 20];
/// The countdown line (`Popup::countdown` shortens it on the compositor).
pub const LINE: usize = 20;
pub const TIME: usize = 21;
pub fn countdown_label(ui: &Ui, t: Theme, held: bool, secs: u64) -> Result<glass_ui::Node> {
    let label = if held {
        "Held".to_owned()
    } else {
        format!("{secs}s")
    };
    // The size of the reading beside it, so both stand on one baseline.
    Ok(ui.label(&label, KEY.0, 500, 42, true, t.muted)?)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub glyph: Option<char>,
    pub title: String,
    pub desc: String,
    pub current: bool,
    /// None: a plain line (the apps a confirm will close).
    pub act: Option<Act>,
}
pub fn choice(
    g: Option<char>,
    title: impl Into<String>,
    desc: impl Into<String>,
    act: Act,
) -> Choice {
    Choice {
        glyph: g,
        title: title.into(),
        desc: desc.into(),
        current: false,
        act: Some(act),
    }
}
/// V1 Ok(text): "Got it", with the text as the popup's line.
pub fn ok(text: impl Into<String>) -> Choice {
    choice(None, "Got it", text, Act::Dismiss)
}
pub fn not_now() -> Choice {
    choice(None, "Not now", "Nothing changes", Act::Dismiss)
}

/// Every plan as a tile (V1 PlanTiles), for the plug and unplug popups.
#[derive(Clone, Debug, PartialEq)]
pub struct Tiles {
    pub ac: bool,
    pub plans: Vec<(Plan, i32)>,
    pub stats: Vec<(String, String)>,
    /// The one-tap full charge chip.
    pub trip: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub overline: String,
    pub title: String,
    pub body: Option<String>,
    pub choices: Vec<Choice>,
    pub warn: bool,
    /// Calibration step 1-3 (a three-part bar), 0 none.
    pub step: i32,
    pub tiles: Option<Tiles>,
    pub timeout_ms: u64,
    /// A new popup in the same group replaces this one.
    pub group: &'static str,
}
impl Card {
    pub fn info(
        overline: impl Into<String>,
        title: impl Into<String>,
        choices: Vec<Choice>,
    ) -> Self {
        Self {
            overline: overline.into(),
            title: title.into(),
            body: None,
            choices,
            warn: false,
            step: 0,
            tiles: None,
            timeout_ms: 30_000,
            group: "info",
        }
    }
    fn timed(mut self, ms: u64, group: &'static str) -> Self {
        self.timeout_ms = ms;
        self.group = group;
        self
    }
}

/// V1 PopupKind.Of: the colour of the dot, the reading and the first button.
pub fn kind(overline: &str, warn: bool) -> u32 {
    let o = overline.to_uppercase();
    if o.starts_with("BATTERY LOW") || o.contains("BATTERY DRAINING") {
        0xffffae9f
    } else if o.starts_with("TRIP CHARGE")
        || o.starts_with("PLUGGED IN")
        || o.starts_with("RESTART")
    {
        0xffa3e1b4
    } else if o.contains("CALIBRATION") || o.starts_with("ON BATTERY") {
        0xffa9d3ff
    } else if warn {
        0xffffd391
    } else {
        0xffa9d3ff
    }
}

// ---- The popups V1 showed ----

/// V1 PluggedLine.
fn plugged_line(m: &Model, limit_back: bool) -> String {
    let limit = m.status.stop_at();
    let mut parts = vec!["PLUGGED IN".to_owned()];
    if limit_back {
        parts.push(format!("LIMIT BACK TO {limit}%"));
    }
    let b = m.stats.battery.map(|b| b.value);
    let pct = b.and_then(|b| b.percent).map_or(0, i32::from);
    if pct >= limit {
        if !limit_back {
            parts.push(format!("AT THE {limit}% LIMIT"));
        }
    } else {
        parts.push(format!("CHARGING TO {limit}%"));
        if let Some(b) = b
            && let (Some(full), Some(now), Some(rate)) = (b.full_mwh, b.remaining_mwh, b.rate_mw)
            && let Some(eta) =
                core::charge_eta(f64::from(full), f64::from(now), limit, f64::from(rate))
        {
            parts.push(format!("{eta} TO GO"));
        }
    }
    parts.join(DOT).to_uppercase()
}
/// V1 UnpluggedLine.
fn unplugged_line(m: &Model) -> String {
    let pct = m.percent().map_or("—".into(), |p| format!("{p}%"));
    let left = m
        .status
        .mode()
        .and_then(|mode| m.time_left(mode))
        .map_or(String::new(), |l| format!("{DOT}ABOUT {l}"));
    format!("ON BATTERY{DOT}{pct}{left}").to_uppercase()
}

fn tiles(m: &Model, ac: bool, stats: Vec<(String, String)>) -> Tiles {
    let plans = m
        .status
        .reading
        .as_ref()
        .map_or_else(Vec::new, |r| core::hero_plans(ac, r));
    let trip = (ac && !m.status.held())
        .then(|| format!("Limit {}%{DOT}tap to charge to 100% once", m.status.limit));
    Tiles {
        ac,
        plans,
        stats,
        trip,
    }
}

pub fn session_stats(s: &SessionStats) -> Vec<(String, String)> {
    vec![
        (core::duration(f64::from(s.minutes)), "ON BATTERY".into()),
        (format!("{}%", s.used_pct), "USED".into()),
        (format!("{:.0} W", s.watts), "AVERAGE".into()),
    ]
}

pub fn notice(n: &Notice, m: &Model) -> Card {
    let group = super::notice_group(n);
    match n {
        Notice::Plugged {
            limit_back,
            session,
        } => Card {
            tiles: Some(tiles(
                m,
                true,
                session.as_ref().map(session_stats).unwrap_or_default(),
            )),
            ..Card::info(
                plugged_line(m, *limit_back),
                "Charger connected",
                Vec::new(),
            )
            .timed(15_000, group)
        },
        Notice::Unplugged => Card {
            tiles: Some(tiles(m, false, Vec::new())),
            ..Card::info(unplugged_line(m), "Charger disconnected", Vec::new()).timed(15_000, group)
        },
        Notice::BatteryLow(p) | Notice::BatteryCritical(p) => {
            let mut choices = Vec::new();
            let cur = m.status.mode();
            if let Some(r) = &m.status.reading
                && let Some(mb) = Plan::MaxBattery.mode(r)
            {
                choices.push(Choice {
                    current: cur == Some(mb),
                    ..choice(
                        Some(plan_look(Plan::MaxBattery).1),
                        "Max Battery",
                        format!("Stretch what's left{DOT}fans off"),
                        Act::Plan(Plan::MaxBattery),
                    )
                });
            }
            choices.push(Choice {
                current: cur == Some(core::SILENT),
                ..choice(
                    Some(plan_look(Plan::Silent).1),
                    "Silent",
                    format!("Quiet and efficient{DOT}smooth browsing"),
                    Act::Plan(Plan::Silent),
                )
            });
            let body = cur
                .and_then(|mode| m.time_left(mode))
                .map(|l| format!("About {l} left"));
            let title = if matches!(n, Notice::BatteryCritical(_)) {
                "Plug in now"
            } else {
                "Switch to a lower-power mode?"
            };
            Card {
                body,
                warn: true,
                ..Card::info(format!("Battery low{DOT}{p}%"), title, choices).timed(15_000, group)
            }
        }
        Notice::WeakCharger(p) => Card {
            warn: true,
            ..Card::info(
                format!("Battery draining{DOT}{p}%"),
                "Charger can’t keep up",
                vec![choice(
                    Some(plan_look(Plan::LowPowerCharging).1),
                    "Low-power charging",
                    format!("Silent{DOT}Eco GPU{DOT}fits a 45 W USB-C charger"),
                    Act::Plan(Plan::LowPowerCharging),
                )],
            )
            .timed(15_000, group)
        },
        Notice::TimedGaveUp => Card::info(
            "TIMED MODE",
            "Could not switch back",
            vec![ok("This mode stays on")],
        )
        .timed(60_000, group),
        Notice::Calibration(step) => calibration(m, *step),
        Notice::CalibrationDone { before } => {
            let after = m.stats.health_pct().map_or(-1, i32::from);
            let verdict = if *before <= 0 || after <= 0 {
                "Gauge refreshed".to_owned()
            } else if after - before >= 8 {
                "It was the gauge, not real wear".to_owned()
            } else if after < 60 {
                format!("Still worn{DOT}worth an ASUS warranty check")
            } else {
                format!("Gauge refreshed{DOT}this is the real health")
            };
            let result = if *before > 0 && after > 0 {
                format!("{before}% → {after}%")
            } else if after > 0 {
                format!("{after}%")
            } else {
                "unknown".into()
            };
            Card::info(
                format!("CALIBRATION DONE{DOT}LIMIT BACK TO {}%", m.status.limit),
                format!("Battery health {result}"),
                vec![ok(verdict)],
            )
            .timed(120_000, group)
        }
    }
}

/// V1 CalibPopup.
pub fn calibration(m: &Model, step: i32) -> Card {
    let ac = m.ac();
    let pct = m.percent().map_or("—".into(), |p| format!("{p}%"));
    let title = match (step, ac) {
        (1, _) => "Charge to 100%",
        (2, true) => "Unplug and use it down to 5%",
        (2, false) => "Use it down to 5%",
        (_, true) => "Charge back to 100%",
        (_, false) => "Plug in now",
    };
    let body = match (step, ac) {
        (2, _) => "ModePicker will tell you when to plug in.",
        (_, true) => "Leave it plugged in until fully charged.",
        (_, false) => "Plug in and leave it charging until full.",
    };
    let cancel = choice(
        None,
        "Cancel calibration",
        format!("Back to the {}% limit", m.status.limit),
        Act::CalibCancel,
    );
    Card {
        body: Some(body.into()),
        step,
        ..Card::info(
            format!("Battery calibration{DOT}Step {step} of 3{DOT}{pct}"),
            title,
            vec![ok(body), cancel],
        )
        .timed(30_000, "calibration")
    }
}
/// V1 CalibConfirm.
pub fn calib_confirm(m: &Model) -> Card {
    let health = m
        .stats
        .health_pct()
        .map_or(String::new(), |h| format!("{DOT}HEALTH {h}%"));
    Card::info(
        format!("BATTERY CALIBRATION{health}"),
        "Recalibrate the gauge",
        vec![
            choice(
                None,
                "Start calibration",
                format!("About a day{DOT}full charge, run down, full charge"),
                Act::CalibStart,
            ),
            not_now(),
        ],
    )
}
/// V1 TripPopup / StopTrip.
pub fn trip(m: &Model, on: bool, ok_: bool) -> Card {
    let limit = m.status.limit;
    if !ok_ && m.preview {
        return Card::info(
            "FULL CHARGE",
            format!("Preview{DOT}nothing changed"),
            vec![ok("Preview mode never changes the charge limit")],
        );
    }
    if !ok_ {
        return Card::info(
            "FULL CHARGE",
            "Couldn't set it",
            vec![ok("The battery didn't accept the change")],
        );
    }
    if on {
        Card::info(
            format!("Trip charge{DOT}100% limit"),
            "Charging to 100%",
            vec![
                choice(
                    None,
                    format!("Restore {limit}% now"),
                    format!("Your {limit}% limit returns when you plug in after the trip."),
                    Act::Trip(false),
                ),
                ok(""),
            ],
        )
    } else {
        Card::info(
            "FULL CHARGE OFF",
            format!("Back to the {limit}% limit"),
            vec![ok("Charge limit restored")],
        )
    }
}

fn gpu_name(g: i32) -> &'static str {
    match g {
        core::ECO => "Eco",
        core::ULTIMATE => "Ultimate",
        _ => "Standard",
    }
}
/// The GPU page's answers (V1 SetGpuMode popups); None when it simply switched.
pub fn gpu(step: GpuStep, target: i32, apps: &[String]) -> Option<Card> {
    Some(match step {
        GpuStep::Same | GpuStep::Switch => return None,
        GpuStep::CloseGameFirst => Card::info(
            format!("GPU MODE{DOT}NOT NOW"),
            "Close the game first",
            vec![ok("GPU changes wait until the game is closed")],
        ),
        GpuStep::ConfirmEco => Card {
            body: Some(format!(
                "{} {} on the RTX 4070: Eco turns it off, so {} may close or lose work.",
                apps.join(", "),
                if apps.len() == 1 { "is" } else { "are" },
                if apps.len() == 1 { "it" } else { "they" }
            )),
            warn: true,
            ..Card::info(
                format!("GPU MODE{DOT}ECO"),
                "Switch to Eco anyway?",
                vec![
                    choice(
                        None,
                        "Switch to Eco",
                        "Turns the RTX 4070 off",
                        Act::GpuConfirm(core::ECO),
                    ),
                    not_now(),
                ],
            )
        },
        GpuStep::ConfirmRestart => Card::info(
            format!("GPU MODE{DOT}RESTART NEEDED"),
            format!("Switch to {}?", gpu_name(target)),
            vec![
                choice(
                    None,
                    format!("Switch to {}", gpu_name(target)),
                    "Takes effect after a restart",
                    Act::GpuConfirm(target),
                ),
                not_now(),
            ],
        ),
    })
}
pub fn restart(target: Option<i32>) -> Card {
    let name = target.map_or("The GPU mode", gpu_name);
    Card::info(
        format!("RESTART{DOT}GPU MODE"),
        "Restart to finish",
        vec![ok(format!("{name} takes effect after a restart"))],
    )
}
pub fn limit(r: &std::result::Result<i32, LimitError>) -> Card {
    match r {
        Ok(p) => Card::info(
            format!("CHARGE LIMIT{DOT}{p}%"),
            format!("Stops at {p}%"),
            vec![ok("Kept after restarts and power changes")],
        ),
        Err(LimitError::Held) => Card::info(
            "CHARGE LIMIT",
            "Held at 100% for now",
            vec![ok("A trip charge or calibration is holding it")],
        ),
        Err(LimitError::Device(core::Fault::Preview)) => Card::info(
            "CHARGE LIMIT",
            format!("Preview{DOT}nothing changed"),
            vec![ok("Preview mode never changes the charge limit")],
        ),
        Err(LimitError::Device(_)) => Card::info(
            "CHARGE LIMIT",
            "Couldn't set it",
            vec![ok("The battery didn't accept the change")],
        ),
    }
}
pub fn game_block() -> Card {
    Card::info(
        "NOT NOW",
        "A game is running",
        vec![ok("Nothing is changed or closed during a game")],
    )
}
pub fn screen_block() -> Card {
    Card::info(
        "GPU MODE",
        "A screen is on the RTX",
        vec![ok("Eco would turn it off · unplug it first")],
    )
}
/// V1 ConfirmClose: every app that will be asked to close, then the choice.
pub fn confirm_close(
    overline: &str,
    heading: &str,
    apps: &[String],
    do_title: &str,
    do_desc: &str,
    act: Act,
) -> Card {
    let mut c: Vec<Choice> = apps
        .iter()
        .map(|a| Choice {
            act: None,
            ..choice(
                Some('\u{e711}'),
                a.clone(),
                "Will be asked to close, so it can save",
                Act::Dismiss,
            )
        })
        .collect();
    c.push(choice(Some('\u{e930}'), do_title, do_desc, act));
    c.push(Choice {
        glyph: Some('\u{e711}'),
        ..not_now()
    });
    Card::info(
        format!("{overline}{DOT}{} TO CLOSE", apps.len()),
        heading,
        c,
    )
}
pub fn applied(a: &Applied, steps: &[String]) -> Card {
    let n = |k: usize| format!("{k} {}", if k == 1 { "change" } else { "changes" });
    match a {
        Applied::Refused => Card::info(
            format!("PLAN{DOT}PREVIEW"),
            "Nothing changed",
            vec![ok("Preview mode never changes this laptop")],
        ),
        Applied::GpuBusy { done, skipped } => Card::info(
            "ECO SKIPPED",
            "The GPU is in use",
            vec![ok(format!("{} made · {skipped} skipped", n(*done)))],
        ),
        Applied::Done(k) => Card::info(
            "PLAN APPLIED",
            n(*k),
            vec![ok("Open the tuning page again for a new suggestion")],
        ),
        Applied::Stopped {
            done, game: true, ..
        } => Card::info(
            "PLAN STOPPED",
            "A game started",
            vec![ok(format!("{} made before it", n(*done)))],
        ),
        Applied::Stopped { done, failed, .. } => {
            let which = failed
                .and_then(|i| steps.get(i))
                .cloned()
                .unwrap_or_default();
            Card::info(
                "PLAN STOPPED",
                "A change didn't take",
                vec![ok(format!("{which}{DOT}{} made before it", n(*done)))],
            )
        }
    }
}
pub fn fix_confirm(what: &str, warn: &str) -> Card {
    Card::info(
        "FIX",
        format!("{what}?"),
        vec![choice(None, "Do it", warn, Act::FixRun), not_now()],
    )
}
pub fn fixed(r: &FixOutcome, what: &str) -> Card {
    match r {
        FixOutcome::Done(msg) => Card::info("FIX DONE", msg.clone(), vec![ok(what)]),
        FixOutcome::Failed(msg) => Card::info("FIX FAILED", msg.clone(), vec![ok(what)]),
        FixOutcome::Refused(Refused::Preview) => Card::info(
            format!("FIX{DOT}PREVIEW"),
            "Nothing changed",
            vec![ok("Preview mode never runs a fix")],
        ),
        FixOutcome::Refused(Refused::Game) => game_block(),
        FixOutcome::Refused(Refused::Busy) => Card::info(
            "ONE AT A TIME",
            "Another fix is still running",
            vec![ok("Wait for it to finish")],
        ),
        FixOutcome::Refused(Refused::NotOffered) => {
            Card::info("FIX", "Not offered", vec![ok("Run the check again")])
        }
    }
}

// ---- Drawing ----

/// Header text: V1 splits the overline into a category and a reading.
fn split(overline: &str, lower: bool) -> (String, String) {
    let mut parts = overline.splitn(2, DOT);
    let mut cat = parts.next().unwrap_or_default().to_owned();
    if cat.chars().count() > 1 && cat == cat.to_uppercase() {
        let mut ch = cat.chars();
        let first: String = ch.next().into_iter().collect();
        cat = first + &ch.as_str().to_lowercase();
    }
    let cat = cat.replace("Gpu", "GPU").replace("Rtx", "RTX");
    let reading = parts.next().unwrap_or_default();
    (
        cat,
        if lower {
            reading.to_lowercase()
        } else {
            reading.to_owned()
        },
    )
}

/// One popup. `left` is the countdown still to run (0..1); `secs` the whole seconds left.
#[allow(clippy::too_many_arguments)]
pub fn render(
    ui: &Ui,
    t: Theme,
    card: &Card,
    m: &Model,
    hover: Option<usize>,
    sw: Option<&Switching>,
    left: f32,
    secs: u64,
) -> Result<Frame> {
    let mut c = Canvas::new(ui, t, hover, 100);
    let w = if card.tiles.is_some() { PLAN_W } else { W };
    let width = w - 2 * PAD;
    let accent = t.hue(kind(&card.overline, card.warn));
    let ink = t.ink(accent);
    let (cat, mut reading) = split(&card.overline, card.tiles.is_some());

    // Header: dot, category, reading on the right, the close button.
    c.rect(PAD, 14, 6, 6, accent, 3.)?;
    let start = PAD + 12;
    let right = w - 82;
    let time = countdown_label(ui, t, hover.is_some(), secs)?;
    let [hy, hh] = HEAD;
    c.put(
        TIME,
        w - 78,
        hy + hh.saturating_sub(time.size().1) / 2,
        time,
    );
    let mut y = 32;
    let metric = (cat == "Battery low").then(|| std::mem::take(&mut reading));
    let cw = c.text_mid(start, hy, right - start, hh, &cat, KEY, t.text)?;
    c.text_right(
        right,
        hy,
        right.saturating_sub(start + cw + 9),
        hh,
        &reading,
        KEY,
        ink,
    )?;
    let id = c.key();
    c.hover_rect(id, [w - 32, 4, 26, 26], 0, t.card_hover, 13.)?;
    c.glyph([w - 32, 4, 26, 26], '\u{e711}', 10., t.text)?;
    c.hit(
        id,
        [w - 32, 4, 26, 26],
        Act::Dismiss,
        "Dismiss",
        Role::Button,
    )?;

    let buttons = card.tiles.is_none() && !card.choices.is_empty() && card.choices.len() <= 2;
    let context = card
        .body
        .clone()
        .or_else(|| buttons.then(|| card.choices[0].desc.clone()));
    if let Some(mt) = &metric {
        let mw = c.text_mid(PAD, y, width, 35, mt, METRIC, ink)?;
        if let Some(ctx) = &context {
            c.text_mid(
                PAD + mw + 9,
                y,
                width.saturating_sub(mw + 9),
                35,
                ctx,
                MENU,
                t.muted,
            )?;
        }
        y += 38;
    }
    if card.step > 0 {
        let unit = (width - 8) / 3;
        for i in 0..3 {
            c.rect(
                PAD + i * (unit + 4),
                y,
                unit,
                3,
                if (i as i32) < card.step {
                    accent
                } else {
                    t.card_on
                },
                1.5,
            )?;
        }
        y += 9;
    }
    // A switch asked from a popup replaces its title with the request's state (V1 `switched`).
    let status = sw.filter(|_| card.tiles.is_none());
    match status {
        Some(s) => {
            let col = if s.done && s.ok { t.ink(GREEN) } else { t.text };
            y += c.paragraph(PAD, y, width, &s.line, MENU_BOLD, col)?.max(24);
        }
        None => y += c.paragraph(PAD, y, width, &card.title, TITLE, t.text)?,
    }
    if metric.is_none()
        && let Some(ctx) = context.as_ref().filter(|s| !s.is_empty())
    {
        y += 3 + c.paragraph(PAD, y + 3, width, ctx, ROW_DESC, t.muted)?;
    }
    y += 9;

    let h = if let Some(tl) = &card.tiles {
        plan_tiles(&mut c, m, tl, y, w, sw, secs)?
    } else if buttons {
        let mut x = PAD;
        let restore = cat == "Trip charge";
        for (i, ch) in card.choices.iter().enumerate() {
            let id = c.key();
            let bw = (c.measure(&ch.title, MENU_BOLD)?.0 + 22).clamp(60, width);
            let filled = i == 0 && !restore;
            let plain = if restore {
                i == 0
            } else {
                i > 0 && (card.step > 0 || ch.title == "Not now")
            };
            let (off, over, text) = if filled {
                let f = if t.light { ink } else { accent };
                (
                    f,
                    mix(f, 0xffffffff, 0.15),
                    if t.light {
                        0xffffffff
                    } else {
                        mix(0xff1e2029, f, 0.12)
                    },
                )
            } else if plain {
                (0, t.card_hover, t.text)
            } else {
                (t.card_on, t.card_hover, t.text)
            };
            c.hover_rect(id, [x, y, bw, 34], off, over, 17.)?;
            c.text_center([x, y, bw, 34], &ch.title, MENU_BOLD, text)?;
            if let Some(a) = &ch.act {
                c.hit(id, [x, y, bw, 34], a.clone(), &ch.title, Role::Button)?;
            }
            x += bw + 7;
        }
        y + 34 + 14
    } else {
        for ch in &card.choices {
            let r = Row {
                glyph: ch.glyph,
                title: ch.title.clone(),
                desc: ch.desc.clone(),
                current: ch.current,
                act: ch.act.clone(),
                ..Row::default()
            };
            y += option_row(&mut c, PAD, y, width, 50, &r, true)? + 5;
        }
        y.saturating_sub(if card.choices.is_empty() { 0 } else { 5 }) + 14
    };
    // The countdown line along the bottom.
    let line = [PAD, h - 7, w - 2 * PAD, 2];
    c.rect(
        line[0],
        line[1],
        line[2],
        line[3],
        if t.light { 0x220e1a32 } else { 0x22ffffff },
        1.,
    )?;
    let bar = glass_ui::Node::leaf(
        line[2],
        2,
        glass_ui::Paint::Rect {
            argb: accent,
            radius: 1.,
            border: None,
        },
    )?
    .filled(left.clamp(0., 1.))?;
    c.put(LINE, line[0], line[1], bar);
    c.finish(w, h, RADIUS, 0)
}

fn tile_title(p: Plan) -> &'static str {
    match p {
        Plan::LowPowerCharging => "Low-power",
        Plan::GamingOnBattery => "Gaming",
        p => plan_title(p),
    }
}
fn rtx(p: Plan) -> &'static str {
    match p {
        Plan::Work => "RTX ready",
        Plan::Gaming | Plan::GamingOnBattery | Plan::Turbo => "RTX on",
        _ => "RTX off",
    }
}

/// V1 PlanTiles plus the stats band, trip chip and footer. Returns the popup's height.
fn plan_tiles(
    c: &mut Canvas,
    m: &Model,
    tl: &Tiles,
    mut y: u32,
    w: u32,
    sw: Option<&Switching>,
    secs: u64,
) -> Result<u32> {
    let t = c.t;
    let width = w - 2 * PAD;
    if !tl.stats.is_empty() {
        c.rect(PAD, y, width, 48, t.card, 14.)?;
        let cw = width / tl.stats.len() as u32;
        for (i, (v, l)) in tl.stats.iter().enumerate() {
            let x = PAD + i as u32 * cw;
            c.rect(
                x,
                y + 10,
                if i > 0 { 1 } else { 0 },
                28,
                if i > 0 { t.line } else { 0 },
                0.,
            )?;
            c.text(x + 14, y + 7, cw - 18, v, ROW_TITLE, t.text)?;
            c.text(x + 14, y + 30, cw - 18, l, TAG, t.muted)?;
        }
        y += 56;
    }
    let caption = if tl.ac {
        "SWITCH PLAN · BATTERY TIME IF UNPLUGGED"
    } else {
        "SWITCH PLAN · BATTERY TIME LEFT"
    };
    c.text(PAD + 2, y, width, caption, TAG, t.muted)?;
    let n = tl.plans.len().max(1) as u32;
    let tw = (width - (n - 1) * 8) / n;
    let cur = m.status.mode();
    let pending = sw.filter(|s| !s.done).map(|s| s.plan);
    let current = pending.or_else(|| tl.plans.iter().find(|p| Some(p.1) == cur).map(|p| p.0));
    for (i, (p, mode)) in tl.plans.iter().enumerate() {
        let id = c.key();
        let x = PAD + i as u32 * (tw + 8);
        let ty = y + 22;
        let (tint, g) = plan_look(*p);
        let tint = t.hue(tint);
        let on = current == Some(*p);
        let (off, over) = if on {
            let f = alpha(tint, if t.light { 0x30 } else { 0x40 });
            (f, f)
        } else {
            (t.card, t.card_hover)
        };
        // The fill is retained (picking a tile tints it); the rim is its own node and fades.
        let k = c.key();
        let fill = c.hover_fill(id, k, off, over);
        c.rect_keyed(k, [x, ty, tw, 136], fill, 18., None)?;
        let rim = c.key();
        if on {
            c.rect_keyed(rim, [x, ty, tw, 136], 0, 18., Some(alpha(tint, 0x60)))?;
        }
        // Plain, the disc is the ink: its glyph takes the ink's own contrast.
        let glyph = glass_sys::tint::hue(0xff1a1a20, t.on_ink);
        c.disc(x + 12, ty + 14, 36, tint, Some(g), 15., glyph)?;
        c.text(x + 12, ty + 58, tw - 20, tile_title(*p), MENU_BOLD, t.text)?;
        let est = m.estimate(*mode).unwrap_or_else(|| "—".into());
        c.text(x + 12, ty + 78, tw - 20, &est, ROW_TITLE, t.text)?;
        c.text(x + 12, ty + 102, tw - 20, rtx(*p), TILE_SUB, t.muted)?;
        c.hit(
            id,
            [x, ty, tw, 136],
            Act::Plan(*p),
            plan_title(*p),
            Role::Button,
        )?;
    }
    y += 158;
    if let Some(trip) = &tl.trip {
        let id = c.key();
        c.hover_rect(id, [PAD, y + 8, width, 28], t.card_on, t.card_hover, 14.)?;
        c.text_center([PAD, y + 8, width, 28], trip, TILE_SUB, t.text)?;
        c.hit(
            id,
            [PAD, y + 8, width, 28],
            Act::Trip(true),
            trip,
            Role::Button,
        )?;
        y += 36;
    }
    let (line, col) = match sw {
        Some(s) => (
            s.line.clone(),
            if s.done && s.ok {
                t.ink(GREEN)
            } else {
                t.muted
            },
        ),
        None => {
            let keep = current.map_or("Pick a plan".to_owned(), |p| {
                format!("Keeping {}", plan_title(p))
            });
            (
                if c.hover.is_some() {
                    keep
                } else {
                    format!("{keep} in {secs}s")
                },
                t.muted,
            )
        }
    };
    let h = y + 38;
    c.text_mid(PAD, h - 34, width, 21, &line, FOOTER, col)?;
    Ok(h)
}

// ---- V1 extras' popups (same words as V1) ----

fn warn(mut c: Card) -> Card {
    c.warn = true;
    c
}
fn g(c: char) -> Option<char> {
    Some(c)
}

/// The busiest app when it runs hot: (exe name, label, % CPU, has a window, background app).
pub struct HeatApp {
    pub name: String,
    pub label: String,
    pub cpu: u32,
    pub closable: bool,
    pub background: bool,
}
/// V1 CheckHeat's popup.
pub fn heat(temp: u8, app: Option<HeatApp>, silent: bool) -> Card {
    let mut ch = Vec::new();
    if silent {
        ch.push(choice(
            g('\u{e708}'),
            "Switch to Silent",
            "Lower power and fan speed",
            Act::Plan(Plan::Silent),
        ));
    }
    let title = app.as_ref().map_or("Check the vents".to_owned(), |a| {
        format!("{} is using {}% CPU", a.label, a.cpu)
    });
    let closable = app.as_ref().is_some_and(|a| a.closable);
    match app {
        Some(a) if a.closable => ch.push(choice(
            g('\u{e711}'),
            format!("Close {}", a.label),
            format!("Using {}% of the CPU{DOT}you can save first", a.cpu),
            Act::EndClose(a.name),
        )),
        Some(a) => {
            let what = if a.background {
                format!(
                    "Background app at {}% CPU{DOT}close it from its tray icon",
                    a.cpu
                )
            } else {
                format!("Windows task at {}% CPU{DOT}usually stops soon", a.cpu)
            };
            ch.push(choice(g('\u{e946}'), a.label, what, Act::Dismiss));
        }
        None => ch.push(ok("Use a hard, flat surface and keep the vents clear.")),
    }
    let body = if closable {
        if silent {
            "Close it after saving your work, or use Silent mode.".to_owned()
        } else {
            "Save your work before closing the app.".to_owned()
        }
    } else {
        ch[0].desc.clone()
    };
    let mut c = Card::info(format!("RUNNING HOT{DOT}{temp}°C"), title, ch).timed(20_000, "heat");
    c.body = Some(body);
    warn(c)
}
/// V1 CheckMemory's popup: the two biggest apps that can be closed, by (exe name, label, bytes).
pub fn memory(load: u8, apps: &[(String, String, u64)]) -> Card {
    let mut ch: Vec<Choice> = apps
        .iter()
        .take(2)
        .map(|(name, label, bytes)| {
            choice(
                g('\u{e711}'),
                format!("Close {label}"),
                format!("Using {}{DOT}you can save first", super::size(*bytes)),
                Act::EndClose(name.clone()),
            )
        })
        .collect();
    // Extras v2: free memory without closing anything (shows what came back).
    ch.push(choice(
        g('\u{e9f5}'),
        "Free memory now",
        "Pages out idle apps, nothing closes",
        Act::AppTrim,
    ));
    let mut c = if ch.len() == 1 {
        ch.push(choice(
            g('\u{e777}'),
            "Restart when you can",
            format!("Nothing big to close{DOT}a restart frees it all"),
            Act::Dismiss,
        ));
        Card::info(format!("MEMORY{DOT}{load}%"), "Memory is almost full", ch)
    } else {
        let mut c = Card::info(format!("MEMORY{DOT}{load}%"), "Memory is almost full", ch);
        c.body = Some("Save your work before closing an app.".into());
        c
    };
    c = c.timed(20_000, "memory");
    warn(c)
}
/// V1 GpuWatch's popup.
pub fn rtx_watch(a: &crate::extras::RtxApp) -> Card {
    let mut ch = Vec::new();
    if let Some(p) = &a.path {
        ch.push(choice(
            g('\u{e950}'),
            "Use integrated GPU",
            "Use Radeon next time this app opens to save power.",
            Act::UseIgpu(p.clone()),
        ));
    }
    ch.push(choice(
        g('\u{e711}'),
        "Keep RTX and don’t ask",
        "Don't ask about this app again",
        Act::GpuIgnore(a.name.clone()),
    ));
    warn(Card::info("RTX 4070 ACTIVE", a.label.clone(), ch).timed(20_000, "gpu"))
}
fn sleep_card(over: String, title: &str, tip: &str) -> Card {
    let report = choice(
        g('\u{e9d9}'),
        "Sleep report",
        "Check what kept your laptop awake.",
        Act::SleepReport,
    );
    warn(Card::info(over, title, vec![report, ok(tip)]).timed(30_000, "sleep"))
}
pub fn sleep_drain(lost: i32, minutes: f64) -> Card {
    let over = format!("SLEEP CHECK{DOT}−{lost}% in {}", super::dur(minutes));
    sleep_card(
        over,
        "Battery drained during sleep",
        "Normal is about 1% an hour",
    )
}
pub fn sleep_heat(temp: u8) -> Card {
    let over = format!("SLEEP CHECK{DOT}{temp}°C on wake");
    sleep_card(
        over,
        "High temperature during sleep",
        "Let it fully sleep before bagging it",
    )
}
pub fn break_reminder(minutes: f64) -> Card {
    let over = format!("BREAK REMINDER{DOT}{} on screen", super::dur(minutes));
    let ch = vec![
        choice(
            g('\u{e73e}'),
            "Start 20 s",
            "Look into the distance for 20 seconds.",
            Act::BreakStart,
        ),
        choice(
            g('\u{e823}'),
            "In 30 min",
            "Keep going for now",
            Act::Dismiss,
        ),
    ];
    Card::info(over, "Give your eyes a break", ch).timed(20_000, "break")
}
/// The 20 seconds themselves (V1 rang after them; here the line runs out).
pub fn break_running() -> Card {
    Card::info(
        "BREAK",
        "Look into the distance",
        vec![ok("20 seconds · the 2 hours start again")],
    )
    .timed(20_000, "break")
}
pub fn disk(free: u64) -> Card {
    let ch = vec![
        choice(
            g('\u{e90f}'),
            "Optimize",
            "Old temp files and clips",
            Act::Optimize,
        ),
        choice(
            g('\u{eda2}'),
            "Storage settings",
            "See what's using the space",
            Act::Settings("ms-settings:storagesense"),
        ),
        choice(g('\u{e823}'), "Not now", "Nothing changes", Act::Dismiss),
    ];
    let mut c = Card::info(
        format!("STORAGE LOW{DOT}{} free", crate::extras::gb(free)),
        "C: is almost full",
        ch,
    )
    .timed(30_000, "disk");
    c.body = Some("Optimize clears old temporary files and clips.".into());
    warn(c)
}
pub fn restart_reminder(days: u64, update: bool) -> Card {
    let first = if update {
        choice(
            g('\u{e777}'),
            "Update and restart",
            "Update ready. You’ll have 30 seconds to cancel.",
            Act::RestartNow,
        )
    } else {
        ok("Use Restart · Shut down doesn't clear memory")
    };
    let later = choice(
        g('\u{e823}'),
        "In 2 days",
        "Keep going for now",
        Act::RestartLater,
    );
    Card::info(
        format!("RESTART REMINDER{DOT}{days} days on"),
        "Time for a restart",
        vec![first, later],
    )
    .timed(30_000, "restart")
}
/// The same line every other "restart?" question carries: what it would cut off (`running`,
/// `glass_sys::cut_off::shared`; empty: no line).
pub fn with_running(mut c: Card, running: &str) -> Card {
    if !running.is_empty() {
        c.body = Some(format!("Also running: {running}"));
    }
    c
}
#[test]
fn a_restart_card_says_what_it_would_cut_off() {
    let card = with_running(restarting(), "2 downloads · call");
    assert_eq!(
        card.body.as_deref(),
        Some("Also running: 2 downloads · call")
    );
    assert_eq!(with_running(restart_reminder(5, true), "").body, None);
}
/// When its line runs out, the laptop restarts (ui::app runs it).
pub fn restarting() -> Card {
    let cancel = choice(
        g('\u{e711}'),
        "Cancel restart",
        "Save your work first · unsaved apps will stop it",
        Act::Dismiss,
    );
    Card::info("RESTARTING IN 30 S", "Finishing the update", vec![cancel])
        .timed(30_000, "restarting")
}

pub fn awake_start() -> Card {
    let cancel = choice(g('\u{e711}'), "Cancel", "Sleep as usual", Act::AwakeStop);
    Card::info(
        "STAY AWAKE · DOWNLOADS",
        "Staying awake",
        vec![
            ok("Keep the lid open · hibernates when they finish"),
            cancel,
        ],
    )
    .timed(30_000, "awake")
}
/// When its line runs out, the laptop hibernates if still nobody uses it (ui::app checks).
pub fn awake_away() -> Card {
    let ch = vec![
        choice(
            g('\u{e7e8}'),
            "Hibernate now",
            "Saves everything · uses no battery",
            Act::Hibernate,
        ),
        choice(
            g('\u{e711}'),
            "Stay awake",
            "Cancel · keep it on",
            Act::Dismiss,
        ),
    ];
    Card::info("DOWNLOADS FINISHED", "Going to hibernate", ch).timed(60_000, "hibernate")
}
pub fn awake_using() -> Card {
    Card::info(
        "DOWNLOADS FINISHED",
        "Staying awake",
        vec![ok("You’re using your laptop. Normal sleep settings apply.")],
    )
    .timed(30_000, "awake")
}
pub fn hibernate_failed() -> Card {
    Card::info(
        "HIBERNATE",
        "Couldn't hibernate",
        vec![ok("Hibernate may be turned off in Windows")],
    )
}

pub fn optimizing() -> Card {
    Card::info(
        "OPTIMIZE",
        "Cleaning up…",
        vec![ok("Temp files over 3 days · clips over 5 days")],
    )
    .timed(60_000, "optimize")
}
pub fn optimized(freed: u64, tweaks_off: usize) -> Card {
    let mut ch = vec![ok("Old temp files and clips gone")];
    if tweaks_off > 0 {
        let s = if tweaks_off == 1 { "" } else { "s" };
        ch.push(choice(
            g('\u{e713}'),
            format!("{tweaks_off} system tweak{s} still off"),
            "Open Settings › System",
            Act::Open(super::View::System),
        ));
    }
    Card::info(
        "OPTIMIZED",
        format!("{} freed", crate::extras::gb(freed)),
        ch,
    )
    .timed(30_000, "optimize")
}
pub fn shaders_game() -> Card {
    Card::info(
        "SHADER CACHES",
        "Close the game first",
        vec![ok("Its caches are in use while it runs")],
    )
}
pub fn shaders_offer(bytes: u64, driver: Option<&str>) -> Card {
    let size = crate::extras::gb(bytes);
    let over = driver.map_or_else(
        || format!("SHADER CACHES{DOT}{size}"),
        |v| format!("GPU DRIVER UPDATED{DOT}{v}"),
    );
    let ch = vec![
        choice(
            g('\u{e74d}'),
            "Clear shader caches",
            format!("May reduce stutter after an update{DOT}{size}"),
            Act::ShadersRun,
        ),
        choice(g('\u{e711}'), "Not now", "Keep them", Act::Dismiss),
    ];
    Card::info(over, "Clear the shader cache?", ch).timed(30_000, "shaders")
}
pub fn shaders_done(freed: u64) -> Card {
    Card::info(
        "SHADER CACHES CLEARED",
        format!("{} freed", crate::extras::gb(freed)),
        vec![ok("The first match may hitch a little while they rebuild")],
    )
    .timed(30_000, "shaders")
}
pub fn note_spared() -> Card {
    Card::info(
        "QUICK NOTE",
        "Saved to a second file",
        vec![ok("Quick Notes (unsaved).txt, beside your notes")],
    )
}
pub fn no_clips() -> Card {
    Card::info(
        "GAME CLIPS",
        "No clips yet",
        vec![ok("NVIDIA saves Fortnite highlights here")],
    )
}
pub fn wifi_running() -> Card {
    Card::info(
        "WI-FI FIX",
        "Resetting Wi-Fi…",
        vec![ok("Takes about 20 seconds · you'll be offline briefly")],
    )
    .timed(60_000, "wifi")
}
/// `ssid`: the network it is on; `wlan`: on Wi-Fi at all.
pub fn wifi_done(online: bool, wlan: bool, ssid: Option<&str>) -> Card {
    let (title, line) = if online {
        (
            "Back online",
            ssid.map_or("Connected".to_owned(), |s| format!("Connected to {s}")),
        )
    } else if wlan {
        (
            "Still no internet",
            "Wi-Fi is connected · the router or provider may be down".to_owned(),
        )
    } else {
        (
            "Still no internet",
            "Not connected · pick a network in Windows' Wi-Fi menu".to_owned(),
        )
    };
    Card::info("WI-FI FIX", title, vec![ok(line)]).timed(30_000, "wifi")
}
/// V1 ConfirmEnd: close it nicely when it has a window, or end it.
pub fn end_task(label: &str, name: &str, closable: bool) -> Card {
    let mut ch = Vec::new();
    if closable {
        ch.push(choice(
            g('\u{e711}'),
            "Close it",
            "Asks it to close, so it can save first",
            Act::EndClose(name.into()),
        ));
    }
    ch.push(choice(
        g('\u{e74d}'),
        "End task",
        "Stops it at once · unsaved work in it is lost",
        Act::EndKill(name.into()),
    ));
    ch.push(choice(
        g('\u{e73e}'),
        "Keep it",
        "Nothing changes",
        Act::Dismiss,
    ));
    Card::info("END TASK", label, ch).timed(30_000, "end")
}
pub fn end_failed(label: &str) -> Card {
    Card::info(
        "END TASK",
        format!("{label} is still running"),
        vec![ok("Windows didn't let it be ended")],
    )
    .timed(30_000, "end")
}
pub fn force_protected() -> Card {
    Card::info(
        "FORCE CLOSE",
        "Can't close that one",
        vec![ok("It's part of Windows")],
    )
}
pub fn force_closed(label: &str) -> Card {
    Card::info(
        "FORCE CLOSE",
        format!("{label} closed"),
        vec![ok("It had stopped responding")],
    )
}
pub fn force_ask(label: &str, pid: u32) -> Card {
    let ch = vec![
        choice(
            g('\u{e711}'),
            "Force close anyway",
            "Anything unsaved in it is lost",
            Act::ForceKill(pid),
        ),
        choice(
            g('\u{e73e}'),
            "Leave it open",
            "Nothing changes",
            Act::Dismiss,
        ),
    ];
    Card::info("FORCE CLOSE", format!("{label} is responding"), ch)
}
pub fn search_copy() -> Card {
    Card::info(
        "SEARCH",
        "Copy it first",
        vec![ok(
            "In a terminal, or with a picture or files copied: copy the text, then press Ctrl+Alt+S",
        )],
    )
}
pub fn search_none() -> Card {
    Card::info(
        "SEARCH",
        "Nothing selected",
        vec![ok("Select some text, then press Ctrl+Alt+S")],
    )
}

// ---- Admin jobs, fans, sound and lights (V1 FixAudio, HeadphonesGone, QuietWakePopup) ----

pub fn audio_fixing() -> Card {
    Card::info(
        "AUDIO FIX",
        "Restarting audio…",
        vec![ok(format!(
            "Takes about 10 seconds{DOT}sound stops briefly"
        ))],
    )
    .timed(60_000, "audio")
}
/// `output`: the working output's name, None if there's still none; `err`: it couldn't run.
pub fn audio_done(output: Option<&str>, err: Option<&str>) -> Card {
    let (title, line) = match (output, err) {
        (_, Some(e)) => ("Audio not restarted", admin_reason(e)),
        (Some(o), _) => ("Sound is back", format!("Playing through {o}")),
        (None, _) => (
            "Still no sound",
            "Restart the laptop if it stays silent".to_owned(),
        ),
    };
    Card::info("AUDIO FIX", title, vec![ok(line)]).timed(30_000, "audio")
}
fn admin_reason(e: &str) -> String {
    match e {
        "declined" => "Windows' admin prompt was declined".into(),
        "helper off" => "Turn on the admin helper in Settings › Hardware".into(),
        "preview" => format!("Preview{DOT}nothing was changed"),
        "err busy" => format!("Another admin job is running{DOT}try again soon"),
        "connection changed" => "Connection changed · reopen DNS".into(),
        "err already paused" => "Updates are already paused".into(),
        _ => "Windows refused it".into(),
    }
}
fn job_name(a: &crate::helper::Action) -> String {
    use crate::helper::Action as A;
    match a {
        A::CleanWindowsTemp => "Windows temp cleaned".into(),
        A::DnsFlush => "DNS flushed".into(),
        A::Dns(..) => "IPv4 DNS updated".into(),
        A::Device(true, _) => "Device enabled".into(),
        A::Device(false, _) => "Device disabled".into(),
        A::Service(crate::helper::Svc::Start, _) => "Service started".into(),
        A::Service(..) => "Service restarted".into(),
        A::NetReset => "Network reset".into(),
        A::PauseUpdates(d) => format!("Updates paused for {d} days"),
        A::ResumeUpdates => "Updates resumed".into(),
        A::DismCleanup => "Windows components cleaned".into(),
        A::GpuClock(0) => "RTX clock cap removed".into(),
        A::GpuClock(c) => format!("RTX capped at {c} MHz"),
        A::AllowRemove(_) => "Removed from the admin list".into(),
        A::HelperRemove => "Admin helper removed".into(),
        A::HelperInstall => "Admin helper on".into(),
        _ => "Done".into(),
    }
}
/// Confirm before a slow or disruptive admin job.
pub fn admin_ask(a: &crate::helper::Action) -> Card {
    use crate::helper::Action as A;
    let (title, line) = match a {
        A::NetReset => (
            "Reset the network?",
            "Wi-Fi drops now · restart afterwards to finish",
        ),
        A::DismCleanup => (
            "Clean up Windows components?",
            "Several minutes · old update files go",
        ),
        A::GpuClock(_) => (
            "Cap the RTX at 1500 MHz?",
            "Cooler and quieter in games · fewer FPS",
        ),
        A::Dns(_, None) => (
            "Restore automatic DNS?",
            "Your network will choose the IPv4 resolver",
        ),
        A::Dns(_, Some(_)) => (
            "Change IPv4 DNS?",
            "Replaces current DNS · private sites may fail",
        ),
        A::Device(true, _) => (
            "Enable this device?",
            "Apps with permission can use it again",
        ),
        A::Device(false, _) => (
            "Disable this device?",
            "Unavailable to apps until enabled again",
        ),
        A::Service(crate::helper::Svc::Start, _) => {
            ("Start this service?", "Windows will run this service now")
        }
        A::Service(_, id) => (
            "Restart this service?",
            match id.as_str() {
                "Audiosrv" => "Audio will briefly stop",
                "Spooler" => "Printing may pause briefly",
                "WSearch" => "Search may briefly stop responding",
                _ => "An update in progress may be interrupted",
            },
        ),
        _ => ("Run this admin job?", "Needs admin rights"),
    };
    let ch = vec![
        choice(g('\u{e73e}'), "Do it", line, Act::Admin(a.clone())),
        not_now(),
    ];
    Card::info("ADMIN", title, ch).timed(30_000, "admin")
}
/// `freed`: bytes, for the temp cleanup.
pub fn admin_done(a: &crate::helper::Action, r: &std::result::Result<String, String>) -> Card {
    let (title, line) = match r {
        Ok(s) => {
            let extra = s
                .strip_prefix("ok ")
                .and_then(|n| n.parse::<u64>().ok())
                .map(|b| format!("{} freed", crate::extras::gb(b)))
                .or_else(|| (s == "ok restart").then(|| "Restart to finish".to_owned()))
                .or_else(|| (s == "ok started").then(|| "Runs in the background".to_owned()))
                .unwrap_or_else(|| "Done".into());
            // The helper runs a long job (DISM) beside its pipe and answers at once.
            let title = if s == "ok started" {
                "Windows cleanup started".into()
            } else {
                job_name(a)
            };
            (title, extra)
        }
        Err(e) => ("Not done".to_owned(), admin_reason(e)),
    };
    Card::info("ADMIN", title, vec![ok(line)]).timed(20_000, "admin")
}
pub fn fans_max_ask() -> Card {
    let ch = vec![
        choice(
            g('\u{e945}'),
            "Full speed",
            "Loud · until the next mode change",
            Act::FanMax,
        ),
        not_now(),
    ];
    Card::info("FANS", "Run the fans at full speed?", ch).timed(30_000, "fans")
}
#[test]
fn restoring_the_fan_curves_says_so() {
    assert_eq!(fans_done(true, false).title, "Fan curves restored");
    assert_eq!(fans_done(true, true).title, "Fans at full speed");
    assert_eq!(fans_done(false, false).title, "Fans unchanged");
}
pub fn fans_done(ok_: bool, max: bool) -> Card {
    let (t, l) = match (ok_, max) {
        (true, true) => (
            "Fans at full speed",
            "Change mode or pick G-Helper's curves to stop",
        ),
        (true, false) => ("Fan curves restored", "This mode's own curves are back"),
        _ => ("Fans unchanged", "This model refused the fan curve"),
    };
    Card::info("FANS", t, vec![ok(l)]).timed(20_000, "fans")
}
pub fn helper_install() -> Card {
    Card::info(
        "ADMIN HELPER",
        "Install ModePicker first",
        vec![ok(
            "The helper only runs from Program Files, where apps can't change it",
        )],
    )
    .timed(30_000, "admin")
}
pub fn headphones_gone(muted: bool) -> Card {
    let c = if muted {
        choice(
            g('\u{e767}'),
            "Unmute speakers",
            "Reconnect headphones or use the speakers.",
            Act::Unmute,
        )
    } else {
        choice(
            g('\u{e768}'),
            "Resume on speakers",
            "Reconnect headphones or use the speakers.",
            Act::PlayPause,
        )
    };
    let title = if muted {
        "Speakers muted"
    } else {
        "Playback paused"
    };
    Card::info(
        "HEADPHONES DISCONNECTED",
        title,
        vec![c, ok("Reconnect them to keep listening")],
    )
    .timed(30_000, "headphones")
}
/// `ssid`: the Wi-Fi it woke on (None: none, or Windows hides the name without location).
pub fn quiet_wake(ssid: Option<&str>) -> Card {
    let mut ch = vec![choice(
        g('\u{e767}'),
        "Unmute",
        if ssid.is_some() {
            "Mark this network as home to keep sound on here."
        } else {
            "No home network detected."
        },
        Act::Unmute,
    )];
    if let Some(s) = ssid {
        ch.push(choice(
            g('\u{e80f}'),
            "This is home",
            format!("Never mute on {s}"),
            Act::QuietHome(s.to_owned()),
        ));
    }
    Card::info(
        format!("Quiet wake{DOT}{}", ssid.unwrap_or("No Wi-Fi")),
        "Speakers muted",
        ch,
    )
    .timed(30_000, "quiet")
}
