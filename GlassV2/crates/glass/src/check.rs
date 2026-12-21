use crate::Result;
use glass_ui::{diagnostics::*, *};
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
};

fn centered(outer: u32, start: u32, size: u32) -> bool {
    start > 0 && start + size < outer && start.abs_diff(outer - start - size) <= 1
}
fn check(ui: &Ui, kind: Kind, name: &str, scale: u32, dir: Option<&Path>) -> Result<()> {
    let tree = match name {
        "Motion" => layout(ui)?,
        "Controls" => controls(ui, true)?,
        _ => plate(ui, kind)?,
    };
    validate(&tree)?;
    let (w, h) = tree.size();
    let content = &tree.children()[1];
    let (x, y) = content.origin();
    let (cw, ch) = content.size();
    if name == "Controls" || name == "Motion" {
        for row in content.children() {
            if row.origin().0 < 16
                || row.origin().1 < 16
                || row.origin().1 + row.size().1 > h - 16
                || row.origin().0 + row.size().0 > w - 16
            {
                return Err("panel edge".into());
            }
        }
    } else if !centered(w, x, cw) || !centered(h, y, ch) {
        return Err("padding".into());
    }
    let host = ui.host(kind, &tree, scale, false)?;
    let pixels = host.pixels()?;
    let (w, h) = ((w * scale + 50) / 100, (h * scale + 50) / 100);
    if host.visible()
        || pixels.len() != (4 * w * h) as usize
        || pixels[3] != 0
        || pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[..3].iter().all(|&c| c > 210))
            .count()
            < 20
    {
        return Err("render".into());
    }
    if let Some(dir) = dir {
        png(&dir.join(format!("{name}-{scale}.png")), w, h, pixels)?
    }
    Ok(())
}
pub fn run(dir: Option<&Path>) -> Result<()> {
    let mut report = match dir {
        Some(d) => {
            fs::create_dir_all(d)?;
            None
        }
        None => Some(File::create("v2-check.txt")?),
    };
    let ui = Ui::new()?;
    let fade = Motion::resolve(
        Preset::Default,
        "test",
        |k| (k == "reduce_motion").then_some("1"),
        true,
        false,
        false,
    )
    .fade;
    let mut passed = fade
        && validate(&ui.label("Deliberately clipped", 18., 500, 12, false, u32::MAX)?).is_err()
        && !centered(48, 0, 48)
        && !centered(48, 10, 24);
    if let Some(f) = &mut report {
        writeln!(
            f,
            "negative fixtures + reduce motion {}",
            if passed { "PASS" } else { "FAIL" }
        )?
    }
    for (kind, name) in [
        (Kind::Bar, "Bar"),
        (Kind::Popup, "Popup"),
        (Kind::Panel, "Panel"),
        (Kind::Overlay, "Overlay"),
        (Kind::Panel, "Controls"),
        (Kind::Panel, "Motion"),
    ] {
        for scale in [100, 125, 150, 200] {
            let ok = check(&ui, kind, name, scale, dir).is_ok();
            if let Some(f) = &mut report {
                writeln!(f, "{name} {scale} {}", if ok { "PASS" } else { "FAIL" })?
            }
            passed &= ok;
        }
    }
    if !passed {
        return Err("validation failed".into());
    }
    Ok(())
}
#[test]
fn padding() {
    assert!(centered(48, 12, 24));
    assert!(centered(49, 12, 24));
    assert!(!centered(50, 12, 24));
    assert!(!centered(48, 0, 48));
}
