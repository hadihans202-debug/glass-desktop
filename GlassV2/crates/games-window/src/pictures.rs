//! Synthetic fixtures and hidden renders. Made-up games, generated art, no data from this PC.
use crate::{
    art::{self, Bitmap},
    model::{Filter, Side, Sort, Title, shown, sorted},
    ui::{self, Grid, Key, Result, Theme},
};
use glass_ui::{Node, Paint, Ui};
use std::{collections::HashMap, path::Path};

pub const NOW: u64 = 1_797_000_000;
const NAMES: [&str; 16] = [
    "Synth Quest",
    "Neon Drift",
    "Hollow Peaks",
    "Starfall Tactics",
    "Ember Road",
    "Tidebreak",
    "Lumen Atlas",
    "Glass Orchard",
    "Iron Lantern",
    "Paper Comets",
    "Moss & Marrow",
    "Velvet Circuit",
    "Northwind Rally",
    "Cinder Bloom",
    "Echo Harbor",
    "Quiet Orbit",
];
pub fn titles() -> Vec<Title> {
    NAMES
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let i32 = i as u64;
            Title {
                key: match i % 4 {
                    0 | 1 => format!("steam:{}", 900_001 + i),
                    2 => format!("epic:Fixture{i}"),
                    _ => format!("manual:d:\\games\\fixture{i}.exe"),
                },
                name: (*name).into(),
                location: format!("fixture://{i}"),
                folder: Some(format!("fixture-{i}")),
                // Generated art, drawn by the cover worker; one game has none.
                cover: (i != 9).then(|| format!("fixture:{i}")),
                minutes: [
                    2140, 610, 95, 0, 1220, 45, 3380, 12, 760, 0, 300, 1800, 64, 0, 420, 150,
                ][i],
                week: [180, 0, 95, 0, 40, 0, 0, 0, 0, 0, 0, 30, 0, 0, 0, 0][i],
                last: (NOW
                    - [
                        3_000,
                        90_000,
                        200_000,
                        0,
                        7_200,
                        900_000,
                        2_600_000,
                        86_400 * 9,
                        400_000,
                        0,
                        1_300_000,
                        50_000,
                        3_000_000,
                        0,
                        600_000,
                        150_000,
                    ][i])
                    * u64::from(i32 != 3 && i32 != 9 && i32 != 13),
                fav: matches!(i, 0 | 4 | 6 | 11),
                hidden: matches!(i, 13),
                executable: None,
            }
        })
        .collect()
}
/// A big made-up library (`n` games, generated covers) for memory and scrolling checks.
pub fn many(n: usize) -> Vec<Title> {
    (0..n)
        .map(|i| Title {
            key: format!("steam:{}", 800_000 + i),
            name: format!("{} {}", NAMES[i % NAMES.len()], i / NAMES.len() + 1),
            location: format!("fixture://{i}"),
            cover: Some(format!("fixture:{i}")),
            minutes: (i as u32 * 37) % 900,
            last: NOW - i as u64 * 3_600,
            ..Title::default()
        })
        .collect()
}
/// Covers at `scale`; one game is left without art to show the placeholder.
pub fn covers(titles: &[Title], scale: f32) -> HashMap<String, Bitmap> {
    let (w, h) = ((144. * scale).round() as u32, (216. * scale).round() as u32);
    titles
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 9)
        .map(|(i, t)| (t.key.clone(), art::cover(i, w, h, 12. * scale)))
        .collect()
}
/// ModePicker's choices as `glass_sys::panel_data::plans` reads them (V1 `PowerModes`): Silent,
/// Gaming (G-Helper's Balanced slot) and Turbo, plus G-Helper's Work and Max Battery slots when
/// they are set up. Fixtures show all five, the widest case.
pub fn plans() -> Vec<(u8, String)> {
    [
        (2, "Silent"),
        (0, "Gaming"),
        (1, "Turbo"),
        (3, "Work"),
        (4, "Max Battery"),
    ]
    .map(|(i, n)| (i, n.to_owned()))
    .to_vec()
}
pub fn scene(wall: &Bitmap, node: Node, pad: u32) -> Result<Node> {
    let (w, h) = node.size();
    let back = Node::leaf(
        w + 2 * pad,
        h + 2 * pad,
        Paint::Image {
            width: wall.width,
            height: wall.height,
            bgra: wall.bgra.clone(),
        },
    )?;
    Ok(Node::leaf(w + 2 * pad, h + 2 * pad, Paint::Empty)?
        .transparent()
        .with_children(vec![(0, 0, back), (pad, pad, node)])?)
}
/// Everything the owner asked to see, on a bright and a dark wallpaper, at 100 % and 200 %.
pub fn render(dir: &Path) -> Result<Vec<String>> {
    std::fs::create_dir_all(dir)?;
    let ui = Ui::new_proof()?;
    let all = sorted(titles(), Sort::Recent);
    let mut saved = vec![];
    for percent in [100u32, 200] {
        let scale = percent as f32 / 100.;
        let covers = covers(&all, scale);
        let hero = crate::covers::banner("fixture:3", scale);
        let options: Vec<Bitmap> = (0..6)
            .map(|i| {
                art::cover(
                    i + 3,
                    (96. * scale) as u32,
                    (144. * scale) as u32,
                    12. * scale,
                )
            })
            .collect();
        let (bw, bh) = ui::BANNER_TILE;
        let banners: Vec<Bitmap> = (0..8)
            .map(|i| {
                art::cover(
                    i + 3,
                    (bw as f32 * scale) as u32,
                    (bh as f32 * scale) as u32,
                    12. * scale,
                )
            })
            .collect();
        for bright in [true, false] {
            let wall = art::wallpaper(
                bright,
                ((ui::W + 96) as f32 * scale) as u32,
                ((ui::H + 96) as f32 * scale) as u32,
            );
            let t = Theme::new(art::tone(&wall), 0, false);
            let visible = shown(&all, Filter::All, false);
            let counts = [
                visible.len(),
                all.iter().filter(|g| g.fav).count(),
                all.iter().filter(|g| g.hidden).count(),
            ];
            let cover = |g: &Title| covers.get(&g.key);
            let grid = Grid {
                compact: false,
                pinned: "",
                titles: &visible,
                counts,
                sort: Sort::Recent,
                filter: Filter::All,
                now: NOW,
                cover: &cover,
                loading: &|_| false,
                looking: false,
                play: &|i| i == 2,
                rows: 0..usize::MAX,
                recent: &crate::model::recent(&all),
                banner: hero.as_ref(),
                problem: "",
                getting: None,
                query: "",
                flying: None,
            };
            let first = visible
                .iter()
                .find(|g| g.name == "Synth Quest")
                .copied()
                .ok_or("fixture")?;
            let plans = plans();
            let profile = [
                Side {
                    mode: Some(1),
                    gpu: Some(1),
                    hz: 120,
                    cap: Some(90),
                    lid: 7,
                },
                Side::default(),
            ];
            let sheets: Vec<(&str, Option<ui::Built>)> = vec![
                ("grid", None),
                ("grid-scrolled", None),
                (
                    "cover-chooser",
                    Some(ui::covers(
                        &ui,
                        &t,
                        &first.name,
                        &options,
                        1,
                        false,
                        ("", ""),
                        "",
                    )?),
                ),
                (
                    "banner-chooser",
                    Some(ui::covers(
                        &ui,
                        &t,
                        &first.name,
                        &banners,
                        1,
                        true,
                        ("", ""),
                        "",
                    )?),
                ),
                (
                    "banner-chooser-empty",
                    Some(ui::covers(
                        &ui,
                        &t,
                        &first.name,
                        &[],
                        0,
                        true,
                        (
                            "No SteamGridDB key is set.",
                            "Add one in Games settings, or choose a file.",
                        ),
                        "",
                    )?),
                ),
                (
                    "add-game",
                    Some(ui::add_game(
                        &ui,
                        &t,
                        &ui::AddView {
                            fields: ["Paper Comets", r"D:\Games\Paper Comets\PaperComets.exe", ""],
                            focus: Some(2),
                            cover: options.get(2),
                            chosen: None,
                            editing: false,
                            error: "",
                        },
                    )?),
                ),
                (
                    "settings",
                    Some(ui::settings(
                        &ui,
                        &t,
                        &ui::SettingsView {
                            sort: Sort::Recent,
                            show_hidden: false,
                            learn: true,
                            folders: &[
                                r"D:\Games".into(),
                                r"D:\Emulators".into(),
                                r"E:\Indie builds".into(),
                                r"F:\Game jams".into(),
                            ],
                            key: Key::Saved,
                            ignored: 2,
                            status: "",
                        },
                    )?),
                ),
                (
                    "game-sheet",
                    Some(ui::game(
                        &ui,
                        &t,
                        &ui::GameView {
                            pinned: false,
                            title: first,
                            cover: covers.get(&first.key),
                            args: "-novid -high",
                            focus: false,
                            takes_options: true,
                            when: &[
                                format!("Plugged in: {}", profile[0].words(&plans)),
                                format!("On battery: {}", profile[1].words(&plans)),
                            ],
                            change: true,
                            getting: false,
                            now: NOW,
                            flown: false,
                            moments: None,
                        },
                    )?),
                ),
                (
                    "game-profile",
                    Some(ui::profile(
                        &ui,
                        &t,
                        &ui::ProfileView {
                            name: &first.name,
                            profile: &profile,
                            on: 0,
                            plans: &plans,
                            rates: &[60, 120],
                            note: ui::cap_note(&profile[0], true, false),
                        },
                    )?),
                ),
            ];
            let tone = if bright { "bright" } else { "dark" };
            for (name, sheet) in sheets {
                let (tree, _) = ui::window(&ui, &t, &grid, sheet)?;
                // The scrolled grid shows the soft top edge too.
                let scrolled = if name == "grid-scrolled" { 140. } else { 0. };
                saved.push(save(
                    &ui,
                    &wall,
                    tree,
                    48,
                    dir,
                    &format!("{name}-{tone}-{percent}"),
                    percent,
                    scrolled,
                )?);
            }
            let found: Vec<&Title> = visible.iter().copied().take(3).collect();
            for (name, query, titles) in [
                ("search", "a few letters", &found[..]),
                (
                    "search-empty",
                    "a long search shows the letters typed last",
                    &[],
                ),
            ] {
                let grid = Grid {
                    titles,
                    query,
                    rows: 0..usize::MAX,
                    banner: None,
                    flying: None,
                    ..grid
                };
                saved.push(save(
                    &ui,
                    &wall,
                    ui::window(&ui, &t, &grid, None)?.0,
                    48,
                    dir,
                    &format!("{name}-{tone}-{percent}"),
                    percent,
                    0.,
                )?);
            }
            let small = art::wallpaper(bright, (456. * scale) as u32, (232. * scale) as u32);
            let (prompt, _) = ui::learn_prompt(&ui, &t, "Neon Drift", 42)?;
            saved.push(save(
                &ui,
                &small,
                prompt,
                48,
                dir,
                &format!("learn-prompt-{tone}-{percent}"),
                percent,
                0.,
            )?);
        }
    }
    Ok(saved)
}
/// Real liquid glass without showing a window: a hidden host whose backdrop is only the
/// synthetic wallpaper in the same tree, captured from its own visual (as `glass --comparison`).
/// Falls back to a flat D2D render (tint without blur) if capture is unavailable.
#[allow(clippy::too_many_arguments)]
fn save(
    ui: &Ui,
    wall: &Bitmap,
    tree: Node,
    pad: u32,
    dir: &Path,
    name: &str,
    percent: u32,
    scrolled: f32,
) -> Result<String> {
    use glass_ui::{Input, Kind, diagnostics as dx};
    use std::time::{Duration, Instant};
    if let Some(e) = check(&tree, "") {
        return Err(format!("{name}: {e}").into());
    }
    let scene = scene(wall, tree, pad)?;
    let path = dir.join(format!("{name}.png"));
    let at = |step: &'static str| move |e: windows_core::Error| format!("{name} {step}: {e}");
    let host = ui
        .host(Kind::Bar, &scene, percent, false)
        .map_err(at("host"))?;
    // Only the grid scrolls; the learn prompt has no viewport.
    let _fade = glass_ui::fade::Fade::attach(&host, ui::VIEW, ui::ROWS, 32.).ok();
    // The settings sheet's folder list clips, scrolls and fades as in the window.
    let _folders = glass_ui::Scroll::attach(&host, ui::FOLDER_VIEW, ui::FOLDER_ROWS).ok();
    let _melt =
        glass_ui::fade::Fade::attach(&host, ui::FOLDER_VIEW, ui::FOLDER_ROWS, ui::FOLDER_FADE).ok();
    if scrolled > 0. {
        let y = -scrolled * host.scale();
        host.layer(ui::ROWS)?
            .SetOffset(windows_numerics::Vector3 { X: 0., Y: y, Z: 0. })?;
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(60) {
        Input::pump(&mut [])?;
        Input::wait(&host, Duration::from_millis(5))?;
    }
    let mut observer = dx::Observer::proof(&host).map_err(at("observer"))?;
    for _ in 0..200 {
        Input::pump(&mut [])?;
        Input::wait(&host, Duration::from_millis(12))?;
        if observer.save_fixture(&path).map_err(at("frame"))? {
            return Ok(format!("{name}.png"));
        }
    }
    let (w, _) = scene.size();
    let px = ui.offscreen(&scene, percent)?;
    let pw = (w as f32 * percent as f32 / 100.).round() as u32;
    let ph = (px.len() / 4) as u32 / pw.max(1);
    dx::png(&path, pw, ph, px)?;
    Ok(format!("{name}.png (flat)"))
}

/// Made-up captures for a game's page: no file behind them.
pub fn moments(now: u64, scale: f32) -> Vec<crate::moments::Moment> {
    let [w, h] = ui::MOMENT_SIZE.map(|v| (v as f32 * scale).round() as u32);
    (0..crate::moments::MOST)
        .map(|i| crate::moments::Moment {
            path: Default::default(),
            at: now - 90_000 * i as u64,
            clip: i % 3 == 1,
            thumb: art::cover(i, w, h, 8. * scale),
        })
        .collect()
}
/// Every text node fits untrimmed on one line and every child fits its parent; the
/// scrolling viewport is the one parent allowed to be shorter than its content.
pub fn check(n: &Node, path: &str) -> Option<String> {
    if n.children().is_empty() {
        return glass_ui::diagnostics::validate(n)
            .err()
            .map(|_| format!("{path} text {:?} at {:?}", n.size(), n.origin()));
    }
    let viewport = n.children().len() == 1 && n.children()[0].size().1 > n.size().1;
    for (i, c) in n.children().iter().enumerate() {
        let ((x, y), (w, h)) = (c.origin(), c.size());
        if !viewport && (x + w > n.size().0 || y + h > n.size().1) {
            return Some(format!("{path}/{i} overflows"));
        }
        if let Some(e) = check(c, &format!("{path}/{i}")) {
            return Some(e);
        }
    }
    None
}

/// The shared proof stripes, as a cover-sized bitmap.
fn stripes(bright: bool, width: u32, height: u32) -> Bitmap {
    Bitmap {
        width,
        height,
        bgra: glass_ui::diagnostics::stripes(bright, width, height).into(),
    }
}
/// The glass level sheet: Dock, Apps, Games and a bar pill at levels 0, 50 and 100 and as
/// today (no level: the old fixed legibility floor) on bright and dark stripes; one Dock taken
/// from 0 to 100 live on the same window; the process's GPU memory per level (`gpu.txt`).
pub fn glass_levels(dir: &Path) -> Result<Vec<String>> {
    use glass_sys::tint::{self, Surface};
    use glass_ui::{Input, Kind, Material, diagnostics as dx};
    std::fs::create_dir_all(dir)?;
    let ui = Ui::new_proof()?;
    let all = sorted(titles(), Sort::Recent);
    let covers = covers(&all, 1.);
    let hero = crate::covers::banner("fixture:3", 1.);
    let visible = shown(&all, Filter::All, false);
    let recent = crate::model::recent(&all);
    let cover = |g: &Title| covers.get(&g.key);
    let block = |w: u32, h: u32, argb: u32, r: f32| {
        Node::leaf(
            w,
            h,
            Paint::Rect {
                argb,
                radius: r,
                border: None,
            },
        )
    };
    const ICONS: [u32; 8] = [
        0xff2a7de1, 0xff34c759, 0xffff9f0a, 0xffff375f, 0xff5e5ce6, 0xff30b0c7, 0xffffd60a,
        0xff8e8e93,
    ];
    let tree = |surface: Surface, t: &Theme| -> Result<Node> {
        Ok(match surface {
            // dock/src/draw.rs `frame`: the plate, eight icons.
            Surface::Dock => {
                let icons = (0..8)
                    .map(|i| Ok((18 + i * 64, 13, block(52, 52, ICONS[i as usize], 12.)?)))
                    .collect::<Result<Vec<_>>>()?;
                Node::leaf(
                    524,
                    78,
                    Paint::Rect {
                        argb: glass_core::glass_fill(0, t.tone, false),
                        radius: 22.,
                        border: Some(0x75ffffff),
                    },
                )?
                .keyed(900)
                .material(Material::default())
                .with_children(icons)?
            }
            // glass/src/apps.rs `view`: the plate (t.tint, squircle, readable), tiles.
            Surface::Apps => {
                let tiles = (0..18)
                    .map(|i| {
                        let (x, y) = (60 + (i % 6) * 104, 60 + (i / 6) * 120);
                        Ok((x, y, block(72, 72, ICONS[(i % 8) as usize], 16.)?))
                    })
                    .collect::<Result<Vec<_>>>()?;
                block(720, 440, t.tint(), 32.)?
                    .keyed(901)
                    .material(Material {
                        wash: t.wash,
                        frosted: t.frosted,
                        squircle: true,
                        active: true,
                    })
                    .with_children(tiles)?
            }
            Surface::Games => {
                let grid = Grid {
                    compact: false,
                    pinned: "",
                    titles: &visible,
                    counts: [visible.len(), 4, 1],
                    sort: Sort::Recent,
                    filter: Filter::All,
                    now: NOW,
                    cover: &cover,
                    loading: &|_| false,
                    looking: false,
                    play: &|_| false,
                    rows: 0..usize::MAX,
                    recent: &recent,
                    banner: hero.as_ref(),
                    problem: "",
                    getting: None,
                    query: "",
                    flying: None,
                };
                ui::window(&ui, t, &grid, None)?.0
            }
            // bar/src/draw.rs `capsule`: a plain bubble (no readable floor) with its text.
            Surface::Bar | Surface::Menus => {
                let ink = if t.light { 0xff16181e } else { 0xffffffff };
                let label = ui.label("Sun 20 Dec  9:41", 13., 600, 200, false, ink)?;
                let (lw, lh) = label.size();
                Node::leaf(
                    lw + 28,
                    30,
                    Paint::Rect {
                        argb: glass_core::glass_fill(0, t.tone, false),
                        radius: 15.,
                        border: None,
                    },
                )?
                .keyed(902)
                .material(Material::default())
                .with_children(vec![(14, (30 - lh) / 2, label)])?
            }
        })
    };
    let surfaces = [Surface::Dock, Surface::Apps, Surface::Games, Surface::Bar];
    let mut saved = vec![];
    for bright in [true, false] {
        let wall = stripes(bright, ui::W + 96, ui::H + 96);
        let t = Theme::new(art::tone(&wall), 0, false);
        let tone = if bright { "light" } else { "dark" };
        for level in [None, Some(0u8), Some(50), Some(100)] {
            tint::force_liquid(Some(100 - level.unwrap_or(0)));
            for surface in surfaces {
                tint::draw_as(level.map(|_| surface));
                let name = format!(
                    "{surface:?}-{tone}-{}",
                    level.map_or("today".into(), |l| l.to_string())
                )
                .to_lowercase();
                saved.push(save(
                    &ui,
                    &wall,
                    tree(surface, &t)?,
                    48,
                    dir,
                    &name,
                    100,
                    0.,
                )?);
            }
        }
    }
    // Live: one Dock window from 0 to 100 and back, the plate retuned in place.
    let wall = stripes(true, 620, 174);
    let t = Theme::new(art::tone(&wall), 0, false);
    tint::draw_as(Some(Surface::Dock));
    tint::force_liquid(Some(100));
    let mut host = ui.host(
        Kind::Bar,
        &scene(&wall, tree(Surface::Dock, &t)?, 48)?,
        100,
        false,
    )?;
    for (level, name) in [
        (0, "dock-live-0"),
        (100, "dock-live-0-to-100"),
        (50, "dock-live-100-to-50"),
    ] {
        tint::force_liquid(Some(100 - level));
        host.set_tree(scene(&wall, tree(Surface::Dock, &t)?, 48)?)?;
        let path = dir.join(format!("{name}.png"));
        let end = std::time::Instant::now() + std::time::Duration::from_millis(400);
        while std::time::Instant::now() < end {
            Input::pump(&mut [])?;
            Input::wait(&host, std::time::Duration::from_millis(10))?;
        }
        let mut observer = dx::Observer::proof(&host)?;
        for _ in 0..200 {
            Input::pump(&mut [])?;
            Input::wait(&host, std::time::Duration::from_millis(12))?;
            if observer.save_fixture(&path)? {
                saved.push(format!("{name}.png"));
                break;
            }
        }
    }
    let adapter = host.adapter()?;
    drop(host);
    // GPU memory of this process with eight Dock plates open, per level (no level = today).
    let mut gpu = String::new();
    // The first round warms the shared caches; it is not reported.
    for (round, level) in [Some(0u8), None, Some(0), Some(100), Some(0), None]
        .into_iter()
        .enumerate()
    {
        tint::draw_as(level.map(|_| Surface::Dock));
        tint::force_liquid(Some(100 - level.unwrap_or(0)));
        let before = glass_sys::gpu_bytes(&adapter)?.0;
        let dock = scene(&wall, tree(Surface::Dock, &t)?, 48)?;
        let hosts = (0..8)
            .map(|_| ui.host(Kind::Bar, &dock, 100, false))
            .collect::<windows_core::Result<Vec<_>>>()?;
        let end = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while std::time::Instant::now() < end {
            Input::pump(&mut [])?;
            Input::wait(&hosts[0], std::time::Duration::from_millis(10))?;
        }
        let open = glass_sys::gpu_bytes(&adapter)?.0;
        drop(hosts);
        if round == 0 {
            continue;
        }
        gpu += &format!(
            "level {:>5}: +{} KB local GPU for 8 Dock plates\n",
            level.map_or("today".into(), |l| l.to_string()),
            open.saturating_sub(before) / 1024
        );
    }
    tint::draw_as(None);
    tint::force_liquid(None);
    std::fs::write(dir.join("gpu.txt"), &gpu)?;
    saved.push(gpu);
    Ok(saved)
}
#[test]
#[ignore = "hidden renders: set GLASS_LEVEL_PICTURES to a folder, run with --ignored"]
fn glass_level_pictures() {
    let dir = std::env::var_os("GLASS_LEVEL_PICTURES")
        .map_or_else(|| std::env::temp_dir().join("glass-levels"), Into::into);
    for name in glass_levels(&dir).expect("glass level pictures") {
        println!("{name}");
    }
}
#[test]
#[ignore = "hidden renders: GLASS_LENS_PICTURES=<folder>"]
fn lens_pictures() -> Result<()> {
    use glass_sys::tint;
    let ui = Ui::new_proof()?;
    let all = sorted(titles(), Sort::Recent);
    let covers = covers(&all, 2.);
    let hero = crate::covers::banner("fixture:3", 2.);
    let visible = shown(&all, Filter::All, false);
    let recent = crate::model::recent(&all);
    let cover = |g: &Title| covers.get(&g.key);
    let saved = glass_ui::diagnostics::lens_pictures(&ui, "games", |bright| {
        tint::draw_as(Some(tint::Surface::Games));
        let t = Theme::new(art::tone(&stripes(bright, ui::W, ui::H)), 0, false);
        let grid = Grid {
            compact: false,
            pinned: "",
            titles: &visible,
            counts: [visible.len(), 4, 1],
            sort: Sort::Recent,
            filter: Filter::All,
            now: NOW,
            cover: &cover,
            loading: &|_| false,
            looking: false,
            play: &|_| false,
            rows: 0..usize::MAX,
            recent: &recent,
            banner: hero.as_ref(),
            problem: "",
            getting: None,
            query: "",
            flying: None,
        };
        Ok::<_, Box<dyn std::error::Error>>(ui::window(&ui, &t, &grid, None)?.0)
    })?;
    tint::draw_as(None);
    saved.iter().for_each(|name| println!("{name}"));
    Ok(())
}
