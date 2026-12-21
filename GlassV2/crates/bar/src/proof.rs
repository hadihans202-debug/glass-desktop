//! Owner-invoked, transient fixture. No desktop or foreign HWND enters the capture path.
use super::*;
use glass_ui::{
    Paint,
    diagnostics::{self as dx, Gesture},
};
use std::{fs::File, io::Write, path::Path};
const MAX: Duration = Duration::from_secs(26);
pub(super) struct Guard {
    owner: preview::Watch,
    input: u32,
    start: Instant,
    display: Display,
}
impl Guard {
    pub(super) fn start(display: Display) -> Result<Self> {
        Ok(Self {
            owner: preview::Watch::new()?.ok_or("preview open")?,
            input: dx::last_input()?,
            start: Instant::now(),
            display,
        })
    }

    pub(super) fn check(&self) -> Result<()> {
        if self.owner.stopped()
            || dx::last_input()? != self.input
            || self.start.elapsed() >= MAX
            || changed_screen(self.display, preview::display())
        {
            return Err("interrupted".into());
        }
        Ok(())
    }
    pub(super) fn delay(&self, w: &mut Window, ms: u64) -> Result<()> {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            self.check()?;
            while w.input.poll(&mut w.host, &w.keys)?.is_some() {
                self.check()?
            }
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(());
            }
            Input::wait(&w.host, remaining.min(Duration::from_millis(25)))?;
        }
    }
    fn save(&self, w: &mut Window, path: &Path) -> Result<()> {
        self.check()?;
        let mut observer = dx::Observer::new(&w.host)?;
        for _ in 0..25 {
            self.delay(w, 20)?;
            if observer.save_bar(path)? {
                return Ok(());
            }
        }
        Err("capture stalled".into())
    }
}
fn background(ui: &Ui, width: u32, kind: usize) -> Result<Node> {
    let h = 36;
    let mut bgra = Vec::with_capacity((width * h * 4) as usize);
    for y in 0..h {
        for x in 0..width {
            let f = x as f32 / width as f32;
            let band = (f * 22.).sin() * 6. + (f * 63.).sin() * 2. + 18.;
            let snow = y as f32 > band;
            let base: [u8; 3] = match (kind, snow) {
                (0, false) => [144, 205, 246],
                (0, true) => [236, 244, 249],
                (1, false) => [20, 23, 57],
                (1, true) => [54, 33, 76],
                _ => [242, 243, 245],
            };
            let noise = ((x * 3121 + y * 113 + x * y * 13) % 11) as u8;
            let [r, g, b] = base.map(|v| v.saturating_sub(noise));
            bgra.extend([b, g, r, 255]);
        }
    }
    let mut node = Node::leaf(
        width,
        h,
        Paint::Image {
            width,
            height: h,
            bgra: bgra.into(),
        },
    )?
    .keyed(9910);
    if kind == 2 {
        let text = "Today   •   Summer concert   •   09:30   •   Library   •   10110110     "
            .repeat((width / 160 + 1) as usize);
        let children = (0..2)
            .map(|i| {
                Ok((
                    0,
                    i * 17,
                    ui.label(&text, 11., 500, width, false, 0xff212127)?
                        .keyed(9920 + i as usize),
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        node = Node::leaf(width, h, Paint::Empty)?
            .keyed(9900)
            .with_children(std::iter::once((0, 0, node)).chain(children).collect())?;
    }
    Ok(node)
}
// WGC includes only this HWND. Keep the synthetic wallpaper under the
// actual bar subtree, so the proof backdrop never samples desktop pixels.
fn material_scene(ui: &Ui, kind: usize, node: Node) -> Result<Node> {
    let (w, h) = node.size();
    let underlay = background(ui, w, kind)?;
    let h = h.max(underlay.size().1);
    Ok(Node::leaf(w, h, Paint::Empty)?
        .keyed(9960)
        .transparent()
        .with_children(vec![(0, 0, underlay), (0, 0, node)])?)
}
fn update(
    ui: &Ui,
    w: &mut Window,
    s: &Settings,
    d: &Data,
    h: &Interaction,
    now: u64,
) -> Result<()> {
    let (layout, tree) = render(ui, w.display.width, s, d, Time::SAMPLE, h, now)?;
    w.host
        .animate_tree(tree, resolve(s, d, Preset::Default, "layout"))?;
    w.fx.apply(&mut w.host, Some(&w.layout), &layout, s, d, h)?;
    w.layout = layout;
    w.regions()
}
fn sample(
    ui: &Ui,
    w: &mut Window,
    guard: &Guard,
    s: &Settings,
    active: bool,
    report: &mut File,
) -> Result<(u64, u64)> {
    let mut h = Interaction::default();
    let mut d = Data::fixture(true);
    d.playing = false;
    d.charging = false;
    update(ui, w, s, &d, &h, 0)?;
    guard.delay(w, 600)?;
    let mode = dx::display_mode(&w.host)?;
    let start = Instant::now();
    let (missed, dropped) = dx::presentation_counts()?;
    let mut next = 0;
    let mut counts = [0usize; 3];
    let pattern = [
        (260, Gesture::Hover),
        (660, Gesture::Press),
        (750, Gesture::Release),
        (960, Gesture::Leave),
        (1210, Gesture::Hover),
        (1390, Gesture::Press),
        (1470, Gesture::Release),
        (1550, Gesture::Leave),
    ];
    let mut poked = false;
    let mut previous = false;
    loop {
        guard.check()?;
        let now = start.elapsed().as_millis() as u64;
        if now >= 6000 {
            break;
        }
        if active {
            if !poked {
                h.peek_until = 700;
                poked = true;
                update(ui, w, s, &d, &h, now)?
            }
            if next < 24 {
                let (ms, g) = pattern[next % 8];
                if now >= ms + (next / 8) as u64 * 2000 {
                    let b = w.layout.music;
                    let px = |n: u32| (n * w.display.percent + 50) / 100;
                    dx::post_fixture(&w.host, g, px(b.x + b.w / 2), px(b.y + b.h / 2))?;
                    next += 1;
                }
            }
        }
        let mut changed = h.expanded(now) != previous;
        while let Some(event) = w.input.poll(&mut w.host, &w.keys)? {
            guard.check()?;
            if !active {
                continue;
            }
            match event {
                Event::Hover(Some(_)) => counts[0] += 1,
                Event::Press(_) => counts[1] += 1,
                Event::Activate(_) => counts[2] += 1,
                _ => {}
            }
            w.event((0, event), s, &mut h, now);
            changed = true;
        }
        if changed {
            update(ui, w, s, &d, &h, now)?;
            previous = h.expanded(now)
        }
        Input::wait(&w.host, Duration::from_millis(12))?;
    }
    let (m, drops) = dx::presentation_counts()?;
    let m = m.checked_sub(missed).ok_or("counter reset")?;
    let d = drops.checked_sub(dropped).ok_or("counter reset")?;
    writeln!(
        report,
        "active={active} ms={} hz={} missed={m} dropped={d} events={counts:?}",
        start.elapsed().as_millis(),
        mode.hz
    )?;
    if mode != dx::display_mode(&w.host)? || mode.hz != 120 {
        return Err("refresh changed".into());
    }
    if active && (counts[0] == 0 || counts[1] != 6 || counts[2] != 6) {
        return Err("no samples".into());
    }
    Ok((m, d))
}
pub fn run(material: bool) -> Result<()> {
    let dir = Path::new("material-proof");
    std::fs::create_dir_all(dir)?;
    let mut report = File::create(dir.join(if material {
        "materials.txt"
    } else {
        "timing.txt"
    }))?;
    writeln!(
        report,
        "INCOMPLETE until END. Synthetic fixtures, own-window WGC only."
    )?;
    let display = preview::display();
    let guard = Guard::start(display)?;
    let ui = if material {
        Ui::new_proof()?
    } else {
        Ui::new()?
    };
    let s = Settings::default();
    let mut d = Data::fixture(true);
    d.charging = false;
    d.playing = false;
    let h = Interaction::default();
    let y = display.preview_y(32);
    let mut bg = if material {
        None
    } else {
        Some(ui.host(Kind::Bar, &background(&ui, display.width, 0)?, 0, false)?)
    };
    if let Some(bg) = &mut bg {
        bg.place([0, y], 0., 0)?;
    }
    let (layout, node) = render(&ui, display.width, &s, &d, Time::SAMPLE, &h, 0)?;
    let node = if material {
        material_scene(&ui, 0, node)?
    } else {
        node
    };
    let mut w = Window::new(&ui, display, y, layout, node, false)?;
    guard.check()?;
    if let Some(bg) = &bg {
        bg.show_inactive()?;
    }
    w.host.show_inactive()?;
    guard.delay(&mut w, 450)?;
    if material {
        for (i, bgname) in ["bright", "dark", "text"].into_iter().enumerate() {
            guard.check()?;
            for (name, rgb, frosted) in [
                ("liquid", 0, false),
                ("ocean", 0x146ee6, false),
                ("rose", 0xf05a96, false),
                ("frosted", 0, true),
            ] {
                let mut pref = Settings {
                    looks: 0,
                    wallpaper: [0x90cdf6, 0x141739, 0xf2f3f5][i],
                    wash: rgb,
                    frosted,
                    ..Default::default()
                };
                pref.options.insert("bar_colour".into(), "glass".into());
                let (_, bar) = render(&ui, display.width, &pref, &d, Time::SAMPLE, &h, 0)?;
                w.host.set_tree(material_scene(&ui, i, bar)?)?;
                guard.delay(&mut w, 475)?;
                guard.save(&mut w, &dir.join(format!("{bgname}-{name}.png")))?;
                writeln!(report, "backdrop={bgname} material={name}")?;
            }
        }
        writeln!(report, "END count=12")?;
    } else {
        let baseline = sample(&ui, &mut w, &guard, &s, false, &mut report)?;
        guard.save(&mut w, &dir.join("static.png"))?;
        let active = sample(&ui, &mut w, &guard, &s, true, &mut report)?;
        let peek = Interaction {
            peek_until: 2000,
            ..Default::default()
        };
        update(&ui, &mut w, &s, &d, &peek, 0)?;
        guard.delay(&mut w, 500)?;
        guard.save(&mut w, &dir.join("animated.png"))?;
        writeln!(
            report,
            "END zero_extra={}",
            active.0 <= baseline.0 && active.1 <= baseline.1
        )?;
    }
    Ok(())
}
#[test]
fn synthetic_only() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut previous = None;
    for kind in 0..3 {
        let (_, node) = render(
            &ui,
            1280,
            &Settings::default(),
            &Data::fixture(true),
            Time::SAMPLE,
            &Interaction::default(),
            0,
        )?;
        let scene = material_scene(&ui, kind, node)?;
        let px = ui.offscreen(&scene, 100)?;
        assert_ne!(previous, Some(px[0]));
        previous = Some(px[0]);
        let host = ui.host(Kind::Bar, &scene, 100, false)?;
        assert!(!host.visible())
    }
    Ok(())
}

#[path = "island_check.rs"]
pub mod island_check;
#[path = "swatches.rs"]
pub mod swatches;
