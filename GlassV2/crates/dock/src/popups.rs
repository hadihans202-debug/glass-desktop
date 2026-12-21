use super::*;
use glass_core::dock::Fixed;
use glass_sys::desktop::{
    Thumbnail,
    dock::{AppWindow, shell},
};
use glass_ui::{Appear, Curve, Done, Material, MenuFocus, Paint};
use std::time::Instant;
const HOVER: Duration = Duration::from_millis(450);
const HOLD: Duration = Duration::from_millis(400);
const PAGE: usize = 12;
const IDLE: Duration = Duration::from_secs(86400);
const PLATE_RADIUS: f32 = 19.;
fn plate(w: u32, h: u32) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: 0xda25282c,
            radius: PLATE_RADIUS,
            border: Some(0x46ffffff),
        },
    )?
    .continuous(true)
    .keyed(1)
    .material(Material {
        wash: 0xa4222328,
        squircle: true,
        active: true,
        frosted: true,
    }))
}
fn fan_anchor(mut target: [i32; 4], edge: Edge, fan: bool) -> [i32; 4] {
    if fan && edge == Edge::Bottom {
        target[0] -= (121 * preview::display().percent / 100) as i32;
    }
    target
}
fn popup_origin([w, h]: [i32; 2], target: [i32; 4], edge: Edge) -> [i32; 2] {
    let d = preview::display();
    let [x, y, a, b] = target;
    let (x, y) = match edge {
        Edge::Bottom => (x + (a - w) / 2, y - h - 24),
        Edge::Left => (x + a + 24, y + (b - h) / 2),
        Edge::Right => (x - w - 24, y + (b - h) / 2),
    };
    let gap = if preview::in_shell() { 8 } else { 120 };
    let bottom = preview::screen_height() as i32 - (gap * d.percent / 100) as i32;
    [
        x.clamp(0, (d.pixels - w).max(0)),
        y.clamp(0, (bottom - h).max(0)),
    ]
}
fn place(host: &mut Host, target: [i32; 4], edge: Edge) -> Result<()> {
    host.place(popup_origin(host.window_extent()?, target, edge), 0., 0)?;
    Ok(())
}
/// A popover opens from the dock: rises a few DIP toward its anchor while it scales up.
fn opening(edge: Edge, scale: f32, ms: f32) -> Appear {
    let d = 8.;
    Appear {
        ms,
        delay: 0.,
        offset: match edge {
            Edge::Bottom => [0., d],
            Edge::Left => [-d, 0.],
            Edge::Right => [d, 0.],
        },
        scale,
        curve: Curve::Out,
    }
}
/// A stack card's root layer; the empty "No items" card is just its plate.
fn root(host: &Host) -> usize {
    if host.layer(2).is_ok() { 2 } else { 1 }
}
/// Move a dock target outward (above a bottom dock) by `px` physical pixels.
fn outward(mut target: [i32; 4], edge: Edge, px: i32) -> [i32; 4] {
    match edge {
        Edge::Bottom => target[1] -= px,
        Edge::Left => target[0] += px,
        Edge::Right => target[0] -= px,
    }
    target
}
// The regions already include the outward lift and shifted slot centres.
// Keep the tip 8 DIP above the artwork (9 DIP inside each region).
fn tip_target(area: [u32; 4], origin: [i32; 2], scale: f32, edge: Edge) -> [i32; 4] {
    let [x, y, w, h] = area.map(|v| (v as f32 * scale).round() as i32);
    outward(
        [origin[0] + x, origin[1] + y, w, h],
        edge,
        -24 - scale.round() as i32,
    )
}
#[test]
fn tip_tracks_shifted_edges_at_double_scale() {
    let bottom = tip_target([30, 46, 76, 80], [100, 200], 2., Edge::Bottom);
    assert_eq!(bottom[0] + bottom[2] / 2, 236);
    assert_eq!(bottom[1] - 24, 294);
    let left = tip_target([0, 30, 80, 76], [100, 200], 2., Edge::Left);
    assert_eq!(left[0] + left[2] + 24, 258);
    let right = tip_target([46, 30, 80, 76], [100, 200], 2., Edge::Right);
    assert_eq!(right[0] - 24, 194);
}
const TIP_WIDTH: u32 = 304;
// One transparent strip, with a bounded page of pre-rasterized labels.
// The visible layer's offset and visibility are the only changes on a sweep.
const TIP_PAGE: usize = 20;
struct TipStrip {
    edge: Edge,
    span: u32,
    names: Vec<String>,
    active: Option<usize>,
}
impl TipStrip {
    fn build<'s>(
        ui: &Ui,
        edge: Edge,
        span: u32,
        names: impl Iterator<Item = &'s str>,
    ) -> Result<(Self, Node)> {
        let mut children = Vec::new();
        let mut labels = Vec::new();
        let mut height = 0;
        for (i, name) in names.take(TIP_PAGE).enumerate() {
            let label = ui.label(name, 13., 500, 280, false, 0xffffffff)?;
            let (w, h) = label.size();
            height = height.max(h + 12);
            let pill = Node::leaf(
                w + 24,
                h + 12,
                Paint::Rect {
                    argb: 0xe02a2c31,
                    radius: (h + 12) as f32 / 2.,
                    border: Some(0x46ffffff),
                },
            )?
            .continuous(true)
            .keyed(2 + i)
            .material(Material {
                wash: 0xa4222328,
                squircle: true,
                active: true,
                frosted: true,
            })
            .with_children(vec![(12, 6, label.keyed(2 + TIP_PAGE + i))])?;
            children.push((0, 0, pill));
            labels.push(name.to_owned());
        }
        let (w, h) = if edge == Edge::Bottom {
            (span, height)
        } else {
            (TIP_WIDTH, span)
        };
        let tree = Node::leaf(w, h, Paint::Empty)?
            .transparent()
            .keyed(1)
            .with_children(children)?;
        Ok((
            Self {
                edge,
                span,
                names: labels,
                active: None,
            },
            tree,
        ))
    }
    fn page(ui: &Ui, s: &Scene, edge: Edge, span: u32, index: usize) -> Result<(Self, Node)> {
        let start = index
            .saturating_sub(TIP_PAGE / 2)
            .min(s.slots.len().saturating_sub(TIP_PAGE));
        Self::build(
            ui,
            edge,
            span,
            s.slots[start..].iter().map(|a| a.name.as_str()),
        )
    }
    fn lookup(&self, edge: Edge, span: u32, name: &str) -> Option<usize> {
        if self.edge != edge || self.span != span {
            return None;
        }
        self.names.iter().position(|n| n == name)
    }
    fn select(&mut self, host: &Host, index: usize, center: u32) -> Result<()> {
        let layer = host.layer(2 + index)?;
        let size = layer.Size()?;
        let scale = host.scale();
        let w = (size.X / scale).round() as u32;
        let h = (size.Y / scale).round() as u32;
        let align = |extent| {
            center
                .saturating_sub(extent / 2)
                .min(self.span.saturating_sub(extent))
        };
        let (x, y) = match self.edge {
            Edge::Bottom => (align(w), 0),
            Edge::Left => (0, align(h)),
            Edge::Right => (TIP_WIDTH.saturating_sub(w), align(h)),
        };
        let mut p = layer.Offset()?;
        p.X = (x as f32 * scale).round();
        p.Y = (y as f32 * scale).round();
        layer.SetOffset(p)?;
        if let Some(old) = self.active {
            if old != index {
                host.layer(2 + old)?.SetIsVisible(false)?;
            }
        } else {
            for other in 0..self.names.len() {
                if other != index {
                    host.layer(2 + other)?.SetIsVisible(false)?;
                }
            }
        }
        layer.SetIsVisible(true)?;
        self.active = Some(index);
        self.pivot(host)
    }
    // Opening and closing still scale about the visible pill, never the strip.
    fn pivot(&self, host: &Host) -> Result<()> {
        if let Some(index) = self.active {
            let layer = host.layer(2 + index)?;
            let mut p = layer.Offset()?;
            let size = layer.Size()?;
            p.X += size.X / 2.;
            p.Y += size.Y / 2.;
            host.layer(1)?.SetCenterPoint(p)?;
        }
        Ok(())
    }
}

