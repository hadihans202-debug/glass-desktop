//! The 3D laptop of About This Laptop: our own drawing of a 2024 Zephyrus G14 made of plain boxes, slabs and
//! polygons. No logo, no text, no picture files.
//!
//! [`frame`] turns a [`View`] into filled polygons in draw order.
//!
//! Model space is in millimetres: x to the right, y up, z towards the person typing. The hinge axis is the x axis
//! and the deck is the plane y = 0.
#![forbid(unsafe_code)]
pub mod lid;
mod mesh;
pub mod pixels;
pub mod slash;
#[cfg(test)]
mod tests;

pub use mesh::{
    Body, Face, Mesh,
    apart::{Apart, Piece, apart},
    mesh,
};

pub type Rgb = [u8; 3];
type V3 = [f32; 3];

/// Looking from below (the fan intakes) to nearly straight down.
pub const PITCH: (f32, f32) = (-30.0, 80.0);
/// Closed to as far as the hinge goes.
pub const LID: (f32, f32) = (0.0, 135.0);
pub const ZOOM: (f32, f32) = (0.1, 4.0);

/// What the camera turns around, chosen between the closed and the open laptop.
const PIVOT: V3 = [0.0, 60.0, 75.0];
const DISTANCE: f32 = 1100.0;
/// Radius of a ball around the pivot that holds the laptop at every lid angle.
const REACH: f32 = 300.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Part {
    Base,
    Lid,
    Hinge,
    Bezel,
    Screen,
    Keyboard,
    Touchpad,
    Speakers,
    /// The exhaust slots in the back edge.
    Vents,
    /// The two fan intakes underneath.
    Fans,
    LidStrip,
    Power,
    Hdmi,
    LeftUsbC,
    LeftUsbA,
    Audio,
    RightUsbA,
    RightUsbC,
    MicroSd,
}

impl Part {
    pub const ALL: [Self; 19] = [
        Self::Base,
        Self::Lid,
        Self::Hinge,
        Self::Bezel,
        Self::Screen,
        Self::Keyboard,
        Self::Touchpad,
        Self::Speakers,
        Self::Vents,
        Self::Fans,
        Self::LidStrip,
        Self::Power,
        Self::Hdmi,
        Self::LeftUsbC,
        Self::LeftUsbA,
        Self::Audio,
        Self::RightUsbA,
        Self::RightUsbC,
        Self::MicroSd,
    ];
    pub const PORTS: [Self; 8] = [
        Self::Power,
        Self::Hdmi,
        Self::LeftUsbC,
        Self::LeftUsbA,
        Self::Audio,
        Self::RightUsbA,
        Self::RightUsbC,
        Self::MicroSd,
    ];
}

/// Angles in degrees, sizes in whatever unit the caller draws in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// 0 is the front. Any value: it turns round and round. Growing turns the front to the right, as a drag to the
    /// right does, and brings the left ports into sight.
    pub yaw: f32,
    /// 0 is level, growing looks down from higher. Kept within [`PITCH`].
    pub pitch: f32,
    /// 0 is closed. Kept within [`LID`].
    pub lid: f32,
    /// 1 fits the box at every allowed angle. Kept within [`ZOOM`]. See the `stage_zoom` test for the About stage.
    pub zoom: f32,
    pub width: f32,
    pub height: f32,
}

/// One filled convex polygon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Poly {
    start: u32,
    end: u32,
    pub colour: Rgb,
    pub part: Part,
    /// Gives its own light (the picture area, the lid's light segments): the colour is unshaded and is the one to
    /// replace when the light is off or tinted.
    pub glow: bool,
}

/// One picture: draw `polys` in order, later ones on top.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub polys: Vec<Poly>,
    points: Vec<[f32; 2]>,
    anchors: [[f32; 2]; Part::ALL.len()],
    screen: [[f32; 2]; 4],
}

impl Frame {
    /// Where the screen is drawn: its polygon's place in `polys`, and the four corners of the
    /// picture it shows (top left, top right, bottom right, bottom left). None from behind.
    pub fn screen(&self) -> Option<(usize, [[f32; 2]; 4])> {
        let at = self.polys.iter().position(|p| p.part == Part::Screen)?;
        Some((at, self.screen))
    }

    pub fn points(&self, poly: &Poly) -> &[[f32; 2]] {
        &self.points[poly.start as usize..poly.end as usize]
    }

    /// The middle of a part, for a glow or a label line. It is given for hidden parts too: see [`Frame::visible`].
    pub fn anchor(&self, part: Part) -> [f32; 2] {
        self.anchors[part as usize]
    }

