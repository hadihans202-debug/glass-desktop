//! The laptop as data, in the closed pose.
//!
//! Outer size from ASUS's published 311 x 220 x 16 mm and a 14 inch 16:10 screen; touchpad and port lists from
//! reviews. Not measured, tune beside the real laptop: port positions along the edge, the strip's exact ends,
//! grille and vent shapes, every colour except the Eclipse Gray body.
use crate::{Part, Rgb, V3, sub, unit};
use std::{f32::consts::TAU, ops::Range, sync::OnceLock};

pub(crate) mod apart;

pub(crate) const WIDTH: f32 = 311.0;
pub(crate) const BASE_HEIGHT: f32 = 11.6;
pub(crate) const LID_HEIGHT: f32 = 4.5;
/// From the hinge axis to the base and to the lid: just more than the hinge's radius, so the three never touch and no
/// light shows between them.
pub(crate) const GAP: f32 = 4.1;
pub(crate) const HINGE: f32 = 4.0;
pub(crate) const FRONT: f32 = 216.0;
const MIDDLE: f32 = (GAP + FRONT) / 2.0;

const GREY: Rgb = [0x2e, 0x30, 0x34];
/// The sloped edges, a little brighter so the thin outline reads at a small size.
const EDGE: Rgb = [0x54, 0x57, 0x5e];
const DARK: Rgb = [0x1c, 0x1d, 0x20];
const KEY: Rgb = [0x17, 0x18, 0x1a];
const WELL: Rgb = [0x0e, 0x0f, 0x11];
const HOLE: Rgb = [0x08, 0x09, 0x0a];
const TRIM: Rgb = [0x84, 0x89, 0x92];
const PICTURE: Rgb = [0x3a, 0x55, 0x86];
const LIGHT: Rgb = [0xf2, 0xf5, 0xff];

const X: V3 = [1.0, 0.0, 0.0];
const Y: V3 = [0.0, 1.0, 0.0];
const Z: V3 = [0.0, 0.0, 1.0];
const LEFT: V3 = [-1.0, 0.0, 0.0];
const BACK: V3 = [0.0, 0.0, -1.0];

/// The three solid, convex pieces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    Base,
    Lid,
    Hinge,
}

/// A flat convex polygon, counter-clockwise seen from outside.
#[derive(Clone, Debug)]
pub struct Face {
    pub points: Range<usize>,
    pub normal: V3,
    pub colour: Rgb,
    pub part: Part,
    pub body: Body,
    pub glow: bool,
    /// Lies between base and lid: nothing to see when closed.
    pub shut: bool,
}

pub struct Mesh {
    pub points: Vec<V3>,
    /// Per body: its own faces, then what lies on them, lowest first.
    pub faces: Vec<Face>,
    /// The middle of each part, by `Part as usize`.
    pub anchors: [(Body, V3); Part::ALL.len()],
}

pub fn mesh() -> &'static Mesh {
    static MESH: OnceLock<Mesh> = OnceLock::new();
    MESH.get_or_init(build)
}

/// A face's own flat coordinates: its middle, and its right and up seen from outside.
struct Plane(Body, V3, V3, V3);

impl Mesh {
    fn face(
        &mut self,
        body: Body,
        part: Part,
        colour: Rgb,
        glow: bool,
        outline: impl IntoIterator<Item = V3>,
    ) {
        let start = self.points.len();
        self.points.extend(outline);
        let p = &self.points[start..];
        let (a, b) = (sub(p[1], p[0]), sub(p[2], p[0]));
        let normal = unit([
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]);
        let shut = match body {
            Body::Base => normal[1] > 0.99,
            Body::Lid => normal[1] < -0.99,
            Body::Hinge => false,
        };
        self.faces.push(Face {
            points: start..self.points.len(),
            normal,
            colour,
            part,
            body,
            glow,
            shut,
        });
    }