fn tip_span(edge: Edge, scale: f32) -> u32 {
    let pixels = if edge == Edge::Bottom {
        preview::display().pixels
    } else {
        preview::screen_height() as i32
    };
    ((pixels as f32 / scale).floor() as u32).clamp(TIP_WIDTH, 8192)
}
#[test]
fn swapping_names_keeps_one_tooltip_surface() -> Result<()> {
    let ui = Ui::new_proof()?;
    use glass_core::dock::Fixed::*;
    let names = [Apps, Mission, Games, Downloads, Control, Trash].map(|k| title(&Key::Fixed(k)));
    let (mut strip, card) =
        TipStrip::build(&ui, Edge::Bottom, 1440, names.iter().map(String::as_str))?;
    let mut host = ui.host(Kind::Overlay, &card, 200, false)?;
    let extent = host.window_extent()?;
    strip.select(&host, 0, 720)?;
    let counts = ui.counters();
    let mut times = Vec::with_capacity(100);
    for i in 1..=100 {
        let expected = i % names.len();
        let at = Instant::now();
        let j = strip
            .lookup(Edge::Bottom, 1440, &names[expected])
            .ok_or("missing tip")?;
        strip.select(&host, j, (i as u32 * 103) % 1440)?;
        times.push(at.elapsed());
        assert_eq!(host.window_extent()?, extent);
        assert_eq!(ui.counters(), counts, "tooltip crossing rerasterized");
        for k in 0..names.len() {
            assert_eq!(host.layer(2 + k)?.IsVisible()?, k == expected);
        }
        let layer = host.layer(2 + j)?;
        let x = layer.Offset()?.X;
        assert!(x >= 0. && x + layer.Size()?.X <= 2880.);
    }
    times.sort_unstable();
    println!(
        "hidden tooltip 100 swaps us p50={} p95={} p99={} max={} late={}",
        times[49].as_micros(),
        times[94].as_micros(),
        times[98].as_micros(),
        times[99].as_micros(),
        times.iter().filter(|t| t.as_micros() > 8370).count()
    );
    assert!(strip.lookup(Edge::Left, 1440, &names[0]).is_none());
    assert!(strip.lookup(Edge::Bottom, 1400, &names[0]).is_none());
    assert!(strip.lookup(Edge::Bottom, 1440, "Renamed").is_none());

    if let Some(dir) = std::env::var_os("GLASS_TIP_PROOF") {
        let mut observer = glass_ui::diagnostics::Observer::proof(&host)?;
        let path = std::path::PathBuf::from(dir).join("tip-200.png");
        let mut saved = false;
        for _ in 0..60 {
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            if observer.save_fixture(&path)? {
                saved = true;
                break;
            }
        }
        assert!(saved);
    }
    // Side docks use the screen height. The pill hugs the dock and stays
    // inside both ends of the screen even for the last slot on a long dock.
    for edge in [Edge::Left, Edge::Right] {
        let (mut side, tree) = TipStrip::build(
            &ui,
            edge,
            900,
            names.iter().map(String::as_str).cycle().take(TIP_PAGE + 1),
        )?;
        assert_eq!(side.names.len(), TIP_PAGE);
        let h = ui.host(Kind::Overlay, &tree, 200, false)?;
        for (index, center) in [(0, 0), (TIP_PAGE - 1, 900)] {
            side.select(&h, index, center)?;
            let layer = h.layer(2 + index)?;
            let p = layer.Offset()?;
            let size = layer.Size()?;
            assert_eq!(
                p.X,
                if edge == Edge::Right {
                    608. - size.X
                } else {
                    0.
                }
            );
            assert_eq!(p.Y, if center == 0 { 0. } else { 1800. - size.Y });
        }
    }
    // A normal exit can be interrupted; an instant exit parks immediately.
    // In both cases the same hidden overlay remains available for the next hover.
    let window = host.hwnd();
    let mut pop = Popups {
        strip: Some(strip),
        ..Default::default()
    };
    let mut motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    for instant in [false, true] {
        motion.instant = instant;
        pop.tip = Some((42, host));
        pop.close_tip(motion);
        let (saved, done) = pop.spare_tip.take().ok_or("lost tooltip")?;
        assert_eq!(saved.hwnd(), window);
        assert_eq!(done.is_none(), instant);
        host = saved;
    }
    Ok(())
}
const PREVIOUS: usize = 2;
const NEXT: usize = 3;
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct PreviewPage {
    index: usize,
    pages: usize,
}
impl PreviewPage {
    fn window(total: usize, limit: usize, index: usize) -> (Self, usize) {
        let pages = total.div_ceil(limit);
        let index = index.min(pages.saturating_sub(1));
        // Overlap the last page to keep the strip and buttons under the pointer.
        let offset = (index * limit).min(total.saturating_sub(limit));
        (Self { index, pages }, offset)
    }
    fn step(self, forward: bool) -> usize {
        if forward {
            (self.index + 1).min(self.pages.saturating_sub(1))
        } else {
            self.index.saturating_sub(1)
        }
    }
}
struct Preview<'a> {
    page: PreviewPage,
    handles: mpsc::Receiver<Vec<Thumbnail>>,
    thumbs: Vec<Thumbnail>,
    host: Host<'a>,
    sources: Vec<AppWindow>,
    input: Input,
    keys: Vec<usize>,
    hot: Option<usize>,
    leave: Option<Instant>,
    opened: Instant,
    fading: bool,
    scales: [f32; 5],
    last: Option<Instant>,
}
/// How long the plate's open/close fade runs, so the DWM thumbnails can follow it.
fn fade_ms(ms: f32, motion: Motion) -> f32 {
    if motion.instant {
        0.
    } else if motion.fade {
        150.
    } else {
        ms / motion.speed
    }
}
/// DWM thumbnails can't join a compositor fade: step their opacity once per frame.
fn fade(thumbs: &[Thumbnail], visible: f32) {
    for t in thumbs {
        let _ = t.set_opacity((visible.clamp(0., 1.) * 255.).round() as u8);
    }
}
const TILE: usize = 10;
const CLOSE: usize = 20;
const CROSS_REST: u32 = 0x24ffffff;
const CROSS_HOT: u32 = 0xffce3045;
const BRIDGE: Duration = Duration::from_millis(320);

fn preview_action(key: usize, count: usize) -> Option<(usize, glass_sys::desktop::dock::Command)> {
    use glass_sys::desktop::dock::Command;
    let (i, command) = if key >= CLOSE {
        (key - CLOSE, Command::Close)
    } else {
        (key.checked_sub(TILE)?, Command::Restore)
    };
    (i < count).then_some((i, command))
}

#[test]
fn all_windows_reachable_and_close_tracks_the_displayed_page() {
    for limit in 1..=5 {
        for total in 1..=23 {
            let mut reached = vec![false; total];
            let mut index = 0;
            loop {
                let (page, offset) = PreviewPage::window(total, limit, index);
                reached[offset..(offset + limit).min(total)].fill(true);
                if page.step(true) == index {
                    break;
                }
                index = page.step(true);
            }
            assert!(reached.into_iter().all(|item| item));
        }
    }
    let mut windows = [1, 2, 3, 4, 5, 6];
    let (page, start) = PreviewPage::window(6, 5, 1);
    let snapshot = windows[start..].to_vec();
    windows.reverse();
    let (index, _) = preview_action(CLOSE + 4, snapshot.len()).expect("close");
    assert_eq!(snapshot[index], 6);
    assert_ne!(windows[start + index], snapshot[index]);
    assert_eq!(page.step(false), 0);
    assert_eq!(PreviewPage::window(5, 5, page.index).1, 0);
}
#[test]
fn preview_actions_target_exact_sibling_and_ignore_padding() {
    use glass_sys::desktop::dock::Command;
    for n in 1..=5 {
        for i in 0..n {
            assert!(preview_action(TILE + i, n) == Some((i, Command::Restore)));
            assert!(preview_action(CLOSE + i, n) == Some((i, Command::Close)));
        }
        assert!(preview_action(1, n).is_none());
        assert!(preview_action(CLOSE + n, n).is_none());
        assert!(preview_action(TILE + n, n).is_none());
    }
}