    /// Whether the middle of the part can be seen. Not meant for `Base`, `Lid` and `Bezel`, whose middles lie under the
    /// keyboard, the light strip and the screen, nor for the round `Hinge`, where it follows one narrow side.
    pub fn visible(&self, part: Part) -> bool {
        self.top(self.anchor(part)) == Some(part)
    }

    /// The part under a point.
    fn top(&self, point: [f32; 2]) -> Option<Part> {
        self.at(point).map(|i| self.polys[i].part)
    }

    /// The polygon under a point.
    fn at(&self, point: [f32; 2]) -> Option<usize> {
        self.polys
            .iter()
            .rposition(|poly| inside(self.points(poly), point))
    }
}

fn inside(points: &[[f32; 2]], [x, y]: [f32; 2]) -> bool {
    let (mut left, mut right) = (false, false);
    let mut from = points[points.len() - 1];
    for &to in points {
        let turn = (to[0] - from[0]) * (y - from[1]) - (to[1] - from[1]) * (x - from[0]);
        left |= turn > 0.0;
        right |= turn < 0.0;
        from = to;
    }
    left != right
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn unit(a: V3) -> V3 {
    let length = dot(a, a).sqrt();
    a.map(|v| v / length)
}
/// Turns something of the closed lid with the hinge. (sin, cos) of the lid angle.
fn open([x, y, z]: V3, (sin, cos): (f32, f32)) -> V3 {
    [x, z * sin + y * cos, z * cos - y * sin]
}

/// Where the viewer stands: `right`, `up` and `back` (towards the viewer) in model space.
struct Camera {
    eye: V3,
    right: V3,
    up: V3,
    back: V3,
    scale: f32,
    centre: [f32; 2],
    lid: (f32, f32),
    half_lid: (f32, f32),
}

fn clamp(value: f32, (low, high): (f32, f32)) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        low.max(0.0)
    }
}

impl Camera {
    fn new(view: &View) -> Self {
        let yaw = if view.yaw.is_finite() { view.yaw } else { 0.0 };
        let (sy, cy) = yaw.rem_euclid(360.0).to_radians().sin_cos();
        let (sp, cp) = clamp(view.pitch, PITCH).to_radians().sin_cos();
        let lid = clamp(view.lid, LID).to_radians();
        let [width, height] = [view.width, view.height].map(|v| clamp(v, (0.0, 1.0e5)));
        let back = [-sy * cp, sp, cy * cp];
        Self {
            eye: [0, 1, 2].map(|i| PIVOT[i] + DISTANCE * back[i]),
            right: [cy, 0.0, sy],
            up: [sp * sy, cp, -sp * cy],
            back,
            scale: clamp(view.zoom, ZOOM) * width.min(height) / 2.0
                * (DISTANCE * DISTANCE - REACH * REACH).sqrt()
                / REACH,
            centre: [width / 2.0, height / 2.0],
            lid: lid.sin_cos(),
            half_lid: (lid / 2.0).sin_cos(),
        }
    }

    fn project(&self, point: V3) -> [f32; 2] {
        let p = sub(point, PIVOT);
        // Every point is within REACH of the pivot, so this never comes near zero.
        let k = self.scale / (DISTANCE - dot(p, self.back));
        [
            self.centre[0] + k * dot(p, self.right),
            self.centre[1] - k * dot(p, self.up),
        ]
    }

    /// The three bodies from far to near.
    ///
    /// Each pair has a plane between it: z = GAP (base, hinge), the same plane turned with the lid (lid, hinge), and
    /// the plane halfway into the lid's opening (base, lid). Of two bodies, the one on the eye's side is nearer. The
    /// halfway plane mirrors the other two onto each other, so the three answers can never form a circle.
    ///
    /// The model apart: the base is `down` lower and the lid with its hinge `up` higher. The halfway plane still holds.
    /// (With that, the answers can form a circle only once the hinge is clear above the base: then the base is first.)
    fn order(&self, down: f32, up: f32) -> [Body; 3] {
        let [_, y, z] = self.eye;
        let lid_z = z * self.lid.1 + (y - up) * self.lid.0;
        let y = y + down;
        let (first, last) = if y * self.half_lid.1 > z * self.half_lid.0 {
            (Body::Base, Body::Lid)
        } else {
            (Body::Lid, Body::Base)
        };
        match (z > mesh::GAP, lid_z > mesh::GAP) {
            (true, true) => [Body::Hinge, first, last],
            (false, false) => [first, last, Body::Hinge],
            (true, false) if first == Body::Base => [first, last, Body::Hinge],
            _ => [first, Body::Hinge, last],
        }
    }

