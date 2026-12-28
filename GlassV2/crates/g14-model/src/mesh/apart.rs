//! The laptop lifted apart into five floating layers. What is inside is made of our own simple shapes: a drawing,
//! not a scan, and no claim about the places or sizes of the real parts.
use super::*;
use crate::{Camera, Frame, View, clamp, inside};

/// What can be pointed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Piece {
    Display,
    Keyboard,
    Mainboard,
    Chip,
    Graphics,
    Fans,
    Battery,
    Bottom,
}
impl Piece {
    pub const ALL: [Self; 8] = [
        Self::Display,
        Self::Keyboard,
        Self::Mainboard,
        Self::Chip,
        Self::Graphics,
        Self::Fans,
        Self::Battery,
        Self::Bottom,
    ];
}

/// How far each layer goes when fully apart, in millimetres: lid, keyboard deck, mainboard, battery, bottom cover.
pub(crate) const LIFT: [f32; 5] = [170.0, 100.0, -15.0, -65.0, -130.0];

/// Where the keyboard deck ends and the bottom cover begins.
const SEAM: f32 = -10.8;
const BOARD: Rgb = [0x22, 0x3a, 0x3c];
const COPPER: Rgb = [0x9a, 0x62, 0x3e];
const CELL: Rgb = [0x3a, 0x3d, 0x44];

/// A convex block of one layer (an index into [`LIFT`]) and the box around it.
struct Solid {
    faces: Range<usize>,
    layer: usize,
    piece: Piece,
    low: V3,
    high: V3,
}

struct Parts {
    mesh: Mesh,
    solids: Vec<Solid>,
}

fn parts() -> &'static Parts {
    static PARTS: OnceLock<Parts> = OnceLock::new();
    PARTS.get_or_init(build)
}

impl Parts {
    fn solid(&mut self, layer: usize, piece: Piece, make: impl FnOnce(&mut Mesh)) {
        let from = [self.mesh.faces.len(), self.mesh.points.len()];
        make(&mut self.mesh);
        let of = |pick: fn(f32, f32) -> f32| {
            let points = &self.mesh.points[from[1]..];
            points[1..].iter().fold(points[0], |a, b| {
                [pick(a[0], b[0]), pick(a[1], b[1]), pick(a[2], b[2])]
            })
        };
        let (low, high) = (of(f32::min), of(f32::max));
        self.solids.push(Solid {
            faces: from[0]..self.mesh.faces.len(),
            layer,
            piece,
            low,
            high,
        });
    }
}

/// An upright block: middle (x, z), size, corner radius, bottom and top height.
fn block(
    m: &mut Mesh,
    [x, z]: [f32; 2],
    [w, d]: [f32; 2],
    radius: f32,
    [bottom, top]: [f32; 2],
    [side, lid]: [Rgb; 2],
) {
    let corner = if radius > 0.0 { 5 } else { 0 };
    let ring = |y: f32| {
        let outline = rounded(w, d, radius, corner).into_iter();
        outline.map(|[a, b]| [x + a, y, z - b]).collect::<Vec<V3>>()
    };
    let (low, high) = (ring(bottom), ring(top));
    let mut face =
        |colour, outline: Vec<V3>| m.face(Body::Base, Part::Base, colour, false, outline);
    for i in 0..low.len() {
        let next = (i + 1) % low.len();
        face(side, vec![low[i], low[next], high[next], high[i]]);
    }
    face(side, low.into_iter().rev().collect());
    face(lid, high);
}

