use glass_ui::*;
use std::{error::Error, path::PathBuf};
fn main() -> Result<(), Box<dyn Error>> {
    let mode = std::env::args()
        .nth(1)
        .ok_or("choose --offscreen or --live")?;
    let live = match mode.as_str() {
        "--offscreen" => false,
        "--live" => true,
        _ => return Err("unknown mode".into()),
    };
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ui");
    std::fs::create_dir_all(&out)?;
    let ui = Ui::new()?;
    let digits = |t: &str| ui.label(t, 18., 500, 140, true, u32::MAX);
    assert_eq!(digits("11:11")?.size(), digits("88:88")?.size());
    assert!(
        ui.label("This long title must trim", 22., 500, 60, false, u32::MAX)?
            .size()
            .0
            <= 60
    );
    for kind in [Kind::Bar, Kind::Popup, Kind::Panel, Kind::Overlay] {
        let tree = diagnostics::plate(&ui, kind)?;
        for scale in [100, 125, 150, 200] {
            if live && scale != 200 {
                continue;
            }
            let mut host = ui.host(kind, &tree, scale, live)?;
            if host.visible() {
                return Err("unexpected visible host".into());
            }
            if live {
                host.preview()?;
                println!("{kind:?} closed without activation");
                continue;
            }
            assert!(host.layer(7).is_err());
            let pixels = host.pixels()?;
            let (w, h) = (192 * scale as usize / 100, 48 * scale as usize / 100);
            let at = |x: usize, y: usize| {
                let i = (x * scale as usize / 100 + y * scale as usize / 100 * w) * 4;
                &pixels[i..i + 4]
            };
            assert_eq!(pixels.len(), 4 * w * h);
            assert_eq!(at(0, 0)[3], 0);
            let cx = tree.children()[1].origin().0 as usize + 12;
            assert_eq!(at(cx, 24), [70, 52, 18, 255]);
            assert_eq!(at(cx - 8, 24), [177, 214, 53, 255]);
            assert!((152..=154).contains(&at(180, 24)[3]));
            let ink = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(i, p)| {
                    i % w > w / 4
                        && i % w < w * 9 / 10
                        && i / w > h / 5
                        && i / w < h * 4 / 5
                        && p[..3].iter().all(|&v| v > 220)
                })
                .count();
            assert!(ink > 50);

            let first = host.layer(1)?.clone();
            host.replace(
                5,
                Node::leaf(
                    8,
                    8,
                    Paint::Image {
                        width: 1,
                        height: 1,
                        bgra: vec![20, 40, 60, 255].into(),
                    },
                )?,
            )?;
            assert_eq!(first, *host.layer(1)?);
            std::fs::write(out.join(format!("{kind:?}-{scale}.bgra")), pixels)?;
            println!("{kind:?} {scale}% {w}x{h} text pixels {ink}");
        }
    }
    Ok(())
}
