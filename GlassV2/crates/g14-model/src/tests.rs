use super::*;
use mesh::{BASE_HEIGHT, FRONT, GAP, HINGE, LID_HEIGHT, WIDTH};
use std::time::{Duration, Instant};

fn view(yaw: f32, pitch: f32, lid: f32) -> View {
    View {
        yaw,
        pitch,
        lid,
        zoom: 1.0,
        width: 1000.0,
        height: 1000.0,
    }
}

fn views() -> impl Iterator<Item = View> {
    const PITCHES: [f32; 9] = [-30.0, -12.0, -1.0, 0.0, 1.0, 15.0, 33.0, 60.0, 80.0];
    const LIDS: [f32; 10] = [0.0, 0.5, 5.0, 20.0, 45.0, 75.0, 90.0, 110.0, 125.0, 135.0];
    (0..24).flat_map(|i| {
        let yaw = i as f32 * 15.0;
        PITCHES
            .into_iter()
            .flat_map(move |pitch| LIDS.map(|lid| view(yaw, pitch, lid)))
    })
}

fn size(part: Part, axis: usize) -> f32 {
    let spread = |face: &Face| {
        let along = mesh().points[face.points.clone()].iter().map(|p| p[axis]);
        along.clone().fold(f32::MIN, f32::max) - along.fold(f32::MAX, f32::min)
    };
    let faces = mesh().faces.iter().filter(|face| face.part == part);
    faces.map(spread).fold(0.0, f32::max)
}

#[test]
fn has_the_real_proportions() {
    let range = |axis: usize| {
        let along = mesh().points.iter().map(|p| p[axis]);
        let high = along.clone().fold(f32::MIN, f32::max);
        high - along.fold(f32::MAX, f32::min)
    };
    assert!((range(0) - 311.0).abs() < 0.1);
    assert!((range(2) - 220.0).abs() < 0.1);
    assert!((15.9..=16.3).contains(&range(1)), "{}", range(1));
    let (w, h) = (size(Part::Screen, 0), size(Part::Screen, 2));
    assert!((w / h - 1.6).abs() < 0.01);
    assert!((w.hypot(h) / 25.4 - 14.0).abs() < 0.05);
    // Low left to top right with the hinge at the top; body Eclipse Gray.
    let strip = mesh().faces.iter().find(|face| face.part == Part::LidStrip);
    let strip = &mesh().points[strip.expect("strip").points.clone()];
    let left = strip
        .iter()
        .min_by(|a, b| a[0].total_cmp(&b[0]))
        .expect("point");
    let right = strip
        .iter()
        .max_by(|a, b| a[0].total_cmp(&b[0]))
        .expect("point");
    assert!(left[2] > right[2] + 100.0);
    assert!(
        mesh()
            .faces
            .iter()
            .any(|face| face.part == Part::Lid && face.colour == [0x2e, 0x30, 0x34])
    );
    // Left ports are on the left, right ones on the right.
    for (i, port) in Part::PORTS.into_iter().enumerate() {
        assert_eq!(mesh().anchors[port as usize].1[0] < 0.0, i < 5, "{port:?}");
    }
}

/// What the draw order rests on: the three bodies are convex, everything lies on them, and they do not touch.
#[test]
fn bodies_are_convex_and_apart() {
    let m = mesh();
    for body in [Body::Base, Body::Lid, Body::Hinge] {
        let faces = || m.faces.iter().filter(|face| face.body == body);
        for face in faces() {
            assert!((dot(face.normal, face.normal) - 1.0).abs() < 1.0e-4);
            let on = m.points[face.points.start];
            for p in faces().flat_map(|face| &m.points[face.points.clone()]) {
                let out = dot(face.normal, sub(*p, on));
                assert!(out < 0.02, "{body:?} {:?} {out}", face.part);
            }
        }
        for p in faces().flat_map(|face| &m.points[face.points.clone()]) {
            assert!(match body {
                Body::Base => p[2] >= GAP - 0.001 && p[1] <= 0.001 && p[1] >= -BASE_HEIGHT - 0.001,
                Body::Lid => p[2] >= GAP - 0.001 && p[1] >= -0.001 && p[1] <= LID_HEIGHT + 0.001,
                Body::Hinge => p[1].hypot(p[2]) <= HINGE + 0.001,
            });
        }
    }
    const { assert!(HINGE < GAP) }
    assert!(
        m.points
            .iter()
            .all(|p| p[0].abs() <= WIDTH / 2.0 + 0.001 && p[2] <= FRONT + 0.001)
    );
}

