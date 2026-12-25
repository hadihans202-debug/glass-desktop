//! What another plan would change, said on the plan card's own line while its icon is hovered.
use super::*;

/// Only what the model already knows. The fans are named by profile: G-Helper may run the
/// owner's own curve in it, so nothing is said about noise, nor about custom modes.
pub fn mode_changes(m: &Model, to: Plan, mode: i32) -> String {
    let fans = match mode {
        core::SILENT => Some("silent fans"),
        core::BALANCED => Some("balanced fans"),
        core::TURBO => Some("turbo fans"),
        _ => None,
    };
    let wants_rtx = match to {
        Plan::Work | Plan::Gaming | Plan::GamingOnBattery | Plan::Turbo => true,
        Plan::Silent | Plan::MaxBattery | Plan::LowPowerCharging => false,
    };
    let rtx = match (m.status.gpu(), wants_rtx) {
        // A plan never leaves Ultimate (that needs a restart).
        (core::ULTIMATE, _) => Some("RTX stays on"),
        (core::ECO, true) => Some("RTX on"),
        // Kept on for a game, an app or a screen; not checked here (it can wake the chip).
        (core::STANDARD, false) => Some("RTX off if free"),
        // A custom mode with nothing else to say.
        (core::ECO | core::STANDARD, _) if fans.is_none() => Some("RTX unchanged"),
        _ => None,
    };
    let parts: Vec<&str> = fans.into_iter().chain(rtx).collect();
    parts.join(DOT)
}

/// On battery: this plan's time left, once its drain was learned (never a guess).
fn learned_left(m: &Model, mode: i32) -> Option<String> {
    m.stats.watts.get(&mode)?;
    Some(format!("{} left", m.time_left(mode)?))
}

/// The plan card's texts a hover swaps, at rest and per other plan: the two lines under the
/// name ("Gaming would set:" over what it sets), and the time top right.
#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub line: usize,
    pub sets: usize,
    pub time: usize,
    rest: [String; 3],
    plans: Vec<(Plan, [String; 3])>,
}
impl Preview {
    /// `keys`: the lines' and the time's. Nothing to preview while a switch runs or for the
    /// plan in force; with the row off a hover only names the plan.
    pub(super) fn new(
        m: &Model,
        plans: &[(Plan, i32)],
        current: Option<usize>,
        keys: [usize; 3],
        rest: [String; 3],
    ) -> Self {
        let says = m.more.settings.feature("modechips");
        let on = pending(m, plans).is_none();
        let others = plans
            .iter()
            .enumerate()
            .filter(|p| on && Some(p.0) != current);
        let texts = others.map(|(_, &(plan, mode))| {
            let sets = if says {
                mode_changes(m, plan, mode)
            } else {
                String::new()
            };
            let name = plan_title(plan);
            let line = if sets.is_empty() {
                format!("Switch to {name}")
            } else {
                format!("{name} would set:")
            };
            let time = if m.ac() || !says {
                rest[2].clone()
            } else {
                learned_left(m, mode).unwrap_or_default()
            };
            (plan, [line, sets, time])
        });
        Self {
            plans: texts.collect(),
            line: keys[0],
            sets: keys[1],
            time: keys[2],
            rest,
        }
    }
    /// The lines and the time while `hovered` is under the pointer.
    pub fn texts(&self, hovered: Option<Plan>) -> &[String; 3] {
        (self.plans.iter().find(|p| Some(p.0) == hovered)).map_or(&self.rest, |p| &p.1)
    }
    pub(super) fn says(&self, plan: Plan) -> Option<&str> {
        let sets = self.plans.iter().find(|p| p.0 == plan)?.1[1].as_str();
        (!sets.is_empty()).then_some(sets)
    }
    /// Every text the time slot may show.
    pub(super) fn times(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.rest)
            .chain(self.plans.iter().map(|p| &p.1))
            .map(|t| t[2].as_str())
    }
}