fn pictures<'a>(
    ui: &'a Ui,
    target: [i32; 4],
    edge: Edge,
    apps: Vec<AppWindow>,
    name: &str,
    motion: Motion,
    page: PreviewPage,
) -> Result<Preview<'a>> {
    let n = apps.len() as u32;
    // DWM pictures are a separate plane. Keep the buttons above their bounds.
    let mut parts = Vec::new();
    let mut keys = vec![1];
    for i in 0..apps.len() {
        let cross = ui.symbol('\u{e711}', 12., 0xffffffff)?;
        let (w, h) = cross.size();
        let close = Node::leaf(
            28,
            28,
            Paint::Rect {
                argb: CROSS_REST,
                radius: 14.,
                border: None,
            },
        )?
        .keyed(CLOSE + i)
        .accessible(
            &format!("Close {name} window {}", i + 1),
            glass_ui::Role::Button,
        )
        .with_children(vec![(
            (28u32.saturating_sub(w)) / 2,
            (28u32.saturating_sub(h)) / 2,
            cross,
        )])?;
        let label = ui.label(name, 13., 600, 151, false, 0xffffffff)?;
        let y = 28u32.saturating_sub(label.size().1) / 2;
        let tile = Node::leaf(192, 142, Paint::Empty)?
            .keyed(TILE + i)
            .accessible(name, glass_ui::Role::Button)
            .with_children(vec![(4, y, label), (164, 0, close)])?;
        parts.push((12 + 202 * i as u32, 8, tile));
        keys.extend([TILE + i, CLOSE + i]);
    }
    let width = 12 + 202 * n;
    let height = if page.pages > 1 {
        let mid = width / 2;
        let caption = ui.label(
            &format!("{} / {}", page.index + 1, page.pages),
            12.,
            500,
            100,
            false,
            0xffffffff,
        )?;
        parts.push((mid - caption.size().0 / 2, 159, caption));
        for (key, x, icon, name) in [
            (PREVIOUS, mid - 96, '\u{e76b}', "Previous windows"),
            (NEXT, mid + 60, '\u{e76c}', "Next windows"),
        ] {
            let enabled = page.step(key == NEXT) != page.index;
            let arrow = ui.symbol(icon, 12., if enabled { 0xffffffff } else { 0x55ffffff })?;
            let button = Node::leaf(
                36,
                28,
                Paint::Rect {
                    argb: CROSS_REST,
                    border: None,
                    radius: 14.,
                },
            )?
            .keyed(key)
            .accessible(name, glass_ui::Role::Button)
            .with_children(vec![(
                (36 - arrow.size().0) / 2,
                (28 - arrow.size().1) / 2,
                arrow,
            )])?;
            parts.push((x, 153, button));
            keys.push(key);
        }
        188
    } else {
        162
    };
    let tree = plate(width, height)?.with_children(parts)?;
    #[cfg(test)]
    for i in 0..apps.len() {
        let x = 12 + 202 * i as i32;
        assert_eq!(tree.hit(x + 178, 22, &keys), Some(CLOSE + i));
        assert_eq!(tree.hit(x + 90, 81, &keys), Some(TILE + i));
    }
    // Interactive but never steal activation from the foreground application.
    let mut host = ui.host(Kind::Bar, &tree, 0, false)?;
    place(&mut host, target, edge)?;
    host.clip_thumbnail_plate(PLATE_RADIUS)?;
    let owner = host.hwnd().0 as isize;
    let scale = host.scale();
    let (tx, rx) = mpsc::sync_channel(1);
    let sources = apps.clone();
    let wake = preview::wake();
    std::thread::spawn(move || {
        let live = apps
            .iter()
            .enumerate()
            .filter_map(|(index, app)| {
                shell::live(
                    owner,
                    app,
                    [12 + 202 * index as i32, 42, 192, 108]
                        .map(|p| (p as f32 * scale).round() as i32),
                )
                .ok()
                // Hidden until the plate's fade brings them in (no full-opacity flash).
                .inspect(|t| {
                    let _ = t.set_opacity(0);
                })
            })
            .collect();
        if tx.send(live).is_ok() {
            wake();
        }
    });
    host.transition(1, opening(edge, 0.94, 160.), false, motion)?;
    host.show_inactive()?;
    Ok(Preview {
        page,
        handles: rx,
        thumbs: vec![],
        host,
        sources,
        keys,
        input: Input::default(),
        hot: None,
        leave: None,
        opened: Instant::now(),
        fading: true,
        scales: [1.; 5],
        last: None,
    })
}
struct Entry {
    path: PathBuf,
    image: Option<Image>,
}
pub(super) fn active_download(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.extension().is_some_and(|ext| {
            ext.eq_ignore_ascii_case("part") || ext.eq_ignore_ascii_case("crdownload")
        }) && entry.metadata().is_ok_and(|m| {
            m.is_file()
                && m.modified()
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age < Duration::from_secs(30))
        })
    })
}
fn read(folder: Option<PathBuf>, date: bool) -> Vec<Entry> {
    let Some(dir) = folder.or_else(|| shell::downloads().ok()) else {
        return vec![];
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|e| {
            use std::os::windows::fs::MetadataExt;
            let m = e.metadata().ok()?;
            if m.file_attributes() & 6 != 0 {
                return None;
            }
            Some((
                if date { m.last_write_time() } else { 0 },
                e.file_name().to_string_lossy().to_lowercase(),
                e.path(),
            ))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    files
        .into_iter()
        .map(|(_, _, path)| Entry { path, image: None })
        .collect()
}

pub fn quick_look(ui: &Ui, path: &Path, image: Option<Image>) -> Result<Node> {
    card_at(
        ui,
        &[Entry {
            path: path.into(),
            image,
        }],
        Some(0),
        true,
        8000,
    )
}
fn card(ui: &Ui, files: &[Entry], selected: Option<usize>, look: bool) -> Result<Node> {
    card_at(ui, files, selected, look, 0)
}
fn card_at(
    ui: &Ui,
    files: &[Entry],
    selected: Option<usize>,
    look: bool,
    base: usize,
) -> Result<Node> {
    let mut parts = vec![];
    if files.is_empty() {
        parts.push((
            18,
            18,
            ui.label("No items", 14., 500, 240, false, 0xffffffff)?,
        ));
        return Ok(plate(280, 60)?.with_children(parts)?);
    }
    let fan = files.len() <= 4;
    let (w, h) = if look {
        (340, 328)
    } else if fan {
        (284, files.len() as u32 * 58)
    } else {
        (400, files.len().div_ceil(4) as u32 * 94 + 24)
    };
    for (i, file) in files.iter().enumerate() {
        let on = selected == Some(i);
        if look && !on {
            continue;
        }
        let j = i as u32;
        let (x, y, cw, ch) = if look {
            (20, 10, 300, 298)
        } else if fan {
            (36 - 4 * j * j, h - 58 * (j + 1), 248, 58)
        } else {
            (10 + 95 * (j % 4), 12 + 94 * (j / 4), 94, 90)
        };
        let name = file.path.file_name().unwrap_or_default().to_string_lossy();
        let label = ui.label(
            &name,
            12.,
            500,
            if look {
                294
            } else if fan {
                176
            } else {
                84
            },
            false,
            0xffffffff,
        )?;
        let max = if look {
            252
        } else if fan {
            42
        } else {
            50
        };
        let icon = if let Some(img) = &file.image {
            let m = img.width.max(img.height);
            Node::leaf(
                (max * img.width / m).max(1),
                (max * img.height / m).max(1),
                Paint::Image {
                    width: img.width,
                    height: img.height,
                    bgra: img.pixels.clone(),
                },
            )?
        } else {
            ui.symbol(
                '\u{e8a5}',
                if look {
                    108.
                } else if fan {
                    34.
                } else {
                    26.
                },
                0xffafd4ff,
            )?
        };
        let icon = icon.keyed(base + 100 + i);
        let label = label.keyed(base + 200 + i);
        let (iw, ih) = icon.size();
        let (lw, lh) = label.size();
        let contents = if look {
            vec![
                // Extra top inset keeps the 4 DIP rise and edge inside the cell.
                (
                    (cw - iw - 12) / 2,
                    (252 - ih) / 2,
                    icon.preview_sheet(base + 400 + i)?,
                ),
                ((cw - lw) / 2, 278 + (20u32.saturating_sub(lh)) / 2, label),
            ]
        } else if fan {
            let pill = Node::leaf(
                lw + 20,
                32,
                Paint::Rect {
                    argb: if on { 0xd53772d2 } else { 0xb721252b },
                    radius: 16.,
                    border: Some(0x54ffffff),
                },
            )?
            .keyed(base + 300 + i)
            .readable_tint()
            .material(Material::default());
            vec![
                (188 - lw - 10, 13, pill),
                (188 - lw, (ch - lh) / 2, label),
                (206 + (42 - iw) / 2, (ch - ih) / 2, icon),
            ]
        } else {
            vec![
                ((cw - iw) / 2, 8 + (max - ih) / 2, icon),
                ((cw - lw) / 2, ch - lh - 8, label),
            ]
        };
        let cell = Node::leaf(
            cw,
            ch,
            Paint::Rect {
                argb: if on && !look && !fan { 0x994677da } else { 0 },
                radius: 12.,
                border: None,
            },
        )?
        .keyed(base + 10 + i)
        .with_children(contents)?;
        parts.push((x, y, cell));
    }
    if !fan || look {
        parts.insert(0, (0, 0, plate(w, h)?.keyed(base + 1)));
    }
    Ok(Node::leaf(w, h, Paint::Empty)?
        .transparent()
        .keyed(base + 2)
        .with_children(parts)?)
}
/// The stack panel never moves or resizes while open, so nothing jumps under a running
/// FLIP (Quick Look, page change): its window holds the largest card it can show and the
/// card sits against the dock inside it. Also returns the card's rectangle in it.
fn framed(card: Node, room: [u32; 2], edge: Edge) -> Result<(Node, [u32; 4])> {
    let (w, h) = card.size();
    let [rw, rh] = room;
    let (x, y) = match edge {
        Edge::Bottom => (rw.saturating_sub(w) / 2, rh.saturating_sub(h)),
        Edge::Left => (0, rh.saturating_sub(h) / 2),
        Edge::Right => (rw.saturating_sub(w), rh.saturating_sub(h) / 2),
    };
    let frame = Node::leaf(rw.max(w), rh.max(h), Paint::Empty)?
        .transparent()
        .keyed(7)
        .with_children(vec![(x, y, card)])?;
    Ok((frame, [x, y, w, h]))
}
struct Panel<'a> {
    focus: Option<MenuFocus>,
    room: [u32; 2],
    /// The card's rectangle in the room: only it takes clicks (the spare room passes
    /// them to whatever is underneath). While it changes size both rectangles do,
    /// until the compositor reports the change landed.
    card: [u32; 4],
    reshaping: Option<Done>,
    host: Host<'a>,
    input: Input,
    keys: Vec<usize>,
    files: Vec<Entry>,
    offset: usize,
    choice: Option<usize>,
    look: bool,
    held: bool,
    down: Option<(usize, Instant)>,
    clicked: Option<(usize, Instant)>,
    edge: Edge,
    images: mpsc::Receiver<(usize, Image)>,
}
impl<'a> Panel<'a> {
    fn new(
        ui: &'a Ui,
        target: [i32; 4],
        edge: Edge,
        files: Vec<Entry>,
        motion: Motion,
    ) -> Result<Self> {
        let count = files.len().min(PAGE);
        let node = card(ui, &files[..count], None, false)?;
        let (w, h) = node.size();
        // Room for Quick Look (340 x 328) and every page of the stack.
        let room = if files.is_empty() {
            [w, h]
        } else {
            [w.max(340), h.max(328)]
        };
        let (frame, rect) = framed(node, room, edge)?;
        let mut host = ui.host(Kind::Popup, &frame, 0, false)?;
        host.hit_area(&[rect])?;
        place(
            &mut host,
            fan_anchor(target, edge, (1..=4).contains(&count)),
            edge,
        )?;
        // Menu class: scale 0.92 -> 1 from the dock with a fade, 180 ms (owner pick).
        host.transition(root(&host), opening(edge, 0.92, 180.), false, motion)?;
        let focus = Some(host.show_menu()?);
        let mut input = Input::default();
        input.separate_space();
        let (_, images) = mpsc::channel();
        let mut p = Self {
            focus,
            room,
            card: rect,
            reshaping: None,
            host,
            input,
            keys: vec![],
            files,
            offset: 0,
            choice: None,
            look: false,
            held: false,
            down: None,
            clicked: None,
            edge,
            images,
        };
        p.load();
        Ok(p)
    }
    fn load(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.images = rx;
        let paths: Vec<_> = self
            .files
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(PAGE)
            .map(|(i, f)| (i, f.path.clone()))
            .collect();
        self.keys = (10..10 + paths.len()).collect();
        self.input.set_navigation_focus(None);
        let wake = preview::wake();
        std::thread::spawn(move || {
            let Ok(_com) = status::Worker::new() else {
                return;
            };
            for (index, path) in paths {
                if let Ok(img) = pilot_data::file_preview(&path, 256) {
                    if tx.send((index, img)).is_err() {
                        break;
                    }
                    wake()
                }
            }
        });
    }
    fn event(&mut self, ui: &Ui, event: Option<Event>, motion: Motion) -> Result<Option<Duration>> {
        let mut changed = false;
        let was_preview = self.look;
        let mut page = 0.;
        if self.focus.as_ref().is_some_and(MenuFocus::lost) {
            return Ok(None);
        }
        while let Ok((i, img)) = self.images.try_recv() {
            self.files[i].image = Some(img);
            changed = true
        }
        match event {
            Some(Event::Close) if self.look => {
                self.look = false;
                changed = true
            }
            Some(Event::Close) => return Ok(None),
            Some(Event::Hover(Some(id)))
                if !self.look && self.down.is_none() && self.keys.contains(&id) =>
            {
                let next = Some(id - 10);
                changed |= self.choice != next;
                self.choice = next;
            }
            Some(Event::Press(id) | Event::Focus(id)) => {
                self.choice = Some(id - 10);
                if matches!(event, Some(Event::Press(_))) {
                    self.held = false;
                    self.down = Some((id, Instant::now()))
                }
                changed = true
            }
            Some(Event::Character(32) | Event::Context(_)) => {
                if let Some(Event::Context(id)) = event {
                    self.choice = Some(id - 10)
                }
                if !self.keys.is_empty() {
                    self.choice.get_or_insert(0);
                    self.look = !self.look;
                    changed = true
                }
            }
            Some(Event::Activate(id)) => {
                let mouse = self.down.take().is_some();
                if std::mem::take(&mut self.held) {
                    return Ok(Some(IDLE));
                }
                if self.look {
                    self.look = false;
                    changed = true
                } else if !mouse
                    || self
                        .clicked
                        .is_some_and(|(key, t)| id == key && t.elapsed() < HOLD)
                {
                    let _ = shell::open_file(&self.files[self.offset + id - 10].path);
                    return Ok(None);
                } else {
                    self.clicked = Some((id, Instant::now()))
                }
            }
            Some(Event::Wheel(_, delta)) if !self.look => {
                let old = self.offset;
                if delta < 0 && self.offset + PAGE < self.files.len() {
                    self.offset += PAGE
                } else if delta > 0 {
                    self.offset = self.offset.saturating_sub(PAGE)
                }
                if old != self.offset {
                    page = if self.offset > old { 16. } else { -16. };
                    for f in self.files.iter_mut().skip(old).take(PAGE) {
                        f.image = None
                    }
                    self.choice = None;
                    self.down = None;
                    self.clicked = None;
                    self.load();
                    changed = true
                }
            }
            Some(Event::Drag(id, _, _)) if self.down.take().is_some() => {
                let _ = shell::drag(self.host.hwnd(), &self.files[self.offset + id - 10].path);
                return Ok(None);
            }
            Some(Event::Release(_) | Event::Cancel) => self.down = None,
            _ => {}
        }
        let mut wait = IDLE;
        if let Some((_, start)) = self.down {
            wait = HOLD.saturating_sub(start.elapsed());
            if wait.is_zero() {
                self.down = None;
                self.held = true;
                self.look = true;
                changed = true
            }
        }
        if was_preview && !self.look {
            self.clicked = None;
            self.input
                .set_navigation_focus(self.choice.and_then(|i| self.keys.get(i).copied()));
        }
        if changed {
            let tree = card(
                ui,
                &self.files[self.offset..self.offset + self.keys.len()],
                self.choice,
                self.look,
            )?;
            let (frame, rect) = framed(tree, self.room, self.edge)?;
            let done = self.host.batched(|h| {
                h.animate_tree(frame, motion)?;
                if page != 0. {
                    // The next page of the stack slides up into place (the previous one down).
                    let slide = Appear {
                        ms: 220.,
                        offset: [0., page],
                        scale: 1.,
                        ..Appear::ENTER
                    };
                    h.transition(root(h), slide, false, motion)?;
                }
                Ok(())
            })?;
            if rect != self.card {
                self.host.hit_area(&[self.card, rect])?;
                self.card = rect;
                self.reshaping = Some(done);
            }
        }
        if let Some(done) = &self.reshaping {
            if done.finished() {
                self.host.hit_area(&[self.card])?;
                self.reshaping = None;
            } else {
                wait = wait.min(done.left());
            }
        }
        Ok(Some(wait))
    }
}
const SWITCHES: [usize; 6] = [20, 21, 22, 23, 24, 25];
struct FixedPanel<'a> {
    focus: MenuFocus,
    host: Host<'a>,
    input: Input,
    shown: [bool; 6],
}
fn visibility(s: &Scene) -> [bool; 6] {
    glass_core::dock::FIXED.map(|f| s.slots.iter().any(|slot| slot.item.key == Key::Fixed(f)))
}
fn switches(ui: &Ui, shown: [bool; 6]) -> Result<Node> {
    let mut parts = vec![(
        16,
        12,
        ui.label("Show in Dock", 15., 600, 210, false, 0xfff5f6fa)?,
    )];
    for (i, fixed) in glass_core::dock::FIXED.iter().enumerate() {
        let name = title(&Key::Fixed(*fixed));
        let y = 44 + i as u32 * 36;
        let on = shown[i];
        let track = Node::leaf(
            40,
            24,
            Paint::Rect {
                argb: if on { 0xff0764c4 } else { 0xff5a5f6b },
                radius: 12.,
                border: None,
            },
        )?
        .keyed(40 + i);
        let knob = Node::leaf(
            20,
            20,
            Paint::Rect {
                argb: 0xffffffff,
                radius: 10.,
                border: Some(0x1f000000),
            },
        )?
        .keyed(60 + i);
        parts.push((
            10,
            y,
            Node::leaf(222, 36, Paint::Empty)?
                .keyed(SWITCHES[i])
                .accessible(&name, glass_ui::Role::CheckBox)
                .with_children(vec![
                    (6, 8, ui.label(&name, 14., 500, 160, false, 0xfff5f6fa)?),
                    (176, 6, track),
                    (if on { 194 } else { 178 }, 8, knob),
                ])?,
        ));
    }
    plate(242, 272)?.with_children(parts).map_err(Into::into)
}
#[derive(Default)]
pub(super) struct Popups<'a> {
    pub(super) fading: bool,
    timer: Option<(usize, Instant)>,
    preview: Option<Preview<'a>>,
    panel: Option<Panel<'a>>,
    fixed: Option<FixedPanel<'a>>,
    loading: Option<(usize, mpsc::Receiver<Vec<Entry>>)>,
    tip: Option<(usize, Host<'a>)>,
    strip: Option<TipStrip>,
    // One overlay, either showing above or here while fading out / parked.
    spare_tip: Option<(Host<'a>, Option<Done>)>,
    /// Popovers running their exit (with any live thumbnails fading alongside); each
    /// window is freed when the compositor reports its exit landed.
    closing: Vec<Closing<'a>>,
}
struct Closing<'a> {
    _host: Host<'a>,
    done: Done,
    thumbs: Vec<Thumbnail>,
    start: Instant,
    ms: f32,
}
impl<'a> Popups<'a> {
    fn retire(&mut self, mut host: Host<'a>, key: usize, thumbs: Vec<Thumbnail>, motion: Motion) {
        let exit = Appear {
            scale: 0.96,
            ..Appear::EXIT
        };
        if motion.instant {
            return;
        }
        let Ok(done) = host.batched(|h| h.transition(key, exit, true, motion)) else {
            return;
        };
        self.closing.push(Closing {
            _host: host,
            done,
            thumbs,
            start: Instant::now(),
            ms: fade_ms(exit.ms, motion),
        });
    }
    /// macOS's "poof" where a tile was dragged off the Dock (V1 `Puff`, 360 ms): seven
    /// puffs bloom outward from the pointer and fade.
    pub fn poof(&mut self, ui: &'a Ui, at: [i32; 2], motion: Motion) {
        const SIZE: u32 = 110;
        // A fixed spread (V1 used random jitter): angle, distance (DIP), radius (DIP).
        let puff = |n: usize| {
            let a = n as f32 * std::f32::consts::TAU / 7. + (n % 3) as f32 * 0.17;
            (a, 16. + (n * 3 % 10) as f32, 13 + n as u32 * 5 % 8)
        };
        if motion.instant || motion.fade {
            return;
        }
        let _ = (|| -> Result<()> {
            let mut puffs = vec![];
            for n in 0..7 {
                let (a, d, r) = puff(n);
                // Drawn at its final 1.2x size and place; the bloom starts at 0.4x in the middle.
                let side = r * 12 / 5;
                let ball = Node::leaf(
                    side,
                    side,
                    Paint::Rect {
                        argb: 0xd7ebebf0,
                        radius: side as f32 / 2.,
                        border: None,
                    },
                )?
                .keyed(100 + n);
                let c = SIZE as f32 / 2. - side as f32 / 2.;
                puffs.push((
                    (c + a.cos() * d) as u32,
                    (c + a.sin() * d) as u32,
                    Node::leaf(side, side, Paint::Empty)?
                        .transparent()
                        .keyed(10 + n)
                        .with_children(vec![(0, 0, ball)])?,
                ));
            }
            let tree = Node::leaf(SIZE, SIZE, Paint::Empty)?
                .transparent()
                .keyed(1)
                .with_children(puffs)?;
            let mut host = ui.host(Kind::Overlay, &tree, 0, false)?;
            let half = (SIZE as f32 * host.scale() / 2.) as i32;
            host.place([at[0] - half, at[1] - half], 0., 0)?;
            host.show_inactive()?;
            let done = host.batched(|h| {
                for n in 0..7 {
                    let (a, d, _) = puff(n);
                    let bloom = Appear {
                        ms: 360.,
                        delay: 0.,
                        offset: [-a.cos() * d, -a.sin() * d],
                        scale: 0.33,
                        curve: Curve::Out,
                    };
                    h.transition(10 + n, bloom, false, motion)?;
                    let vanish = Appear {
                        ms: 360.,
                        offset: [0., 0.],
                        scale: 1.,
                        ..Appear::EXIT
                    };
                    h.transition(100 + n, vanish, true, motion)?;
                }
                Ok(())
            })?;
            self.closing.push(Closing {
                _host: host,
                done,
                thumbs: vec![],
                start: Instant::now(),
                ms: 0.,
            });
            Ok(())
        })();
    }
    fn close_preview(&mut self, motion: Motion) {
        if let Some(Preview {
            handles,
            mut thumbs,
            host,
            ..
        }) = self.preview.take()
        {
            // The live pictures fade out with the plate, one DWM step per frame.
            thumbs.extend(handles.try_recv().unwrap_or_default());
            self.retire(host, 1, thumbs, motion)
        }
    }
    fn close_panel(&mut self, motion: Motion) {
        if let Some(Panel { focus, host, .. }) = self.panel.take() {
            drop(focus);
            let key = root(&host);
            self.retire(host, key, vec![], motion)
        }
    }
    /// A modal menu opens: no tooltip or window preview stays drawn over it.
    pub fn quiet(&mut self, motion: Motion) {
        self.timer = None;
        self.close_preview(motion);
        self.close_tip(motion);
    }
    fn close_tip(&mut self, motion: Motion) {
        let Some((_, mut host)) = self.tip.take() else {
            return;
        };
        let done = if motion.instant {
            host.park();
            None
        } else {
            let exit = Appear {
                scale: 0.96,
                ..Appear::EXIT
            };
            let Ok(done) = host.batched(|h| h.transition(1, exit, true, motion)) else {
                return;
            };
            if let Some(strip) = &self.strip {
                let _ = strip.pivot(&host);
            }
            Some(done)
        };
        self.spare_tip = Some((host, done));
    }
    /// Create the cloaked overlay once, outside the pointer path. Like the
    /// other popups it is dropped when the Dock hides or a game takes over.
    fn warm_tip(&mut self, ui: &'a Ui, edge: Edge, s: &Scene) -> Result<()> {
        if s.slots.is_empty() {
            return Ok(());
        }
        let (mut strip, card) = TipStrip::page(ui, s, edge, tip_span(edge, s.host.scale()), 0)?;
        let host = ui.host(Kind::Overlay, &card, 0, false)?;
        strip.select(&host, 0, TIP_WIDTH / 2)?;
        host.park();
        self.strip = Some(strip);
        self.spare_tip = Some((host, None));
        Ok(())
    }