/// Checks the drawn picture against a ray sent through the solid model, which knows nothing of the draw order.
#[test]
fn draw_order_agrees_with_a_ray_at_every_angle() {
    let m = mesh();
    let mut checked = 0;
    for (n, view) in views().enumerate() {
        let camera = Camera::new(&view);
        let picture = frame(&view);
        let world: Vec<(usize, Vec<V3>, V3)> = m
            .faces
            .iter()
            .enumerate()
            .map(|(i, face)| {
                let turn = |v| {
                    if face.body == Body::Lid {
                        open(v, camera.lid)
                    } else {
                        v
                    }
                };
                let points = m.points[face.points.clone()].iter().map(|&p| turn(p));
                (i, points.collect(), turn(face.normal))
            })
            .collect();
        for step in 0..15 {
            // A different scatter of points for every view, over the middle of the box where the laptop is.
            let seed = (n * 15 + step) as f32;
            let point = [
                200.0 + 600.0 * (seed * 0.618_034).fract(),
                200.0 + 600.0 * (seed * 0.754_878).fract(),
            ];
            let around = [[0.0, 0.0], [0.7, 0.0], [-0.7, 0.0], [0.0, 0.7], [0.0, -0.7]]
                .map(|[x, y]| picture.top([point[0] + x, point[1] + y]));
            if around.iter().any(|part| *part != around[0]) {
                continue; // on an edge
            }
            let (x, y) = (
                (point[0] - camera.centre[0]) / camera.scale,
                (camera.centre[1] - point[1]) / camera.scale,
            );
            let ray = [0, 1, 2].map(|i| x * camera.right[i] + y * camera.up[i] - camera.back[i]);
            let mut best: Option<(f32, usize)> = None;
            for (i, points, normal) in &world {
                let facing = dot(*normal, ray);
                if facing >= 0.0 {
                    continue;
                }
                let far = dot(*normal, sub(points[0], camera.eye)) / facing;
                let at: V3 = [0, 1, 2].map(|k| camera.eye[k] + far * ray[k]);
                let within = (0..points.len()).all(|k| {
                    let (a, b) = (points[k], points[(k + 1) % points.len()]);
                    let (e, p) = (sub(b, a), sub(at, a));
                    let cross = [
                        e[1] * p[2] - e[2] * p[1],
                        e[2] * p[0] - e[0] * p[2],
                        e[0] * p[1] - e[1] * p[0],
                    ];
                    dot(cross, *normal) >= -1.0e-3
                });
                // What lies on a face is as far away as the face: the later one is on top.
                if within && best.is_none_or(|(near, _)| far < near + 0.01) {
                    best = Some((far, *i));
                }
            }
            let expected = best.map(|(_, i)| m.faces[i].part);
            assert_eq!(around[0], expected, "{view:?} at {point:?}");
            checked += usize::from(expected.is_some());
        }
    }
    assert!(checked > 5_000, "{checked}");
}

#[test]
fn every_part_can_be_pointed_at() {
    let mut seen = [false; Part::ALL.len()];
    for view in views() {
        let picture = frame(&view);
        for poly in &picture.polys {
            let points = picture.points(poly);
            let n = points.len() as f32;
            let sum = points
                .iter()
                .fold([0.0, 0.0], |s, p| [s[0] + p[0], s[1] + p[1]]);
            if let Some(part) = picture.top([sum[0] / n, sum[1] / n]) {
                seen[part as usize] = true;
            }
        }
    }
    for part in Part::ALL {
        assert!(seen[part as usize], "{part:?}");
        assert_eq!(Part::ALL[part as usize], part);
    }
}

#[test]
fn ports_show_from_their_own_side() {
    for (yaw, seen, hidden) in [(60.0, 0..5, 5..8), (-60.0, 5..8, 0..5)] {
        let picture = frame(&view(yaw, 12.0, 110.0));
        for port in &Part::PORTS[seen] {
            assert!(picture.visible(*port), "{port:?}");
        }
        for port in &Part::PORTS[hidden] {
            assert!(!picture.visible(*port), "{port:?}");
        }
    }
    assert_eq!(frame(&view(0.0, 20.0, 110.0)).top([1.0, 1.0]), None);
}

#[test]
fn a_closed_lid_hides_the_inside() {
    let inner = [
        Part::Keyboard,
        Part::Touchpad,
        Part::Speakers,
        Part::Screen,
        Part::Bezel,
    ];
    for view in views().filter(|view| view.lid == 0.0) {
        let picture = frame(&view);
        assert!(
            picture.polys.iter().all(|poly| !inner.contains(&poly.part)),
            "{view:?}"
        );
    }
    let top = frame(&view(0.0, 80.0, 0.0));
    assert!(top.visible(Part::LidStrip));
    // Open a crack and looked at from above, the lid still covers the picture and the keys.
    let crack = frame(&view(0.0, 80.0, 1.0));
    assert!(!crack.visible(Part::Keyboard) && !crack.visible(Part::Screen));
    let used = frame(&view(0.0, 20.0, 110.0));
    assert!(used.visible(Part::Keyboard) && used.visible(Part::Screen));
}