    /// A rounded slab with a small slope along its top and bottom edge.
    fn slab(&mut self, body: Body, part: Part, bottom: f32, top: f32, slope: f32) {
        let ring = |y: f32, inset: f32| {
            let (w, d) = (WIDTH - 2.0 * inset, FRONT - GAP - 2.0 * inset);
            rounded(w, d, 8.0 - inset, 4)
                .into_iter()
                .map(move |[x, z]| [x, y, MIDDLE - z])
                .collect::<Vec<_>>()
        };
        let rings = [
            ring(bottom, slope),
            ring(bottom + slope, 0.0),
            ring(top - slope, 0.0),
            ring(top, slope),
        ];
        for (pair, colour) in rings.windows(2).zip([EDGE, GREY, EDGE]) {
            for i in 0..pair[0].len() {
                let next = (i + 1) % pair[0].len();
                let side = [pair[0][i], pair[0][next], pair[1][next], pair[1][i]];
                self.face(body, part, colour, false, side);
            }
        }
        self.face(body, part, GREY, false, rings[0].iter().rev().copied());
        self.face(body, part, GREY, false, rings[3].iter().copied());
    }

    /// A rounded rectangle lying on a plane; `at` is its middle.
    fn plate(
        &mut self,
        Plane(body, o, u, v): &Plane,
        part: Part,
        colour: Rgb,
        at: [f32; 2],
        [w, h]: [f32; 2],
        radius: f32,
    ) {
        let corner = if radius > 0.0 { 3 } else { 0 };
        let points = rounded(w, h, radius, corner)
            .into_iter()
            .map(|[a, b]| [0, 1, 2].map(|i| o[i] + u[i] * (at[0] + a) + v[i] * (at[1] + b)));
        let glow = colour == PICTURE || colour == LIGHT;
        self.face(*body, part, colour, glow, points);
    }
}

/// Counter-clockwise, `steps` short edges for each corner.
fn rounded(w: f32, h: f32, radius: f32, steps: usize) -> Vec<[f32; 2]> {
    let (x, y) = (w / 2.0 - radius, h / 2.0 - radius);
    let mut points = Vec::with_capacity(4 * (steps + 1));
    for (quarter, [cx, cy]) in [[x, y], [-x, y], [-x, -y], [x, -y]].into_iter().enumerate() {
        for step in 0..=steps {
            let turn = quarter as f32 + step as f32 / steps.max(1) as f32;
            let (sin, cos) = (turn * TAU / 4.0).sin_cos();
            points.push([cx + radius * cos, cy + radius * sin]);
        }
    }
    // A circle's quarters end where the next one begins.
    points.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < 1.0e-3);
    let (first, last) = (points[0], points[points.len() - 1]);
    if (first[0] - last[0]).hypot(first[1] - last[1]) < 1.0e-3 {
        points.pop();
    }
    points
}

fn build() -> Mesh {
    let mut m = Mesh {
        points: Vec::new(),
        faces: Vec::new(),
        anchors: [(Body::Base, [0.0; 3]); Part::ALL.len()],
    };
    base(&mut m);
    lid(&mut m);
    hinge(&mut m);
    for part in Part::ALL {
        // The biggest face of the part stands for all of it.
        let area = |face: &&Face| {
            let p = &m.points[face.points.clone()];
            (0..3)
                .map(|i| {
                    let along = p.iter().map(|p| p[i]);
                    along.clone().fold(f32::MIN, f32::max) - along.fold(f32::MAX, f32::min)
                })
                .sum::<f32>()
        };
        let face = m
            .faces
            .iter()
            .filter(|face| face.part == part)
            .max_by(|a, b| area(a).total_cmp(&area(b)));
        if let Some(face) = face {
            let p = &m.points[face.points.clone()];
            let middle = [0, 1, 2].map(|i| p.iter().map(|p| p[i]).sum::<f32>() / p.len() as f32);
            m.anchors[part as usize] = (face.body, middle);
        }
    }
    m
}

fn base(m: &mut Mesh) {
    m.slab(Body::Base, Part::Base, -BASE_HEIGHT, 0.0, 0.8);
    deck(m);
    under(m);
}