/// Fixed widths, so a hover repaints only the sprite.
pub const LINE_W: u32 = 184;
pub const TIME_W: u32 = 76;
pub fn line_label(ui: &Ui, t: Theme, s: &str) -> Result<glass_ui::Node> {
    Ok(ui
        .label(s, 12., 400, LINE_W, true, t.muted)?
        .fixed_width(LINE_W, glass_ui::Align::Start)?)
}
pub fn time_label(ui: &Ui, t: Theme, s: &str) -> Result<glass_ui::Node> {
    Ok(ui
        .label(s, FOOTER.0, FOOTER.1, TIME_W, true, t.muted)?
        .fixed_width(TIME_W, glass_ui::Align::End)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::app::plan_hover;
    use crate::ui::tests::model;
    use glass_ui::{Input, diagnostics::Observer};
    use std::time::Instant;
    const SETTLE: Duration = Duration::from_millis(400);
    type R = std::result::Result<(), Box<dyn std::error::Error>>;

    fn with_gpu(ac: bool, gpu: i32) -> Model {
        let mut m = model(ac);
        if let Some(r) = m.status.reading.as_mut() {
            r.gpu = gpu;
        }
        assert_eq!(m.status.gpu(), gpu);
        m
    }

    #[test]
    fn mode_changes_only_says_known_things() {
        use Plan::*;
        let custom = 3;
        for (gpu, plan, mode, says) in [
            (core::ECO, Turbo, core::TURBO, "turbo fans · RTX on"),
            (
                core::ECO,
                GamingOnBattery,
                core::BALANCED,
                "balanced fans · RTX on",
            ),
            (core::ECO, Work, custom, "RTX on"),
            (core::ECO, Silent, core::SILENT, "silent fans"),
            (core::ECO, MaxBattery, custom, "RTX unchanged"),
            (
                core::STANDARD,
                Silent,
                core::SILENT,
                "silent fans · RTX off if free",
            ),
            (
                core::STANDARD,
                LowPowerCharging,
                core::SILENT,
                "silent fans · RTX off if free",
            ),
            (core::STANDARD, MaxBattery, custom, "RTX off if free"),
            (core::STANDARD, Turbo, core::TURBO, "turbo fans"),
            (core::STANDARD, Work, custom, "RTX unchanged"),
            (
                core::ULTIMATE,
                Silent,
                core::SILENT,
                "silent fans · RTX stays on",
            ),
            (
                core::ULTIMATE,
                Turbo,
                core::TURBO,
                "turbo fans · RTX stays on",
            ),
            (-1, Turbo, core::TURBO, "turbo fans"),
            (-1, Work, custom, ""),
        ] {
            assert_eq!(
                mode_changes(&with_gpu(true, gpu), plan, mode),
                says,
                "{gpu} {plan:?}"
            );
        }
    }

    #[test]
    fn the_time_is_learned_or_left_out() {
        let mut m = model(false);
        m.stats.watts = [(core::SILENT, 10.)].into();
        assert_eq!(learned_left(&m, core::TURBO), None, "never a guess");
        assert!(learned_left(&m, core::SILENT).is_some_and(|t| t.ends_with(" left")));
        assert_eq!(
            learned_left(&model(true), core::SILENT),
            None,
            "on the charger"
        );
    }

    /// Every line fits, the swap is in place (no re-render), and a redraw while hovered keeps it.
    #[test]
    fn a_hover_swaps_one_line_and_a_redraw_keeps_it() -> R {
        let ui = Ui::new_proof()?;
        let t = Theme::new(false);
        for (ac, gpu) in [
            (true, core::STANDARD),
            (true, core::ECO),
            (true, core::ULTIMATE),
            (false, core::STANDARD),
            (false, core::ECO),
            (false, core::ULTIMATE),
        ] {
            let m = with_gpu(ac, gpu);
            let f = render(&ui, t, &m, None, 0)?;
            assert!(f.cut.is_empty(), "{:?}", f.cut);
            let plans = m.plans();
            let current = m.current(&plans).map(|i| plans[i].0);
            let p = &f.marks.preview;
            let rest = p.texts(None).clone();
            for (id, (plan, _)) in f.marks.plan_icons.iter().zip(&plans) {
                assert!(f.fill_only(None, Some(*id)), "no re-render");
                let texts @ [line, sets, time] = p.texts(Some(*plan));
                if Some(*plan) == current {
                    assert_eq!(texts, &rest);
                    continue;
                }
                // Read alone, no line can be taken for the plan in force's.
                assert_eq!(line, &format!("{} would set:", plan_title(*plan)));
                assert!(!sets.is_empty() && !sets.contains("restart"));
                let wide = |s: &str, f: Font| ui.label(s, f.0, f.1, 4096, true, t.text);
                for s in [line, sets] {
                    assert!(wide(s, Font(12., 400))?.size().0 <= LINE_W, "{s}");
                }
                assert!(wide(time, FOOTER)?.size().0 <= TIME_W, "{time}");
                // The 2 s redraw while it is hovered: same keys, same texts.
                let again = render(&ui, t, &m, Some(*id), 0)?;
                assert_eq!(again.keys(), f.keys());
                assert_eq!(again.marks.preview.line, p.line);
            }
        }
        Ok(())
    }

    /// Pixels of the plan card, hidden: hover changes the line, leaving brings it back, and the
    /// hovered redraw draws what the swap drew.
    #[test]
    fn hover_and_redraw_draw_the_same_line() -> R {
        let ui = Ui::new_proof()?;
        let t = Theme::new(false);
        let m = with_gpu(false, core::STANDARD);
        let f = render(&ui, t, &m, None, 0)?;
        let plans = m.plans();
        let current = m.current(&plans).ok_or("current")?;
        let other = (current + 1) % plans.len();
        let id = f.marks.plan_icons[other];
        let hovered = render(&ui, t, &m, Some(id), 0)?;
        let speed = |_: &str| None;
        let preset = glass_ui::Preset::Default;
        let motion = glass_ui::Motion::resolve(preset, "menus", speed, true, false, false);
        let mut host = ui.host(glass_ui::Kind::Popup, &f.tree, 100, false)?;
        // The line under the name, and the time top right, once the 150 ms fades are over.
        let [x, y] = [f.card[0] + PAD + 20, f.card[1] + 44 + FADE];
        let look = |host: &glass_ui::Host| -> Result<[Vec<u8>; 3]> {
            let (s, mut obs) = (host.scale(), Observer::proof(host)?);
            let (mut seen, end) = (<[Vec<u8>; 3]>::default(), Instant::now() + SETTLE);
            while Instant::now() < end {
                Input::pump(&mut [])?;
                Input::wait(host, Duration::from_millis(8))?;
                obs.inspect_fixture(None, |w, _, px| {
                    let area = |[x, y, aw, h]: [u32; 4]| {
                        let [x, y, aw, h] = [x, y, aw, h].map(|v| (v as f32 * s) as usize);
                        (y..y + h)
                            .flat_map(|r| {
                                let row = (r * w as usize + x) * 4;
                                px[row..row + aw * 4].iter().copied()
                            })
                            .collect()
                    };
                    seen = [
                        area([x, y + 70, LINE_W, 22]),
                        area([x + LINE_W - TIME_W, y + 12, TIME_W, 20]),
                        area([x, y + 12, 80, 20]),
                    ];
                })?;
            }
            assert!(!seen[0].is_empty(), "no frame seen");
            Ok(seen)
        };
        let rest = look(&host)?;
        plan_hover(&ui, t, &mut host, &f, None, Some(id), motion);
        let swapped = look(&host)?;
        assert!(swapped[0] != rest[0], "the line says what changes");
        assert!(swapped[1] != rest[1], "the time is the hovered plan's");
        assert!(
            swapped[2] == rest[2],
            "the dot's words stay the active plan's"
        );
        host.animate_tree(hovered.tree.clone(), motion)?;
        assert!(look(&host)? == swapped, "a redraw while hovered keeps both");
        plan_hover(&ui, t, &mut host, &hovered, Some(id), None, motion);
        assert!(look(&host)? == rest, "leaving brings them back");
        Ok(())
    }
}
