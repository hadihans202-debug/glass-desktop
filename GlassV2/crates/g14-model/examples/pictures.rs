//! Writes `pictures/laptop.svg` in this crate: the laptop from three sides, to judge the shape without a window.
use g14_model::{View, frame};
use std::fmt::Write;

fn main() -> std::io::Result<()> {
    const SIZE: f32 = 520.0;
    let mut svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {} {SIZE}'><rect width='100%' height='100%' fill='#dfe3ea'/>",
        SIZE * 3.0
    );
    for (i, (yaw, pitch, lid)) in [(32.0, 22.0, 110.0), (0.0, 62.0, 0.0), (205.0, 14.0, 100.0)]
        .into_iter()
        .enumerate()
    {
        let view = View {
            yaw,
            pitch,
            lid,
            zoom: 1.35,
            width: SIZE,
            height: SIZE,
        };
        let picture = frame(&view);
        let _ = write!(svg, "<g transform='translate({} 0)'>", i as f32 * SIZE);
        for poly in &picture.polys {
            let [r, g, b] = poly.colour;
            // The thin line in the same colour closes the hairlines between neighbouring faces.
            let _ = write!(
                svg,
                "<polygon fill='rgb({r},{g},{b})' stroke='rgb({r},{g},{b})' stroke-width='.4' points='"
            );
            for [x, y] in picture.points(poly) {
                let _ = write!(svg, "{x:.1},{y:.1} ");
            }
            svg.push_str("'/>");
        }
        svg.push_str("</g>");
    }
    svg.push_str("</svg>");
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("pictures");
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("laptop.svg"), svg)
}