    /// Where something of the closed laptop is with the lid as it stands.
    fn placed(&self, body: Body, v: V3) -> V3 {
        match body {
            Body::Lid => open(v, self.lid),
            _ => v,
        }
    }

    /// Adds a face, `lift` higher than its place, unless it looks away.
    fn draw(
        &self,
        mesh: &Mesh,
        face: &Face,
        lift: f32,
        points: &mut Vec<[f32; 2]>,
        polys: &mut Vec<Poly>,
    ) {
        let outline = &mesh.points[face.points.clone()];
        let at = |p| {
            let [x, y, z] = self.placed(face.body, p);
            [x, y + lift, z]
        };
        let normal = self.placed(face.body, face.normal);
        let to_eye = sub(self.eye, at(outline[0]));
        if dot(normal, to_eye) <= 0.0 {
            return;
        }
        let start = points.len() as u32;
        points.extend(outline.iter().map(|&p| self.project(at(p))));
        polys.push(Poly {
            start,
            end: points.len() as u32,
            colour: if face.glow {
                face.colour
            } else {
                self.shade(face.colour, normal, to_eye)
            },
            part: face.part,
            glow: face.glow,
        });
    }

    /// One light from the viewer's upper left, a soft shine, and a brighter rim on faces that turn away.
    fn shade(&self, colour: Rgb, normal: V3, to_eye: V3) -> Rgb {
        let world = |[x, y, z]: V3| {
            unit([0, 1, 2].map(|i| x * self.right[i] + y * self.up[i] + z * self.back[i]))
        };
        let light = world([-0.45, 0.75, 0.55]);
        let to_eye = unit(to_eye);
        let half = unit([0, 1, 2].map(|i| light[i] + to_eye[i]));
        let diffuse = 0.68 + 0.5 * dot(normal, light).max(0.0);
        let shine = 26.0 * dot(normal, half).max(0.0).powi(24)
            + 56.0 * (1.0 - dot(normal, to_eye)).clamp(0.0, 1.0).powi(3);
        // The float to u8 cast stops at 255 by itself.
        colour.map(|c| (f32::from(c) * diffuse + shine) as u8)
    }
}

/// The laptop as seen from `view`. No state: the caller animates the numbers in `view`.
pub fn frame(view: &View) -> Frame {
    let mesh = mesh();
    let camera = Camera::new(view);
    let mut points = Vec::with_capacity(mesh.points.len());
    let mut polys = Vec::with_capacity(mesh.faces.len());
    let closed = camera.lid.0 == 0.0;
    for body in camera.order(0.0, 0.0) {
        // Within one body the faces that look at the eye never cover each other, and what lies on a face comes after
        // the body in the mesh.
        for face in mesh.faces.iter().filter(|face| face.body == body) {
            if closed && face.shut {
                continue;
            }
            camera.draw(mesh, face, 0.0, &mut points, &mut polys);
        }
    }
    Frame {
        polys,
        points,
        screen: mesh::SCREEN.map(|p| camera.project(camera.placed(Body::Lid, p))),
        anchors: mesh
            .anchors
            .map(|(body, p)| camera.project(camera.placed(body, p))),
    }
}

/// What sits inside the base. The places are a drawing, not read from the real laptop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inside {
    Chip,
    Graphics,
    Memory,
    Storage,
    Battery,
}
impl Inside {
    pub const ALL: [Self; 5] = [
        Self::Chip,
        Self::Graphics,
        Self::Memory,
        Self::Storage,
        Self::Battery,
    ];
    /// Middle x and z, width and depth.
    fn plates(self) -> &'static [[f32; 4]] {
        match self {
            Self::Chip => &[[30.0, 54.0, 34.0, 34.0]],
            Self::Graphics => &[[-30.0, 54.0, 42.0, 42.0]],
            Self::Memory => &[[64.0, 54.0, 12.0, 42.0], [82.0, 54.0, 12.0, 42.0]],
            Self::Storage => &[[-88.0, 64.0, 24.0, 70.0]],
            Self::Battery => &[[0.0, 172.0, 230.0, 62.0]],
        }
    }
}

/// The outline of an inner part, seen through the body: draw it over the finished picture.
pub fn inner(view: &View, part: Inside) -> impl Iterator<Item = [[f32; 2]; 4]> {
    let camera = Camera::new(view);
    part.plates().iter().map(move |&[x, z, w, d]| {
        [(-1.0, 1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)]
            .map(|(a, b)| camera.project([x + a * w / 2.0, -5.0, z + b * d / 2.0]))
    })
}