fn build() -> Parts {
    let mut parts = Parts {
        mesh: Mesh {
            points: Vec::new(),
            faces: Vec::new(),
            anchors: mesh().anchors,
        },
        solids: Vec::new(),
    };
    parts.solid(1, Piece::Keyboard, |m| {
        m.slab(Body::Base, Part::Base, SEAM, 0.0, 0.8);
        deck(m);
    });

    parts.solid(2, Piece::Mainboard, |m| {
        block(
            m,
            [0.0, 62.0],
            [290.0, 100.0],
            5.0,
            [-9.6, -8.0],
            [EDGE, BOARD],
        );
        let top = Plane(Body::Base, [0.0, -8.0, 0.0], X, BACK);
        // Small chips and sockets, only to make it read as a circuit board.
        for (x, z, w, d) in [
            (60.0, 84.0, 14.0, 9.0),
            (38.0, 88.0, 14.0, 9.0),
            (0.0, 92.0, 22.0, 8.0),
            (-38.0, 92.0, 14.0, 9.0),
            (-60.0, 86.0, 14.0, 9.0),
            (0.0, 104.0, 60.0, 4.0),
            (-104.0, 102.0, 40.0, 6.0),
            (104.0, 102.0, 40.0, 6.0),
        ] {
            m.plate(&top, Part::Base, KEY, [x, -z], [w, d], 0.0);
        }
    });
    parts.solid(2, Piece::Mainboard, |m| {
        block(m, [0.0, 23.0], [118.0, 9.0], 0.0, [-8.0, -5.5], [COPPER; 2]);
    });
    for (piece, x, size) in [(Piece::Chip, 30.0, 34.0), (Piece::Graphics, -30.0, 42.0)] {
        parts.solid(2, piece, |m| {
            block(m, [x, 54.0], [size; 2], 0.0, [-8.0, -5.0], [EDGE, CELL]);
            let top = Plane(Body::Base, [x, -5.0, 54.0], X, BACK);
            m.plate(&top, Part::Base, TRIM, [0.0; 2], [size * 0.55; 2], 0.0);
        });
    }
    for x in [-97.0, 97.0] {
        parts.solid(2, Piece::Fans, |m| fan(m, [x, 54.0]));
    }

    parts.solid(3, Piece::Battery, |m| {
        block(
            m,
            [0.0, 172.0],
            [236.0, 66.0],
            4.0,
            [-9.4, -3.0],
            [EDGE, DARK],
        );
        let top = Plane(Body::Base, [0.0, -3.0, 172.0], X, BACK);
        for i in 0..4 {
            let at = [(i as f32 - 1.5) * 57.0, 0.0];
            m.plate(&top, Part::Base, CELL, at, [53.0, 58.0], 3.0);
        }
    });

    parts.solid(4, Piece::Bottom, |m| {
        m.slab(Body::Base, Part::Base, -BASE_HEIGHT, SEAM, 0.3);
        under(m);
        let top = Plane(Body::Base, [0.0, SEAM, 62.0], X, BACK);
        for x in [-82.0, 82.0] {
            m.plate(&top, Part::Base, DARK, [x, 0.0], [104.0, 56.0], 8.0);
            for i in 0..6 {
                let at = [x, (i as f32 - 2.5) * 8.0];
                m.plate(&top, Part::Base, HOLE, at, [90.0, 4.0], 0.0);
            }
        }
        for (x, z) in [(-1, 46.0), (1, 46.0), (-1, -142.0), (1, -142.0)] {
            let at = [x as f32 * 145.0, z];
            m.plate(&top, Part::Base, TRIM, at, [5.0, 5.0], 2.5);
        }
    });
    parts
}

fn fan(m: &mut Mesh, at: [f32; 2]) {
    block(m, at, [74.0, 74.0], 37.0, [-8.0, -2.0], [EDGE, GREY]);
    let top = Plane(Body::Base, [at[0], -2.0, at[1]], X, BACK);
    m.plate(&top, Part::Base, HOLE, [0.0; 2], [66.0; 2], 33.0);
    const BLADES: usize = 11;
    for i in 0..BLADES {
        let turn = i as f32 / BLADES as f32 * TAU;
        let blade = [(11.0, 0.0), (31.0, 0.35), (31.0, 0.62), (11.0, 0.45)];
        let blade = blade.map(|(r, more): (f32, f32)| {
            let (sin, cos) = (turn + more).sin_cos();
            [at[0] + r * cos, -2.0, at[1] - r * sin]
        });
        m.face(Body::Base, Part::Base, EDGE, false, blade);
    }
    m.plate(&top, Part::Base, CELL, [0.0; 2], [24.0; 2], 12.0);
}

