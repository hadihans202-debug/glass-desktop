//! Compositor comparison. Only the proof UI and generated data enter these windows.
use super::Result;
use glass_ui::{
    Input, Kind, Material, Node, Paint, Ui,
    diagnostics::{self, Observer},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const COLORS: [&str; 10] = [
    "clear", "frost", "graphite", "ocean", "teal", "mint", "lavender", "rose", "sunset", "ruby",
];

fn bar_scene(ui: &Ui, bg: u32, m: Material) -> Result<Node> {
    let mut pref = bar::Settings {
        wallpaper: bg,
        wash: m.wash,
        frosted: m.frosted,
        looks: bar::OUTLINE,
        ..Default::default()
    };
    pref.options.insert("bar_colour".into(), "glass".into());
    let mut data = bar::Data::fixture(true);
    data.playing = false;
    data.charging = false;
    Ok(bar::draw::render(
        ui,
        1100,
        &pref,
        &data,
        bar::Time::SAMPLE,
        &Default::default(),
        0,
    )?
    .1)
}

pub fn run(hidden: bool) -> Result<()> {
    let tick = diagnostics::last_input()?;
    let mut full = glass_sys::desktop::Fullscreen::default();
    let mut check = || -> Result<()> {
        if (!hidden && tick != diagnostics::last_input()?) || full.active(&[])? {
            return Err("interrupted".into());
        }
        Ok(())
    };
    let ui = Ui::new_proof()?;
    let dir = Path::new("comparison");
    std::fs::create_dir_all(dir)?;
    for dpi in [100, 150, 200] {
        for (wall, bg) in [
            ("bright", 0xf7eacc),
            ("dark", 0x182233),
            ("striped", 0xc6abff),
            ("document", 0xffffff),
        ] {
            let mut save = |name: &str, face: Node| -> Result<()> {
                check()?;
                let path = dir.join(format!("{wall}-{dpi}-{name}.png"));
                let (w, h) = face.size();
                let (w, h) = (w + 32, h + 32);
                let mut parts = vec![];
                for x in (0..w).step_by(42) {
                    let rgb = if wall == "striped" {
                        [bg, 0x39619b, 0xfcb6a0, 0x7bc5d1][x as usize / 42 % 4]
                    } else {
                        bg
                    };
                    parts.push((
                        x,
                        0,
                        Node::leaf(
                            (w - x).min(42),
                            h,
                            Paint::Rect {
                                argb: 0xff000000 | rgb,
                                radius: 0.,
                                border: None,
                            },
                        )?,
                    ));
                }
                if wall == "document" {
                    let sample = "Small text behind a transparent surface. 0123456789   ".repeat(6);
                    for y in (0..h.saturating_sub(19)).step_by(14) {
                        parts.push((0, y, ui.label(&sample, 11., 500, w, false, 0xff080808)?));
                    }
                }
                parts.push((16, 16, face));
                let tree = Node::leaf(w, h, Paint::Empty)?
                    .transparent()
                    .with_children(parts)?;
                let mut host = ui.host(Kind::Bar, &tree, dpi, !hidden)?;
                host.place([0, glass_sys::preview::display().preview_y(36)], 0., 0)?;
                if name == "dock-magnified" {
                    for i in 0..6 {
                        let dist = i as f32 - 3.;
                        let factor = 1.
                            + 0.30
                                * (dist.abs().min(2.5) * std::f32::consts::PI / 5.)
                                    .cos()
                                    .powi(2);
                        let dx = dist.clamp(-1., 1.)
                            * (0.19 + 0.06 * (dist.abs() - 1.).clamp(0., 1.))
                            * 42.
                            * host.scale();
                        host.anchored(10 + 8 * i, [0.5, 1.])?.target(
                            [dx, 0.],
                            [factor, factor],
                            glass_ui::Motion::resolve(
                                glass_ui::Preset::Default,
                                "layout",
                                |_| Some("0"),
                                true,
                                false,
                                false,
                            ),
                        )?;
                    }
                    host.download(
                        39,
                        glass_ui::Motion::resolve(
                            glass_ui::Preset::Default,
                            "layout",
                            |_| None,
                            glass_ui::windows_motion()?,
                            false,
                            false,
                        ),
                    )?;
                }
                if !hidden {
                    host.show_inactive()?;
                }
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(if hidden { 15 } else { 120 }) {
                    Input::pump(&mut [])?;
                    Input::wait(&host, Duration::from_millis(10))?;
                }
                let mut observer = if hidden {
                    Observer::proof(&host)?
                } else {
                    Observer::new(&host)?
                };
                for _ in 0..50 {
                    check()?;
                    Input::pump(&mut [])?;
                    Input::wait(&host, Duration::from_millis(12))?;
                    if observer.save_fixture(&path)? {
                        return Ok(());
                    }
                }
                Err("no comparison frame".into())
            };

            for name in COLORS {
                for frosted in [false, true] {
                    let m = Material {
                        wash: bar::config::color(name),
                        frosted,
                        ..Default::default()
                    };
                    save(
                        &format!("bar-{name}-{}", if frosted { "frosted" } else { "liquid" }),
                        bar_scene(&ui, bg, m)?,
                    )?;
                }
            }
            for state in ["clear", "frosted", "ocean", "rose", "magnified", "running"] {
                let m = Material {
                    wash: bar::config::color(state),
                    frosted: state == "frosted",
                    ..Default::default()
                };
                save(
                    &format!("dock-{state}"),
                    dock::comparison(&ui, m, bg, state)?,
                )?;
            }
            for (name, node) in bar::center::comparison(&ui, bg, Material::default())? {
                save(name, node)?
            }
        }
    }
    Ok(())
}
#[test]
fn matching_materials() -> Result<()> {
    let ui = Ui::new_proof()?;
    for (bg, dock_bg, bar_bg) in [
        (0xf7eacc, 0x182233, 0xc6abff),
        (0x182233, 0xc6abff, 0xf7eacc),
        (0xc6abff, 0xf7eacc, 0x182233),
    ] {
        for key in COLORS {
            for frosted in [false, true] {
                let m = Material {
                    wash: bar::config::color(key),
                    frosted,
                    ..Default::default()
                };
                let mut scenes = bar::center::comparison(&ui, bg, m)?;
                scenes.push(("dock", dock::comparison(&ui, m, dock_bg, "clear")?));
                scenes.push(("bar", bar_scene(&ui, bar_bg, m)?));
                for (name, node) in scenes {
                    let tone = match name {
                        "dock" => dock_bg,
                        "bar" => bar_bg,
                        // A desktop widget brings its own colours: this one is dark.
                        "widget" => glass_ui::Tone::Dark.ground(),
                        _ => bg,
                    };
                    let fill = bar::config::glass_fill(m.wash, tone, frosted);
                    let values = diagnostics::material_samples(&node, m);
                    assert!(!values.is_empty(), "{name} {key}");
                    // Same source on every plate, shown at the one strength of the slider
                    // (glass-ui `look`), at least 35% for a bar colour picked by name.
                    let picked = name == "bar" && m.wash != 0;
                    let clear = glass_ui::plate_alpha(glass_sys::tint::liquid(), false);
                    let clear = if picked { clear.max(89) } else { clear };
                    let expected = (fill & 0xffffff) | u32::from(clear) << 24;
                    for (source, shown) in values {
                        assert_eq!(source, fill, "{name} {key} source, frosted={frosted}");
                        assert_eq!(shown, expected, "{name} {key} shown, frosted={frosted}");
                    }
                }
            }
        }
    }
    Ok(())
}