/// The bodies must stay apart for the draw order, but the page behind may not shine through beside the hinge.
#[test]
fn no_light_gap_beside_the_hinge() {
    for view in [
        view(32.0, 22.0, 110.0),
        view(0.0, 15.0, 100.0),
        view(-25.0, 40.0, 125.0),
    ] {
        let picture = frame(&view);
        let [x, y] = picture.anchor(Part::Hinge);
        let column = (-600..600).map(|i| picture.top([x, y + i as f32 * 0.05]));
        let gap = column.filter(Option::is_none).count() as f32 * 0.05;
        assert!(gap < 0.3, "{gap} px at {view:?}");
    }
}

#[test]
fn stays_in_the_box_with_real_numbers() {
    let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, -1.0e9];
    let odd = odd
        .into_iter()
        .flat_map(|v| [view(v, 20.0, 110.0), view(0.0, v, v)]);
    for view in views().chain(odd) {
        let picture = frame(&view);
        assert!(!picture.polys.is_empty());
        for [x, y] in picture.points.iter().chain(&picture.anchors) {
            let inside = 0.0..=1000.0;
            assert!(inside.contains(x) && inside.contains(y), "{view:?} {x} {y}");
        }
    }
    for bad in [f32::NAN, f32::INFINITY, -5.0, 0.0] {
        let picture = frame(&View {
            width: bad,
            height: bad,
            zoom: bad,
            ..view(30.0, 20.0, 110.0)
        });
        assert!(picture.points.iter().flatten().all(|v| v.is_finite()));
    }
    // Past the limits is the limit.
    assert_eq!(
        frame(&view(370.0, 200.0, 200.0)),
        frame(&view(10.0, PITCH.1, LID.1))
    );
}

/// The About stage: 400 x 190, tilt 5 to 25, lid closed to 110, any turn.
#[test]
fn stage_zoom() {
    let mut most = f32::MAX;
    for yaw in 0..72 {
        for pitch in [5.0, 15.0, 25.0] {
            for lid in [0.0, 40.0, 80.0, 110.0] {
                let stage = View {
                    width: 400.0,
                    height: 190.0,
                    ..view(yaw as f32 * 5.0, pitch, lid)
                };
                for [x, y] in frame(&stage).points {
                    most = most
                        .min(200.0 / (x - 200.0).abs())
                        .min(95.0 / (y - 95.0).abs());
                }
            }
        }
    }
    assert!(most >= 1.4, "{most}");
}

#[test]
fn light_and_repeat() {
    let shown = view(30.0, 20.0, 110.0);
    let picture = frame(&shown);
    assert_eq!(picture, frame(&shown));
    for poly in &picture.polys {
        assert_eq!(poly.glow, matches!(poly.part, Part::Screen));
    }
    let closed = frame(&view(0.0, 60.0, 0.0));
    let strip = closed.polys.iter().filter(|p| p.glow);
    assert_eq!(
        strip.map(|p| p.part).collect::<Vec<_>>(),
        [Part::LidStrip; 7]
    );
    // The body catches the light differently as it turns.
    let lit = |yaw| {
        let picture = frame(&view(yaw, 20.0, 110.0));
        picture
            .polys
            .iter()
            .find(|p| p.part == Part::Lid)
            .map(|p| p.colour)
    };
    assert_ne!(lit(150.0), lit(210.0));
}

#[test]
fn is_fast() {
    frame(&view(0.0, 20.0, 110.0));
    // The best of many short runs: other work on the machine cannot make a run faster, only slower.
    let mut best = Duration::MAX;
    for run in 0..20 {
        let start = Instant::now();
        for i in 0..100 {
            let picture = frame(&view((run * 100 + i) as f32, 20.0, 110.0));
            assert!(picture.points.capacity() == mesh().points.len());
            assert!(picture.polys.capacity() == mesh().faces.len());
        }
        best = best.min(start.elapsed() / 100);
    }
    println!("{best:?} a frame, {} faces", mesh().faces.len());
    // 120 frames a second leave 8.3 ms; this is a debug build on a busy machine.
    assert!(best.as_micros() < 1000, "{best:?}");
}

#[test]
fn inner_parts_lie_apart_inside_the_base() {
    let all: Vec<_> = Inside::ALL.iter().flat_map(|p| p.plates()).collect();
    for (i, [x, z, w, d]) in all.iter().enumerate() {
        assert!(x.abs() + w / 2.0 < WIDTH / 2.0 && z - d / 2.0 > GAP && z + d / 2.0 < FRONT);
        for [ox, oz, ow, od] in &all[..i] {
            assert!((x - ox).abs() >= (w + ow) / 2.0 || (z - oz).abs() >= (d + od) / 2.0);
        }
    }
    // Seen from the front above, each lies on the picture of the base.
    let shown = view(20.0, 30.0, 110.0);
    let picture = frame(&shown);
    for part in Inside::ALL {
        for corner in inner(&shown, part).flatten() {
            let under = picture.top(corner);
            assert!(under.is_some(), "{part:?}");
        }
    }
}