/// The keyboard, the touchpad, the ports and the exhaust slots.
fn deck(m: &mut Mesh) {
    keyboard(m);
    let deck = Plane(Body::Base, [0.0, 0.0, 169.0], X, BACK);
    m.plate(&deck, Part::Touchpad, EDGE, [0.0, 0.0], [128.0, 81.0], 5.0);
    m.plate(&deck, Part::Touchpad, GREY, [0.0, 0.0], [127.0, 80.0], 4.5);

    // Back to front, as reviews list them; `at` is the distance from the hinge.
    let left = Plane(Body::Base, [-WIDTH / 2.0, -BASE_HEIGHT / 2.0, 0.0], Z, Y);
    let right = Plane(Body::Base, [WIDTH / 2.0, -BASE_HEIGHT / 2.0, 0.0], BACK, Y);
    for (part, at, size, radius) in [
        (Part::Power, 28.0, [11.0, 4.6], 1.2),
        (Part::Hdmi, 50.0, [15.0, 5.4], 1.2),
        (Part::LeftUsbC, 70.0, [9.0, 3.2], 1.6),
        (Part::LeftUsbA, 89.0, [13.2, 5.4], 0.0),
        (Part::Audio, 106.0, [4.4, 4.4], 2.2),
    ] {
        port(m, &left, part, at, size, radius);
    }
    for (part, at, size, radius) in [
        (Part::RightUsbA, 44.0, [13.2, 5.4], 0.0),
        (Part::RightUsbC, 64.0, [9.0, 3.2], 1.6),
        (Part::MicroSd, 84.0, [12.6, 1.8], 0.4),
    ] {
        port(m, &right, part, -at, size, radius);
    }

    let rear = Plane(Body::Base, [0.0, -7.4, GAP], LEFT, Y);
    m.plate(&rear, Part::Vents, DARK, [0.0, 0.0], [236.0, 5.0], 1.0);
    for i in 0..18 {
        let at = (i as f32 - 8.5) * 13.0;
        m.plate(&rear, Part::Vents, HOLE, [at, 0.0], [10.0, 3.6], 0.0);
    }
}

/// The fan intakes in the underside.
fn under(m: &mut Mesh) {
    let under = Plane(Body::Base, [0.0, -BASE_HEIGHT, 62.0], X, Z);
    for side in [-1.0, 1.0] {
        let at = side * 82.0;
        m.plate(&under, Part::Fans, DARK, [at, 0.0], [104.0, 56.0], 8.0);
        for i in 0..6 {
            let row = (i as f32 - 2.5) * 8.0;
            m.plate(&under, Part::Fans, HOLE, [at, row], [90.0, 4.0], 0.0);
        }
    }
}

fn port(m: &mut Mesh, side: &Plane, part: Part, at: f32, [w, h]: [f32; 2], radius: f32) {
    let rim = if radius > 0.0 { radius + 0.7 } else { 0.0 };
    m.plate(side, part, TRIM, [at, 0.0], [w + 1.4, h + 1.4], rim);
    m.plate(side, part, HOLE, [at, 0.0], [w, h], radius);
}