/// A [`Frame`] of the laptop apart, and which piece each of its polygons belongs to.
pub struct Apart {
    pub frame: Frame,
    /// One for each of `frame.polys`.
    pub pieces: Vec<Piece>,
}
impl Apart {
    /// Move the whole picture.
    pub fn shift(&mut self, [x, y]: [f32; 2]) {
        let anchors = self.frame.anchors.iter_mut();
        let anchors = anchors.chain(&mut self.frame.screen);
        for p in self.frame.points.iter_mut().chain(anchors) {
            *p = [p[0] + x, p[1] + y];
        }
    }
    /// The piece under a point.
    pub fn piece(&self, point: [f32; 2]) -> Option<Piece> {
        self.frame.at(point).map(|i| self.pieces[i])
    }
    /// For every piece that shows, a point on it near the middle of what shows. `step` is how finely it looks.
    pub fn spots(&self, step: f32) -> Vec<(Piece, [f32; 2])> {
        let range = |points: &[[f32; 2]], i: usize| {
            let along = points.iter().map(|p| p[i] / step - 0.5);
            let (low, high) = along.fold((f32::MAX, 0.0), |(l, h), v| (v.min(l), v.max(h)));
            low.ceil().max(0.0) as usize..high.max(0.0) as usize + 1
        };
        let [wide, high] = [0, 1].map(|i| range(&self.frame.points, i).end);
        let place = |x: usize, y: usize| [x, y].map(|v| (v as f32 + 0.5) * step);
        // Painted like the picture, one polygon over the other, only much coarser.
        let mut top = vec![None; wide * high];
        for (poly, piece) in self.frame.polys.iter().zip(&self.pieces) {
            let points = self.frame.points(poly);
            for y in range(points, 1) {
                for x in range(points, 0) {
                    if inside(points, place(x, y)) {
                        top[y * wide + x] = Some(*piece);
                    }
                }
            }
        }
        let mut found: [Vec<[f32; 2]>; Piece::ALL.len()] = Default::default();
        for (i, piece) in top.into_iter().enumerate() {
            if let Some(piece) = piece {
                found[piece as usize].push(place(i % wide, i / wide));
            }
        }
        let spots = Piece::ALL
            .into_iter()
            .zip(&found)
            .filter_map(|(piece, all)| {
                let n = all.len() as f32;
                let middle = [0, 1].map(|i| all.iter().map(|p| p[i]).sum::<f32>() / n);
                let away = |p: &[f32; 2]| (p[0] - middle[0]).hypot(p[1] - middle[1]);
                let near = all.iter().min_by(|a, b| away(a).total_cmp(&away(b)))?;
                Some((piece, *near))
            });
        spots.collect()
    }
}

/// Whether `a` may cover something of `b` for this eye: no plane between their boxes says otherwise.
fn covers(a: &Solid, b: &Solid, eye: V3) -> bool {
    !(0..3).any(|i| {
        (a.low[i] >= b.high[i] && eye[i] <= a.low[i])
            || (a.high[i] <= b.low[i] && eye[i] >= a.high[i])
    })
}