    /// Step the live thumbnails' opacity with their plate's fade; true while any is fading.
    fn fade_thumbnails(&mut self, motion: Motion, position: f32) -> bool {
        let mut moving = false;
        if let Some(p) = &mut self.preview {
            if let Ok(live) = p.handles.try_recv() {
                p.thumbs = live;
                // A slow registration can finish after the plate has landed.
                p.opened = Instant::now();
            }
            // Scrubbing across a running tile highlights its corresponding
            // window. Keep every neighbour visible and its resting centre fixed.
            if p.thumbs.len() > 1 {
                let count = p.thumbs.len();
                let hot = p
                    .hot
                    .and_then(|key| preview_action(key, count))
                    .map_or_else(
                        || ((position * count as f32) as usize).min(count - 1),
                        |(i, _)| i,
                    );
                let now = Instant::now();
                let dt = p
                    .last
                    .map_or(1. / 120., |last| now.duration_since(last).as_secs_f32());
                let gain = motion::follow_gain(dt, motion.speed);
                for (i, (thumb, scale)) in p.thumbs.iter().zip(&mut p.scales).enumerate() {
                    let target = if motion.fade || motion.instant || i == hot {
                        1.
                    } else {
                        0.73
                    };
                    if *scale != target {
                        motion::follow(scale, target, gain, &mut moving);
                        let _ = thumb.fit_fraction(*scale);
                    }
                }
                p.last = moving.then_some(now);
            }
            let ms = fade_ms(160., motion);
            let t = if ms > 0. {
                p.opened.elapsed().as_secs_f32() * 1000. / ms
            } else {
                1.
            };
            if !p.thumbs.is_empty() && p.fading {
                // Same curve and clock as the plate's opening fade.
                fade(&p.thumbs, Curve::Out.at(t));
                p.fading = t < 1.;
                moving |= p.fading;
            }
        }
        for c in &mut self.closing {
            if c.thumbs.is_empty() {
                continue;
            }
            let t = c.start.elapsed().as_secs_f32() * 1000. / c.ms.max(1.);
            fade(&c.thumbs, 1. - Curve::Leave.at(t));
            if t >= 1. {
                c.thumbs.clear();
            } else {
                moving = true;
            }
        }
        moving
    }
    fn show_tip(
        &mut self,
        ui: &'a Ui,
        s: &Scene,
        id: usize,
        edge: Edge,
        motion: Motion,
    ) -> Result<()> {
        let Some((i, slot)) = s.slots.iter().enumerate().find(|(_, v)| v.id == id) else {
            return Ok(());
        };
        // The tooltip opens on the first sample. Reserve clearance for the
        // rest of the wave without rebuilding the label on every movement.
        let area = s.areas[i].1;
        let scale = s.host.scale();
        let target = tip_target(area, s.origin, scale, edge);
        let rise = area[if edge == Edge::Bottom { 3 } else { 2 }] as f32 - s.size - 18.;
        let target = if rise > 0. {
            outward(
                target,
                edge,
                ((s.size * super::motion::GROW - rise).max(0.) * scale).ceil() as i32,
            )
        } else {
            target
        };
        if self.tip.as_ref().is_some_and(|(shown, _)| *shown == id) {
            return Ok(());
        }
        let axis = usize::from(edge != Edge::Bottom);
        let anchor = target[axis] + target[axis + 2] / 2;
        let span = tip_span(edge, scale);
        let center = (anchor as f32 / scale).round() as u32;
        let mut label = self
            .strip
            .as_ref()
            .and_then(|strip| strip.lookup(edge, span, &slot.name));
        let mut fresh = None;
        if label.is_none() || (self.tip.is_none() && self.spare_tip.is_none()) {
            let (strip, tree) = TipStrip::page(ui, s, edge, span, i)?;
            label = strip.lookup(edge, span, &slot.name);
            self.strip = Some(strip);
            fresh = Some(tree);
        }
        let strip = self.strip.as_mut().ok_or("missing tooltip strip")?;
        let index = label.ok_or("missing tooltip label")?;
        if let Some((shown, host)) = &mut self.tip {
            if let Some(card) = fresh {
                host.set_tree(card)?;
            }
            strip.select(host, index, center)?;
            *shown = id;
            return Ok(());
        }
        let mut host = if let Some((mut host, _)) = self.spare_tip.take() {
            host.sync_dpi()?;
            if let Some(card) = fresh {
                host.set_tree(card)?;
            }
            host
        } else {
            ui.host(Kind::Overlay, &fresh.ok_or("missing tooltip")?, 0, false)?
        };
        let mut origin = popup_origin(host.window_extent()?, target, edge);
        origin[axis] = 0;
        host.place(origin, 0., 0)?;
        strip.active = None;
        strip.select(&host, index, center)?;
        host.transition(1, opening(edge, 0.96, 150.), false, motion)?;
        strip.pivot(&host)?;

        host.show_inactive()?;
        self.tip = Some((id, host));
        Ok(())
    }
    #[cfg(test)]
    pub fn tip_host(&self) -> Option<&Host<'a>> {
        self.tip.as_ref().map(|(_, h)| h)
    }
    /// A preview or stack panel is up (the Dock stays while it is).
    pub fn open(&self) -> bool {
        self.panel.is_some() || self.fixed.is_some() || self.preview.is_some()
    }
    fn close_fixed(&mut self, motion: Motion) {
        if let Some(FixedPanel { focus, host, .. }) = self.fixed.take() {
            drop(focus);
            self.retire(host, 1, vec![], motion);
        }
    }
    pub fn divider(&mut self, ui: &'a Ui, s: &Scene, edge: Edge, motion: Motion) -> Result<bool> {
        let axis = usize::from(edge != Edge::Bottom);
        let x = s.input.position()[axis];
        let Some((_, area)) = s.areas.iter().find(|(id, r)| {
            (r[axis] as f32 - x).abs() <= 5. && s.host.layer(2 * draw::SEPARATOR + id).is_ok()
        }) else {
            return Ok(false);
        };
        self.close_panel(motion);
        self.close_fixed(motion);
        self.loading = None;
        let shown = visibility(s);
        let tree = switches(ui, shown)?;
        let mut host = ui.host(Kind::Popup, &tree, 0, false)?;
        let mut target = tip_target(*area, s.origin, s.host.scale(), edge);
        target[axis] -= (area[axis + 2] as f32 * s.host.scale() * 0.5) as i32;
        place(&mut host, target, edge)?;
        host.transition(1, opening(edge, 0.94, 180.), false, motion)?;
        let focus = host.show_menu()?;
        self.fixed = Some(FixedPanel {
            focus,
            host,
            input: Input::default(),
            shown,
        });
        Ok(true)
    }
    pub fn pump(&mut self, s: &mut Scene<'a>) -> Result<Option<(usize, Event)>> {
        let dock = (&mut s.input, &mut s.host, s.keys.as_slice());
        Ok(if let Some(p) = &mut self.fixed {
            Input::pump(&mut [dock, (&mut p.input, &mut p.host, &SWITCHES)])?
                .map(|(i, e)| (if i == 1 { 2 } else { i }, e))
        } else if let Some(p) = &mut self.panel {
            Input::pump(&mut [dock, (&mut p.input, &mut p.host, &p.keys)])?
        } else if let Some(p) = &mut self.preview {
            Input::pump(&mut [dock, (&mut p.input, &mut p.host, &p.keys)])?
                .map(|(i, e)| (if i == 1 { 3 } else { i }, e))
        } else {
            Input::pump(&mut [dock])?
        })
    }
    pub fn event(
        &mut self,
        ui: &'a Ui,
        s: &mut Scene,
        event: Option<(usize, Event)>,
        edge: Edge,
        date: bool,
        motion: Motion,
    ) -> Result<Duration> {
        self.fading = false;
        if let Some((host, pending)) = &mut self.spare_tip {
            if pending.as_ref().is_some_and(Done::finished) {
                host.park();
                *pending = None;
            }
        } else if self.tip.is_none() && event.is_none() && !s.away && s.host.visible() {
            let _ = self.warm_tip(ui, edge, s);
        }
        if let Some(p) = &mut self.fixed {
            if p.focus.lost()
                || matches!(event, Some((2, Event::Close)) | Some((0, Event::Press(_))))
            {
                self.close_fixed(motion);
            } else {
                // Only move a switch once the worker reports the changed slot.
                let next = visibility(s);
                if p.shown != next {
                    p.host.animate_tree(switches(ui, next)?, motion)?;
                    p.shown = next;
                }
            }
        }
        self.closing.retain(|c| !c.done.finished());
        let mut wait = self
            .closing
            .iter()
            .map(|c| c.done.left())
            .min()
            .unwrap_or(IDLE);
        // The pointer crosses a physical gap between Dock and preview. Keep
        // the original dwell timer alive so sibling changes still refresh.
        let crossing = matches!(event, Some((0, Event::Hover(None)))) && self.preview.is_some();
        let mut requested_page = None;
        if let Some(p) = &mut self.preview {
            match event {
                Some((3, Event::Activate(key @ (PREVIOUS | NEXT)))) => {
                    requested_page = Some(p.page.step(key == NEXT))
                }
                Some((3, Event::Wheel(_, delta))) if delta != 0 => {
                    requested_page = Some(p.page.step(delta < 0))
                }
                Some((3, Event::Hover(key))) => {
                    p.leave = key.is_none().then(Instant::now);
                    for (id, color, ms) in [(p.hot, CROSS_REST, 180.), (key, CROSS_HOT, 100.)] {
                        if let Some(id) = id.filter(|id| *id >= CLOSE) {
                            let _ = p.host.tint_to(id, color, ms, Curve::Out, motion);
                        }
                    }
                    p.hot = key;
                }
                Some((3, Event::Activate(key))) => {
                    if let Some((index, command)) = preview_action(key, p.sources.len()) {
                        // Target the displayed snapshot, never a newly reordered slot.
                        // perform validates HWND, PID and executable before posting.
                        let app = &p.sources[index];
                        let _ = app.perform(command);
                        if key < CLOSE || p.sources.len() == 1 {
                            self.close_preview(motion);
                            self.timer = None;
                        }
                    }
                }
                Some((3, Event::Close)) => self.quiet(motion),
                _ if crossing && p.hot.is_none() => p.leave = Some(Instant::now()),
                _ => {}
            }
        }
        if let Some(start) = self.preview.as_ref().and_then(|p| p.leave) {
            let left = BRIDGE.saturating_sub(start.elapsed());
            if left.is_zero() {
                self.quiet(motion);
            } else {
                wait = wait.min(left);
            }
        }
        // Same-slot motion drives magnification only. Resetting the dwell
        // timer here makes the name vanish and the preview never open.
        if let Some((0, ev)) = event
            && !crossing
            && !matches!(ev, Event::Move(_))
        {
            self.close_preview(motion);
            self.timer = None;
            if let Event::Hover(Some(id)) = ev
                && !self.open()
            {
                self.timer = Some((id, Instant::now()));
                self.show_tip(ui, s, id, edge, motion)
                    .map_err(super::at("tip"))?;
            } else {
                self.close_tip(motion);
            }
            if let Event::Activate(id) = ev {
                self.close_panel(motion);
                self.loading = None;
                if let Some(slot) = s.slots.iter().find(|v| v.id == id)
                    && matches!(slot.item.key, Key::Folder(_) | Key::Fixed(Fixed::Downloads))
                {
                    let path = match &slot.item.key {
                        Key::Folder(p) => Some(PathBuf::from(p)),
                        _ => None,
                    };
                    let (tx, rx) = mpsc::channel();
                    let wake = preview::wake();
                    std::thread::spawn(move || {
                        let _ = tx.send(read(path, date));
                        wake()
                    });
                    self.loading = Some((id, rx));
                }
            }
        }
        if let Some((id, rx)) = &self.loading
            && let Ok(files) = rx.try_recv()
        {
            if let Some(target) = s.targets.get(id) {
                self.close_tip(motion);
                self.panel =
                    Some(Panel::new(ui, *target, edge, files, motion).map_err(super::at("stack"))?)
            }
            self.loading = None;
        }
        if let Some(panel) = &mut self.panel {
            self.timer = None;
            let e = event.and_then(|(i, e)| (i == 1).then_some(e));
            if let Some(delay) = panel
                .event(ui, e, motion)
                .map_err(super::at("stack event"))?
            {
                wait = wait.min(delay)
            } else {
                self.close_panel(motion)
            }
        }
        let axis = usize::from(edge != Edge::Bottom);
        let fraction = self
            .timer
            .and_then(|(key, _)| s.areas.iter().find(|(id, _)| *id == key))
            .map_or(0., |(_, r)| {
                (s.input.position()[axis] - r[axis] as f32) / r[axis + 2].max(1) as f32
            });
        self.fading = self.fade_thumbnails(motion, fraction);
        if self.fading {
            wait = Duration::ZERO;
        }
        if let Some((id, start)) = self.timer {
            let elapsed = start.elapsed();
            if elapsed < HOVER {
                return Ok(wait.min(HOVER - elapsed));
            }
            if let Some(slot) = s.slots.iter().find(|v| v.id == id) {
                let max = (preview::display().width.saturating_sub(12) / 202).clamp(1, 5) as usize;
                // Compare borrowed identities. Only copy paths when a window
                // actually joins, leaves or changes order, not every frame.
                let visible = slot.item.windows.iter().filter(|w| !w.tucked);
                let index = requested_page
                    .unwrap_or_else(|| self.preview.as_ref().map_or(0, |p| p.page.index));
                let (page, offset) = PreviewPage::window(visible.clone().count(), max, index);
                let apps = visible.skip(offset).take(max);
                if apps.clone().next().is_none() {
                    if self.preview.is_some() {
                        self.timer = None;
                        self.close_preview(motion);
                    }
                } else if !self.preview.as_ref().is_some_and(|p| {
                    p.page == page
                        && p.sources
                            .iter()
                            .map(|a| (a.id, a.pid))
                            .eq(apps.clone().map(|a| (a.id, a.pid)))
                }) {
                    // The window previews replace the name tooltip.
                    self.close_tip(motion);
                    let mut next = pictures(
                        ui,
                        s.targets[&id],
                        edge,
                        apps.cloned().collect(),
                        &slot.name,
                        motion,
                        page,
                    )
                    .map_err(super::at("previews"))?;
                    if self
                        .preview
                        .as_ref()
                        .is_some_and(|p| p.leave.is_some() || p.hot.is_some())
                    {
                        next.leave = Some(Instant::now());
                        wait = wait.min(BRIDGE);
                    }
                    self.preview = Some(next);
                }
            } else {
                self.close_preview(motion);
                self.timer = None
            }
        }
        if let Some((_, Some(done))) = &self.spare_tip {
            wait = wait.min(done.left());
        }
        Ok(wait)
    }
}
pub fn live_proof<'a>(ui: &'a Ui, scene: &mut Scene<'a>, motion: Motion) -> Result<()> {
    let id = scene.keys[1];
    let app = &mut scene.slots[1].item.windows[0];
    app.id = scene.host.hwnd().0 as isize;
    app.pid = std::process::id();
    app.path = std::env::current_exe()?.to_string_lossy().into_owned();
    let mut pop = Popups::default();
    let start = Instant::now();
    let mut event = Some((0, Event::Hover(Some(id))));
    loop {
        let delay = pop.event(ui, scene, event.take(), Edge::Bottom, true, motion)?;
        if pop.preview.is_some() {
            break;
        }
        event = Some((0, Event::Move(id)));
        Input::wait(&scene.host, delay.min(Duration::from_millis(20)))?;
        Input::pump(&mut [(&mut scene.input, &mut scene.host, &scene.keys)])?;
        if start.elapsed() > Duration::from_secs(1) {
            return Err("preview timeout".into());
        }
    }
    let created = start.elapsed().as_millis();
    let thumbs = pop
        .preview
        .as_ref()
        .ok_or("preview")?
        .handles
        .recv_timeout(Duration::from_secs(1))?;
    let ready = start.elapsed().as_millis();
    let count = thumbs.len();
    // Keep the first registration alive while its group gains and loses a sibling.
    let sibling = ui.host(Kind::Popup, &plate(120, 80)?, 100, false)?;
    let mut second = scene.slots[1].item.windows[0].clone();
    second.id = sibling.hwnd().0 as isize;
    scene.slots[1].item.windows.push(second);
    pop.event(ui, scene, None, Edge::Bottom, true, motion)?;
    let pair = pop
        .preview
        .as_ref()
        .ok_or("missing group")?
        .handles
        .recv_timeout(Duration::from_secs(1))?;
    if pair.len() != 2 {
        return Err("group registration".into());
    }
    scene.slots[1].item.windows.pop();
    drop(sibling);
    pop.event(ui, scene, None, Edge::Bottom, true, motion)?;
    let remaining = pop
        .preview
        .as_ref()
        .ok_or("missing sibling")?
        .handles
        .recv_timeout(Duration::from_secs(1))?;
    if remaining.len() != 1 {
        return Err("stale preview".into());
    }
    drop((thumbs, pair, remaining));
    pop.event(
        ui,
        scene,
        Some((0, Event::Hover(None))),
        Edge::Bottom,
        true,
        motion,
    )?;
    if pop.preview.is_none() {
        return Err("lost preview crossing the gap".into());
    }
    pop.event(
        ui,
        scene,
        Some((3, Event::Hover(Some(CLOSE)))),
        Edge::Bottom,
        true,
        motion,
    )?;
    if pop.preview.as_ref().is_none_or(|p| p.leave.is_some()) {
        return Err("close button did not hold preview".into());
    }
    pop.event(
        ui,
        scene,
        Some((3, Event::Close)),
        Edge::Bottom,
        true,
        motion,
    )?;
    std::fs::write(
        "hover.txt",
        format!(
            "created_ms={created} ready_ms={ready} count={count} group=2,1 released={} END",
            pop.preview.is_none()
        ),
    )?;
    if pop.preview.is_some() || count != 1 || !(400..=500).contains(&ready) {
        return Err("hover".into());
    }
    Ok(())
}
pub fn proof(ui: &Ui) -> Result<()> {
    let files: Vec<_> = (0..12)
        .map(|i| Entry {
            path: PathBuf::from(format!("Example {i}.txt")),
            image: None,
        })
        .collect();
    for (name, count, look) in [("fan", 4, false), ("grid", 12, false), ("look", 1, true)] {
        let tree = card(ui, &files[..count], Some(0), look)?;
        let (w, h) = tree.size();
        glass_ui::diagnostics::png(
            Path::new(&format!("dock-{name}.png")),
            w,
            h,
            ui.offscreen(&tree, 100)?,
        )?;
    }
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let tree = card(ui, &files, None, false)?;
    let (frame, rect) = framed(tree, [400, 328], Edge::Bottom)?;
    let mut panel = Panel {
        focus: None,
        room: [400, 328],
        card: rect,
        reshaping: None,
        host: ui.host(Kind::Popup, &frame, 100, false)?,
        input: Input::default(),
        keys: (10..22).collect(),
        files,
        offset: 0,
        choice: None,
        look: false,
        held: false,
        down: None,
        clicked: None,
        edge: Edge::Bottom,
        images: mpsc::channel().1,
    };
    for (ev, expected) in [
        (Event::Focus(10), false),
        (Event::Character(32), true),
        (Event::Focus(11), true),
        (Event::Close, false),
        (Event::Press(12), false),
    ] {
        let extent = panel.host.window_extent()?;
        panel.event(ui, Some(ev), motion)?;
        if panel.look != expected {
            return Err("look state".into());
        }
        // Quick Look grows inside a window that never moves or resizes under the FLIP.
        if panel.host.window_extent()? != extent {
            return Err("stack window resized".into());
        }
        // Only the card (or Quick Look) takes clicks; it sits against the dock.
        let [x, y, w, h] = panel.card;
        if x + w > 400 || y + h != 328 || (panel.look && w < 300) {
            return Err(format!("stack hit area {:?}", panel.card).into());
        }
    }

    panel.down = Some((12, Instant::now() - HOLD));
    panel.event(ui, None, motion)?;
    panel.event(ui, Some(Event::Activate(12)), motion)?;
    if !panel.look {
        return Err("hold release".into());
    }
    panel.files.truncate(4);
    panel.keys.truncate(4);
    panel.files[0].path = PathBuf::from("Long synthetic file name for clipping and ellipsis.txt");
    for reduced in [false, true] {
        let motion = Motion::resolve(Preset::Default, "layout", |_| None, !reduced, false, false);
        if reduced && !(motion.instant || motion.fade) {
            return Err("reduced".into());
        }
        for ev in [
            Event::Close,
            Event::Focus(10),
            Event::Character(32),
            Event::Close,
            Event::Context(13),
        ] {
            panel.event(ui, Some(ev), motion)?;
        }
        if !panel.look || panel.choice != Some(3) {
            return Err("fan".into());
        }
    }
    panel.event(ui, Some(Event::Close), motion)?;
    if panel.event(ui, Some(Event::Close), motion)?.is_some() {
        return Err("dismissal".into());
    }
    Ok(())
}