/// Flat keys in a dark well: raised ones would go through the closed lid.
fn keyboard(m: &mut Mesh) {
    const PITCH: [f32; 2] = [15.3, 14.0];
    // Key widths per row, in keys; every row is 15 wide.
    const ROWS: [&[f32]; 6] = [
        &[1.0; 15],
        &[1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 2.],
        &[1.5, 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1.5],
        &[1.75, 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 2.25],
        &[2.25, 1., 1., 1., 1., 1., 1., 1., 1., 1., 1., 2.75],
        &[1.25, 1., 1., 1., 5.5, 1., 1.25],
    ];
    let deck = Plane(Body::Base, [0.0, 0.0, 80.0], X, BACK);
    m.plate(&deck, Part::Keyboard, WELL, [0.0, 0.0], [233.0, 87.0], 4.0);
    let mut key = |x: f32, y: f32, w: f32, h: f32| {
        let at = [
            (x + w / 2.0 - 7.5) * PITCH[0],
            (3.0 - y - h / 2.0) * PITCH[1],
        ];
        let size = [w * PITCH[0] - 1.8, h * PITCH[1] - 1.8];
        m.plate(&deck, Part::Keyboard, KEY, at, size, 0.0);
    };
    for (row, widths) in ROWS.iter().enumerate() {
        let mut x = 0.0;
        for &w in *widths {
            key(x, row as f32, w, 1.0);
            x += w;
        }
    }
    for (x, y) in [(12.0, 5.5), (13.0, 5.0), (13.0, 5.5), (14.0, 5.5)] {
        key(x, y, 1.0, 0.5);
    }
    // Four extra keys above the left side, the power key above the right.
    for i in 0..4 {
        key(i as f32, -0.95, 1.0, 0.6);
    }
    key(14.0, -1.1, 1.0, 0.8);
    for side in [-1.0, 1.0] {
        let at = [side * 136.0, 0.0];
        m.plate(&deck, Part::Speakers, DARK, at, [22.0, 87.0], 3.0);
    }
}

/// The corners of the screen's picture on the closed lid: top left, top right, bottom right,
/// bottom left as seen on the open laptop.
pub(crate) const SCREEN: [V3; 4] = [
    [-150.8, 0.0, 113.0 + 94.25],
    [150.8, 0.0, 113.0 + 94.25],
    [150.8, 0.0, 113.0 - 94.25],
    [-150.8, 0.0, 113.0 - 94.25],
];

fn lid(m: &mut Mesh) {
    m.slab(Body::Lid, Part::Lid, 0.0, LID_HEIGHT, 0.6);
    let inner = Plane(Body::Lid, [0.0, 0.0, MIDDLE], X, Z);
    m.plate(&inner, Part::Bezel, WELL, [0.0, 0.0], [308.0, 208.0], 6.5);
    // 14 inch 16:10, a little nearer to the top edge.
    let up = 113.0 - MIDDLE;
    m.plate(
        &inner,
        Part::Screen,
        PICTURE,
        [0.0, up],
        [301.6, 188.5],
        4.0,
    );
    m.plate(&inner, Part::Bezel, DARK, [0.0, 101.0], [2.6, 2.6], 1.3);

    // The light strip, from low left to top right of the closed lid. Turned half round it is the same line, so it also
    // reads that way from behind the open lid.
    let along = unit([210.0, 0.0, -178.0]);
    let across = [along[2], 0.0, -along[0]];
    let strip = Plane(Body::Lid, [0.0, LID_HEIGHT, MIDDLE], along, across);
    m.plate(&strip, Part::LidStrip, WELL, [0.0, 0.0], [262.0, 6.5], 3.0);
    for i in 0..7 {
        let at = [(i as f32 - 3.0) * 36.0, 0.0];
        m.plate(&strip, Part::LidStrip, LIGHT, at, [33.0, 2.6], 0.0);
    }
}

fn hinge(m: &mut Mesh) {
    const SIDES: usize = 24;
    let end = WIDTH * 0.35;
    let ring = |x: f32| {
        (0..SIDES).map(move |i| {
            let (sin, cos) = (i as f32 / SIDES as f32 * TAU).sin_cos();
            [x, HINGE * cos, HINGE * sin]
        })
    };
    let (left, right): (Vec<_>, Vec<_>) = (ring(-end).collect(), ring(end).collect());
    for i in 0..SIDES {
        let next = (i + 1) % SIDES;
        let side = [left[i], left[next], right[next], right[i]];
        m.face(Body::Hinge, Part::Hinge, DARK, false, side);
    }
    m.face(Body::Hinge, Part::Hinge, DARK, false, right);
    m.face(
        Body::Hinge,
        Part::Hinge,
        DARK,
        false,
        left.into_iter().rev(),
    );
}
