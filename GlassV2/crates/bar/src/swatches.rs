//! Small synthetic swatches. No desktop capture or live settings.
use super::*;
const PALETTE: [&str; 11] = [
    "clear",
    "frost",
    "graphite",
    "ocean",
    "teal",
    "mint",
    "lavender",
    "rose",
    "sunset",
    "ruby",
    "wallpaper",
];
const CELL: u32 = 68;
use glass_core::hue;
fn strip(bg: u32, frosted: bool, text: Option<&Ui>) -> Result<(Node, Vec<(u32, u32)>)> {
    let width = CELL * PALETTE.len() as u32;
    let mut nodes = vec![(
        0,
        0,
        Node::leaf(
            width,
            36,
            Paint::Rect {
                argb: 0xff000000 | bg,
                radius: 0.,
                border: None,
            },
        )?
        .keyed(9010),
    )];
    if let Some(ui) = text {
        nodes[0].2 = background(ui, width, 2)?;
    }
    let mut colors = Vec::new();
    for (i, name) in PALETTE.iter().enumerate() {
        let mut s = Settings {
            looks: 0,
            wallpaper: bg,
            frosted,
            wash: config::color(name),
            ..Default::default()
        };
        s.options.insert(
            "bar_colour".into(),
            if *name == "wallpaper" {
                "wallpaper"
            } else {
                "glass"
            }
            .into(),
        );
        let (argb, ink) = draw::auto_tone(&s).ok_or("no tone")?;
        let wash = s.bar_wash();
        let node = Node::leaf(
            CELL - 8,
            26,
            Paint::Rect {
                argb,
                radius: 13.,
                border: None,
            },
        )?
        .keyed(9100 + i)
        .material(glass_ui::Material {
            wash,
            frosted,
            ..Default::default()
        });
        // As the bar's own plate: a colour picked by name keeps its strength.
        let node = if wash != 0 && *name != "wallpaper" {
            node.colour_fill()
        } else {
            node
        };
        nodes.push((i as u32 * CELL + 4, 5, node));
        colors.push((wash, ink));
    }
    Ok((
        Node::leaf(width, 36, Paint::Empty)?
            .keyed(9000)
            .transparent()
            .with_children(nodes)?,
        colors,
    ))
}
pub fn run() -> Result<()> {
    let display = preview::display();
    let guard = Guard::start(display)?;
    let ui = Ui::new_proof()?;
    let mut log = File::create("swatches.txt")?;
    writeln!(log, "INCOMPLETE until END")?;
    let mut ok = true;
    let mut detail = [0.; 2];
    for (name, bg) in [
        ("sky", 0x90cdf6),
        ("night", 0x141739),
        ("paper", 0xf2f3f5),
        ("peach", 0xfad2bf),
        ("text", 0xf2f3f5),
    ] {
        for frosted in [false, true] {
            guard.check()?;
            let (node, colors) = strip(bg, frosted, (name == "text").then_some(&ui))?;
            let mut host = ui.host(Kind::Bar, &node, 0, false)?;
            host.place([0, display.preview_y(36)], 0., 0)?;
            host.show_inactive()?;
            let wait = |ms| -> Result<()> {
                let start = Instant::now();
                while start.elapsed().as_millis() < ms {
                    guard.check()?;
                    Input::pump(&mut [])?;
                    Input::wait(&host, Duration::from_millis(10))?;
                }
                Ok(())
            };
            wait(300)?;
            let mut capture = dx::Observer::new(&host)?;
            let mut samples = Vec::new();
            let path = format!("{name}-{frosted}.png");
            for _ in 0..40 {
                wait(15)?;
                if capture.inspect_bar(Path::new(&path), |width, height, bytes| {
                    if name == "text" {
                        detail[usize::from(frosted)] =
                            laplacian(width as usize, height as usize, bytes);
                    }
                    for i in 0..colors.len() {
                        let x = width as usize * (2 * i + 1) / (colors.len() * 2);
                        let pos = 4 * (height as usize / 2 * width as usize + x);
                        if let Some(px) = bytes.get(pos..pos + 4).and_then(|b| b.try_into().ok()) {
                            samples.push(u32::from_le_bytes(px) & 0xffffff);
                        }
                    }
                })? {
                    break;
                }
            }
            if samples.len() != colors.len() {
                return Err("capture stalled".into());
            }
            if name == "text" {
                continue;
            }
            for ((key, (wash, ink)), sample) in PALETTE.iter().zip(colors).zip(samples) {
                let (h, c) = hue(sample);
                let (target, source) = hue(wash);
                let diff = 180. - ((h - target).abs() - 180.).abs();
                let fg = config::luminance(ink) + 0.05;
                let ground = config::luminance(sample) + 0.05;
                let contrast = fg.max(ground) / fg.min(ground);
                // Near-grey wallpaper has no stable hue. Check that it stays neutral.
                let palette_ok = if *key == "clear" {
                    true
                } else if *key == "wallpaper" && source < 8 {
                    c < 8
                } else {
                    diff <= 20. && c >= 24
                };
                let pass = contrast >= 4.5
                    && palette_ok
                    && (name != "night" || config::luminance(sample) >= config::luminance(bg));
                writeln!(
                    log,
                    "{name} frost={frosted} {key} rgb={sample:06x} hue_error={diff:.1} chroma={c} contrast={contrast:.2} pass={pass}"
                )?;
                ok &= pass;
            }
        }
    }
    let [liquid, frost] = detail;
    ok &= liquid > 0. && frost < liquid * 0.5;
    writeln!(
        log,
        "text_laplacian_variance liquid={liquid:.5} frost={frost:.5}"
    )?;
    writeln!(log, "END passed={ok}")?;
    if !ok {
        return Err("swatch mismatch".into());
    }
    Ok(())
}

// Exclude foreground edges and sample only the clear centres over synthetic text.
// Use a two-DIP stride to keep compositor quantization noise below the text signal.
fn laplacian(width: usize, height: usize, pixels: &[u8]) -> f64 {
    let n = PALETTE.len();
    if width < 60 * n || height < 32 || pixels.len() != width * height * 4 {
        return f64::NAN;
    }
    let step = (height / 18).max(1);
    let luma = |x: usize, y: usize| {
        let j = (y * width + x) * 4;
        (f64::from(pixels[j]) + 2. * f64::from(pixels[j + 1]) + f64::from(pixels[j + 2])) / 4.
    };
    let (mut sum, mut squares, mut count) = (0., 0., 0.);
    for i in 0..n {
        let center = width * (2 * i + 1) / (2 * n);
        let radius = width / (5 * n);
        for y in height / 3..2 * height / 3 {
            for x in center - radius..center + radius {
                let v =
                    luma(x + step, y) + luma(x - step, y) + luma(x, y + step) + luma(x, y - step)
                        - 4. * luma(x, y);
                sum += v;
                squares += v * v;
                count += 1.;
            }
        }
    }
    squares / count - (sum / count).powi(2)
}
#[test]
fn detail_ignores_flat_color() {
    let width = PALETTE.len() * 68;
    let mut buf = vec![90; 4 * width * 36];
    assert_eq!(laplacian(width, 36, &buf), 0.);
    for y in 0..36 {
        for x in (1..width).step_by(5) {
            buf[4 * (y * width + x) + 1] = 255;
        }
    }
    assert!(laplacian(width, 36, &buf) > 100.);
}