/// The laptop with each layer `share` of its way out (0 together to 1 apart), in the order of [`LIFT`]. A layer's
/// share is never smaller than that of the layer below it, except on the way in and out of the shares' springs.
pub fn apart(view: &View, share: [f32; 5]) -> Apart {
    let (parts, whole) = (parts(), mesh());
    let camera = Camera::new(view);
    let lift: [f32; 5] = std::array::from_fn(|i| LIFT[i] * clamp(share[i], (0.0, 1.0)));
    let [x, y, z] = camera.eye;
    let room = parts.mesh.points.len() + whole.points.len();
    let mut points = Vec::with_capacity(room);
    let mut polys = Vec::with_capacity(parts.mesh.faces.len() + whole.faces.len());
    let mut pieces = Vec::with_capacity(polys.capacity());

    // The middle heights of the layers below the lid: the one farthest from the eye's height comes first.
    let mut layers = [1, 2, 3, 4];
    let height = |layer: usize| {
        let mine = parts.solids.iter().filter(|s| s.layer == layer);
        let [low, high] = mine.fold([f32::MAX, f32::MIN], |[l, h], s| {
            [l.min(s.low[1]), h.max(s.high[1])]
        });
        (low + high) / 2.0 + lift[layer]
    };
    layers.sort_by(|&a, &b| (y - height(b)).abs().total_cmp(&(y - height(a)).abs()));

    for body in camera.order(-lift[1], lift[0]) {
        if body != Body::Base {
            for face in whole.faces.iter().filter(|face| face.body == body) {
                camera.draw(whole, face, lift[0], &mut points, &mut polys);
            }
            pieces.resize(polys.len(), Piece::Display);
            continue;
        }
        for layer in layers {
            let mut left: Vec<&Solid> = parts.solids.iter().filter(|s| s.layer == layer).collect();
            let eye = [x, y - lift[layer], z];
            while !left.is_empty() {
                // The next one is one that covers none of the others that are still to come.
                let last = |i: &usize| {
                    let others = left.iter().enumerate().filter(|(j, _)| j != i);
                    !others
                        .into_iter()
                        .any(|(_, other)| covers(left[*i], other, eye))
                };
                let next = left.remove((0..left.len()).find(last).unwrap_or(0));
                for face in &parts.mesh.faces[next.faces.clone()] {
                    camera.draw(&parts.mesh, face, lift[layer], &mut points, &mut polys);
                }
                pieces.resize(polys.len(), next.piece);
            }
        }
    }
    let anchors = whole.anchors.map(|(body, p)| {
        let [x, y, z] = camera.placed(body, p);
        let up = if body == Body::Base { lift[1] } else { lift[0] };
        camera.project([x, y + up, z])
    });
    Apart {
        frame: Frame {
            polys,
            points,
            anchors,
            screen: crate::mesh::SCREEN.map(|p| {
                let [x, y, z] = camera.placed(Body::Lid, p);
                camera.project([x, y + lift[0], z])
            }),
        },
        pieces,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PITCH, dot, frame, pixels::raster};
    use std::time::{Duration, Instant};

    fn view(yaw: f32, pitch: f32) -> View {
        View {
            yaw,
            pitch,
            lid: 110.0,
            zoom: 0.6,
            width: 1000.0,
            height: 1000.0,
        }
    }
    fn views() -> impl Iterator<Item = View> {
        let pitches = [PITCH.0, -10.0, 0.0, 7.0, 21.0, 35.0, 60.0, PITCH.1];
        (0..36).flat_map(move |i| pitches.map(|pitch| view(i as f32 * 10.0, pitch)))
    }

    /// The layers lie over one another in the order of the names, with a clear gap between them.
    #[test]
    fn five_layers_with_air_between_them() {
        assert!(LIFT.windows(2).all(|pair| pair[0] >= pair[1] + 50.0));
        let parts = parts();
        assert!(
            parts
                .mesh
                .faces
                .iter()
                .all(|f| (dot(f.normal, f.normal) - 1.0).abs() < 1.0e-3)
        );
        for layer in 1..LIFT.len() {
            let mine = || parts.solids.iter().filter(|s| s.layer == layer);
            assert!(mine().count() > 0);
            let above = mine().map(|s| s.high[1]).fold(f32::MIN, f32::max) + LIFT[layer];
            // Together they fill the laptop as it was: nothing sticks out of the base.
            assert!(mine().all(|s| s.high[1] <= 0.0 && s.low[1] >= -BASE_HEIGHT - 0.001));
            assert!(mine().all(|s| s.low[2] >= GAP - 0.001 && s.high[2] <= FRONT + 0.001));
            assert!(above < LIFT[layer - 1] - BASE_HEIGHT, "{layer}");
        }
        // On the screen too: each layer's middle is lower than the one before it.
        let shown = apart(&view(34.0, 21.0), [1.0; 5]);
        let spots = shown.spots(8.0);
        let height = |piece| spots.iter().find(|s| s.0 == piece).map(|s| s.1[1]);
        let order = [
            Piece::Display,
            Piece::Keyboard,
            Piece::Mainboard,
            Piece::Battery,
            Piece::Bottom,
        ];
        let heights: Vec<_> = order.map(|p| height(p).expect("shows")).to_vec();
        assert!(heights.is_sorted(), "{heights:?}");
        assert_eq!(spots.len(), Piece::ALL.len(), "all can be pointed at");
        for (piece, at) in spots {
            assert_eq!(shown.piece(at), Some(piece));
        }
        assert_eq!(shown.piece([1.0, 1.0]), None);
    }

    /// With no layer lifted it is the laptop of `frame`, whose picture it takes over from.
    #[test]
    fn together_it_looks_like_the_whole_laptop() {
        for yaw in [34.0, 120.0, 200.0, 300.0] {
            let view = view(yaw, 21.0);
            let paint = |f: &Frame| {
                let shapes: Vec<_> = f.polys.iter().map(|p| (f.points(p), p.colour)).collect();
                raster([1000, 1000], &shapes, 1)
            };
            let (a, b) = (paint(&frame(&view)), paint(&apart(&view, [0.0; 5]).frame));
            let far = |(a, b): (&[u8; 4], &[u8; 4])| (0..4).any(|i| a[i].abs_diff(b[i]) > 60);
            let pixels = |v: &[u8]| v.iter().skip(3).step_by(4).filter(|a| **a > 0).count();
            let other = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0);
            let other = other.filter(|pair| far(*pair)).count();
            assert!(other * 200 < pixels(&a), "{yaw}: {other} of {}", pixels(&a));
        }
        // Odd numbers are kept within together and apart.
        let odd = apart(&view(10.0, 20.0), [f32::NAN, -4.0, f32::INFINITY, 9.0, 1.0]);
        assert!(odd.frame.points.iter().flatten().all(|v| v.is_finite()));
    }

    /// The picture against a ray through the solid layers, which knows nothing of the draw order.
    #[test]
    fn the_layers_cover_each_other_as_a_ray_says() {
        let (parts, whole) = (parts(), mesh());
        let mut checked = [0; Piece::ALL.len()];
        for (n, view) in views().enumerate() {
            let share = [[1.0; 5], [0.8, 0.7, 0.6, 0.5, 0.4]][n % 2];
            let shown = apart(&view, share);
            let camera = Camera::new(&view);
            let mut world: Vec<(Piece, Vec<V3>, V3)> = vec![];
            let mut add = |m: &Mesh, face: &Face, piece, layer: usize| {
                let up = LIFT[layer] * share[layer];
                let points = m.points[face.points.clone()].iter().map(|p| {
                    let [x, y, z] = camera.placed(face.body, *p);
                    [x, y + up, z]
                });
                world.push((
                    piece,
                    points.collect(),
                    camera.placed(face.body, face.normal),
                ));
            };
            for solid in &parts.solids {
                for face in &parts.mesh.faces[solid.faces.clone()] {
                    add(&parts.mesh, face, solid.piece, solid.layer);
                }
            }
            for face in whole.faces.iter().filter(|f| f.body != Body::Base) {
                add(whole, face, Piece::Display, 0);
            }
            for step in 0..150 {
                let seed = (n * 150 + step) as f32;
                let point = [
                    200.0 + 600.0 * (seed * 0.618_034).fract(),
                    150.0 + 750.0 * (seed * 0.754_878).fract(),
                ];
                let around = [[0.0, 0.0], [0.7, 0.0], [-0.7, 0.0], [0.0, 0.7], [0.0, -0.7]]
                    .map(|[x, y]| shown.piece([point[0] + x, point[1] + y]));
                if around.iter().any(|piece| *piece != around[0]) {
                    continue; // on an edge
                }
                let x = (point[0] - camera.centre[0]) / camera.scale;
                let y = (camera.centre[1] - point[1]) / camera.scale;
                let ray =
                    [0, 1, 2].map(|i| x * camera.right[i] + y * camera.up[i] - camera.back[i]);
                let mut best: Option<(f32, Piece)> = None;
                for (piece, points, normal) in &world {
                    let facing = dot(*normal, ray);
                    if facing >= 0.0 {
                        continue;
                    }
                    let far = dot(*normal, sub(points[0], camera.eye)) / facing;
                    let at: V3 = [0, 1, 2].map(|k| camera.eye[k] + far * ray[k]);
                    let within = (0..points.len()).all(|k| {
                        let (e, p) = (
                            sub(points[(k + 1) % points.len()], points[k]),
                            sub(at, points[k]),
                        );
                        let cross = [
                            e[1] * p[2] - e[2] * p[1],
                            e[2] * p[0] - e[0] * p[2],
                            e[0] * p[1] - e[1] * p[0],
                        ];
                        dot(cross, *normal) >= -1.0e-3
                    });
                    if within && best.is_none_or(|(near, _)| far < near) {
                        best = Some((far, *piece));
                    }
                }
                assert_eq!(around[0], best.map(|b| b.1), "{view:?} {share:?} {point:?}");
                if let Some(piece) = around[0] {
                    checked[piece as usize] += 1;
                }
            }
        }
        assert!(checked.iter().all(|n| *n > 5), "{checked:?}");
    }

    /// The cost of a moving frame apart beside one of the whole laptop, at his 200 %. The real numbers:
    /// `cargo test --release -p g14-model costs -- --nocapture`.
    #[test]
    fn what_a_frame_apart_costs() {
        fn best<T>(mut work: impl FnMut() -> T) -> Duration {
            let runs = (0..15).map(|_| {
                let start = Instant::now();
                std::hint::black_box(work());
                start.elapsed()
            });
            runs.min().unwrap_or(Duration::MAX)
        }
        let look = |zoom, [width, height]: [usize; 2]| View {
            zoom,
            width: width as f32,
            height: height as f32,
            ..view(34.0, 21.0)
        };
        let paint = |f: &Frame, size| {
            let shapes: Vec<_> = f.polys.iter().map(|p| (f.points(p), p.colour)).collect();
            raster(size, &shapes, 2)
        };
        let triangles =
            |f: &Frame| -> usize { f.polys.iter().map(|p| f.points(p).len() - 2).sum() };
        // The two pictures of About This Laptop.
        let (small, big) = ([440, 368], [800, 1120]);
        let (whole, out) = (look(1.4, small), look(1.1, big));
        let (a, b) = (frame(&whole), apart(&out, [1.0; 5]).frame);
        println!(
            "the points to name: {:?}",
            best(|| apart(&out, [1.0; 5]).spots(10.0))
        );
        let places = [best(|| frame(&whole)), best(|| apart(&out, [1.0; 5]))];
        let pixels = [best(|| paint(&a, small)), best(|| paint(&b, big))];
        for (name, f, i) in [("whole", &a, 0), ("apart", &b, 1)] {
            println!(
                "{name}: {} polygons, {} triangles, {:?} to place, {:?} to draw",
                f.polys.len(),
                triangles(f),
                places[i],
                pixels[i]
            );
        }
        assert!(triangles(&b) < triangles(&a) * 2);
        // The same limit as the whole laptop's own (`is_fast`).
        assert!(places[1].as_micros() < 1000, "{places:?}");
        // 120 frames a second leave 8.3 ms. An unoptimised build only shows that it stays in proportion.
        if cfg!(debug_assertions) {
            assert!(pixels[1] < pixels[0] * 9, "{pixels:?}");
        } else {
            assert!(pixels[1].as_micros() < 5000, "{pixels:?}");
        }
        let room = parts().mesh.points.len() + mesh().points.len();
        let kept = apart(&out, [1.0; 5]).frame.points.capacity();
        assert_eq!(kept, room, "no growing in a frame");
    }
}