#[test]
fn partial_downloads_and_order() -> Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "glass-dock-stack-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir(&dir)?;
    let a = dir.join("a.txt");
    let z = dir.join("z.part");
    let file = std::fs::File::create(&a)?;

    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(60))?;
    drop(file);
    assert!(!active_download(&dir));
    let file = std::fs::File::create(&z)?;
    assert!(active_download(&dir));
    assert!(read(Some(dir.clone()), true)[0].path == z);
    assert!(read(Some(dir.clone()), false)[0].path == a);
    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(40))?;
    drop(file);
    assert!(!active_download(&dir));
    std::fs::remove_file(a)?;
    std::fs::remove_file(z)?;
    std::fs::remove_dir(dir)?;
    Ok(())
}

#[test]
#[ignore = "briefly opens two test-owned native windows, never targets external apps"]
fn live_close_only_our_second_window() -> Result<()> {
    let ui = Ui::new()?;
    let mut first = ui.host(Kind::Bar, &plate(120, 80)?, 0, false)?;
    let mut second = ui.host(Kind::Bar, &plate(120, 80)?, 0, false)?;
    first.show_inactive()?;
    second.show_inactive()?;
    let path = std::env::current_exe()?.to_string_lossy().into_owned();
    let apps = [&first, &second].map(|h| AppWindow {
        id: h.hwnd().0 as isize,
        pid: std::process::id(),
        path: path.clone(),
        aumid: None,
        minimized: false,
        foreground: false,
        tucked: false,
    });
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let mut preview = pictures(
        &ui,
        [1300, 1400, 80, 80],
        Edge::Bottom,
        apps.to_vec(),
        "Glass",
        motion,
        PreviewPage::window(2, 5, 0).0,
    )?;
    let live = preview.handles.recv_timeout(Duration::from_secs(2))?;
    assert_eq!(live.len(), 2);
    if let Some(path) = std::env::var_os("DOCK_PREVIEW_PROOF") {
        fade(&live, 1.);
        std::thread::sleep(Duration::from_millis(350));
        let mut obs = glass_ui::diagnostics::Observer::new(&preview.host)?;
        let start = Instant::now();
        while !obs.save_fixture(std::path::Path::new(&path))? {
            Input::pump(&mut [(&mut preview.input, &mut preview.host, &[])])?;
            glass_ui::flush_frame()?;
            assert!(start.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let (i, cmd) = preview_action(CLOSE + 1, preview.sources.len()).ok_or("missing target")?;
    assert_eq!(preview.sources[i].id, second.hwnd().0 as isize);
    preview.sources[i].perform(cmd)?;
    let start = Instant::now();
    let mut a = Input::default();
    let mut b = Input::default();
    while second.visible() && start.elapsed() < Duration::from_secs(1) {
        Input::pump(&mut [(&mut a, &mut first, &[]), (&mut b, &mut second, &[])])?;
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(first.visible() && !second.visible());
    Ok(())
}
