//! The 3D laptop of About This Laptop: `g14_model`'s polygons as a picture, turned by dragging.
//! The model changes shape with every angle, so the compositor cannot turn it: while it moves (the lid
//! opening, a drag) the sheet's loop draws one picture per frame; at rest nothing runs.
use g14_model::{Inside, PITCH, Part, View, frame, inner};
use glass_sys::ports::Ports;

/// Its place on the sheet, and the box in the middle of it that the picture fills (DIP).
pub const STAGE: [u32; 2] = [400, 184];
pub const PICTURE: [u32; 2] = [220, 184];
/// Fits [`PICTURE`] at every turn within [`TILT`] (test `it_never_leaves_its_picture`).
const ZOOM: f32 = 1.4;
const TILT: (f32, f32) = (0., 35.);
/// Yaw, pitch, lid, then the light in each [`SOCKETS`].
const REST: [f32; 6] = [34., 21., 110., 0., 0., 0.];
const SOCKETS: [Part; 3] = [Part::Power, Part::Hdmi, Part::Audio];
/// Degrees per DIP of a drag.
const TURN: f32 = 0.6;

/// A part that can be pointed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    In(Inside),
    Screen,
    Port(Part),
}
impl Spot {
    /// A steady number for keys: the insides, the screen, the sockets.
    pub fn index(self) -> usize {
        let at = |found: Option<usize>| found.unwrap_or(0);
        match self {
            Self::In(part) => at(Inside::ALL.iter().position(|p| *p == part)),
            Self::Screen => 5,
            Self::Port(part) => 6 + at(Part::PORTS.iter().position(|p| *p == part)),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::In(Inside::Chip) => "Chip",
            Self::In(Inside::Graphics) => "Graphics",
            Self::In(Inside::Memory) => "Memory",
            Self::In(Inside::Storage) => "Storage",
            Self::In(Inside::Battery) => "Battery",
            Self::Screen => "Display",
            Self::Port(Part::Power) => "Charger",
            Self::Port(Part::Hdmi) => "HDMI",
            Self::Port(Part::LeftUsbC | Part::RightUsbC) => "USB-C",
            Self::Port(Part::LeftUsbA | Part::RightUsbA) => "USB-A",
            Self::Port(Part::Audio) => "Headphones",
            Self::Port(_) => "microSD",
        }
    }
}

/// Every number of [`REST`] is on a spring of its own.
pub struct Laptop {
    now: [f32; 6],
    speed: [f32; 6],
    to: [f32; 6],
    /// Yaw and pitch where the drag began.
    held: Option<[f32; 2]>,
    /// Pixels per DIP.
    scale: f32,
    accent: u32,
    /// Reduce motion or animations off: no turning, no lid.
    jump: bool,
    sockets: Option<Sockets>,
    still: std::sync::Arc<[u8]>,
}
impl Laptop {
    /// The lid starts shut and opens with the sheet, except with `jump`.
    pub fn new(scale: f32, accent: u32, jump: bool) -> Self {
        let mut laptop = Self {
            now: REST,
            speed: [0.; 6],
            to: REST,
            held: None,
            scale,
            accent,
            jump,
            sockets: None,
            still: [].into(),
        };
        if !jump {
            laptop.now[2] = 0.;
        }
        laptop.redraw();
        laptop
    }
    fn redraw(&mut self) {
        self.still = self.paint(None, if self.moving() { 2 } else { 4 });
    }
    /// Pixels of the picture's box at the current scale.
    pub fn pixels(&self) -> [u32; 2] {
        PICTURE.map(|v| (v as f32 * self.scale).round() as u32)
    }
    /// The laptop as it stands now.
    pub fn still(&self) -> std::sync::Arc<[u8]> {
        self.still.clone()
    }
    pub fn scale(&self) -> f32 {
        self.scale
    }
    pub fn rescale(&mut self, scale: f32) {
        if scale != self.scale {
            self.scale = scale;
            self.redraw();
        }
    }
    pub fn moving(&self) -> bool {
        self.now != self.to
    }
    pub fn at_rest(&self) -> bool {
        self.held.is_none() && !self.moving()
    }
    /// Light the sockets in use, now and whenever something is plugged in or out.
    pub fn watch(&mut self) {
        self.sockets = Some(Sockets::new());
    }
    /// Called on every wake of the sheet.
    pub fn look(&mut self) {
        if let Some(ports) = self.sockets.as_mut().and_then(Sockets::poll) {
            self.plug(ports);
        }
    }
    /// USB-C lights nothing: Windows does not say which side.
    pub fn plug(&mut self, ports: Ports) {
        let used = [
            ports.barrel(),
            ports.hdmi.is_some_and(|n| n > 0),
            ports.jack == Some(true),
        ];
        for (to, on) in self.to[3..].iter_mut().zip(used) {
            *to = f32::from(on);
        }
    }
    /// A drag so far, in DIP from where it began.
    pub fn drag(&mut self, dx: f32, dy: f32) {
        let [yaw, pitch] = *self.held.get_or_insert([self.now[0], self.now[1]]);
        self.to[0] = yaw + dx * TURN;
        self.to[1] = (pitch + dy * TURN).clamp(TILT.0, TILT.1);
    }
    /// Let go: it runs on a little with the speed it has.
    pub fn release(&mut self) {
        if self.held.take().is_some() && !self.jump {
            self.to[0] += self.speed[0] * 0.15;
            self.to[1] = (self.to[1] + self.speed[1] * 0.15).clamp(TILT.0, TILT.1);
        }
    }
    /// Back to how it stood at first, the short way round.
    pub fn home(&mut self) {
        let turns = ((self.now[0] - REST[0]) / 360.).round();
        self.to[..3].copy_from_slice(&[REST[0] + turns * 360., REST[1], REST[2]]);
    }
    /// One frame of `dt` seconds. A finger still turns it with `jump`; nothing runs on.
    pub fn step(&mut self, dt: f32) -> bool {
        if self.now == self.to {
            return false;
        }
        let response = if self.held.is_some() { 0.12 } else { 0.55 };
        let rate = std::f32::consts::TAU / response;
        for i in 0..self.now.len() {
            // A critically damped spring, exact for any step.
            let away = self.now[i] - self.to[i];
            let push = (self.speed[i] + rate * away) * dt;
            let fade = (-rate * dt).exp();
            self.now[i] = self.to[i] + (away + push) * fade;
            self.speed[i] = (self.speed[i] - rate * push) * fade;
            // The light of a socket always fades: that is no movement.
            if self.jump && i < 3
                || (self.now[i] - self.to[i]).abs() < 0.02 && self.speed[i].abs() < 0.5
            {
                (self.now[i], self.speed[i]) = (self.to[i], 0.);
            }
        }
        self.redraw();
        true
    }

    fn view(&self, scale: f32) -> View {
        let [yaw, pitch, lid, ..] = self.now;
        View {
            yaw,
            pitch: pitch.clamp(PITCH.0, PITCH.1),
            lid,
            zoom: ZOOM,
            width: PICTURE[0] as f32 * scale,
            height: PICTURE[1] as f32 * scale,
        }
    }
    /// The parts that can be pointed at now, with their boxes inside [`PICTURE`] (x, y, width, height),
    /// big ones first: a later box wins the pointer.
    pub fn boxes(&self) -> Vec<(Spot, [u32; 4])> {
        let view = self.view(1.);
        let shown = frame(&view);
        let around = |points: &mut dyn Iterator<Item = [f32; 2]>| {
            let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for [x, y] in points {
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
            let [w, h] = PICTURE.map(|v| v as f32);
            let (l, t) = (b[0].max(0.), b[1].max(0.));
            let (r, b) = (b[2].min(w), b[3].min(h));
            [l, t, (r - l).max(1.), (b - t).max(1.)].map(|v| v as u32)
        };
        let mut out = vec![];
        let screen = shown.polys.iter().filter(|p| p.part == Part::Screen);
        let mut points = screen.flat_map(|p| shown.points(p).iter().copied());
        if shown.visible(Part::Screen) {
            out.push((Spot::Screen, around(&mut points)));
        }
        // The inner parts are drawn on the keyboard side: from behind the lid hides it.
        if shown.visible(Part::Touchpad) {
            for part in Inside::ALL {
                let mut points = inner(&view, part).flatten();
                out.push((Spot::In(part), around(&mut points)));
            }
        }
        out.sort_by_key(|(_, [_, _, w, h])| std::cmp::Reverse(w * h));
        // Sockets are tiny and close together: each takes half the way to the next one.
        let ports = Part::PORTS.into_iter().filter(|&p| shown.visible(p));
        let ports: Vec<_> = ports.map(|p| (p, shown.anchor(p))).collect();
        for (port, at) in &ports {
            let next = ports.iter().filter(|(p, _)| p != port);
            let next = next.map(|(_, o)| (o[0] - at[0]).abs()).fold(12., f32::min);
            let half = (next / 2.).max(2.);
            let mut ends = [[at[0] - half, at[1] - 5.], [at[0] + half, at[1] + 5.]].into_iter();
            out.push((Spot::Port(*port), around(&mut ends)));
        }
        out
    }
    /// Where a label's line ends.
    pub fn anchor(&self, spot: Spot) -> [f32; 2] {
        let view = self.view(1.);
        match spot {
            Spot::In(part) => middle(inner(&view, part).flatten()),
            Spot::Screen => frame(&view).anchor(Part::Screen),
            Spot::Port(part) => frame(&view).anchor(part),
        }
    }
    /// Premultiplied BGRA. With a `spot` the body goes dark and that part gives light.
    pub fn draw(&self, spot: Option<Spot>) -> std::sync::Arc<[u8]> {
        self.paint(spot, 4)
    }
    /// `fine` samples per pixel along each axis: fewer while it moves.
    fn paint(&self, spot: Option<Spot>, fine: usize) -> std::sync::Arc<[u8]> {
        let view = self.view(self.scale);
        let shown = frame(&view);
        let accent = rgb(self.accent);
        let lit: Vec<_> = match spot {
            Some(Spot::In(part)) => inner(&view, part).collect(),
            _ => vec![],
        };
        let mut shapes: Vec<(&[[f32; 2]], [u8; 3])> = shown
            .polys
            .iter()
            .map(|poly| {
                let colour = match spot {
                    None => poly.colour,
                    Some(Spot::Screen) if poly.part == Part::Screen => mix(accent, [255; 3], 0.25),
                    Some(Spot::Port(port)) if poly.part == port => accent,
                    Some(Spot::In(_)) => mix(poly.colour, [0x20, 0x2c, 0x40], 0.62),
                    _ => mix(poly.colour, [0x10, 0x14, 0x1c], 0.3),
                };
                (shown.points(poly), colour)
            })
            .collect();
        let bright = mix(accent, [255; 3], 0.2);
        shapes.extend(lit.iter().map(|quad| (&quad[..], bright)));
        let [w, h] = self.pixels().map(|v| v as usize);
        let mut out = raster([w, h], &shapes, fine);
        let mut glow = |at: [f32; 2], dip: f32, alpha: f32| {
            light(&mut out, [w, h], at, dip * self.scale, accent, alpha)
        };
        for (port, on) in SOCKETS.into_iter().zip(&self.now[3..]) {
            if *on > 0. && shown.visible(port) {
                glow(shown.anchor(port), 9., 0.95 * on.min(1.));
            }
        }
        match spot {
            Some(Spot::Port(port)) => glow(shown.anchor(port), 13., 1.),
            Some(Spot::In(_)) => glow(middle(lit.into_iter().flatten()), 34., 0.35),
            _ => {}
        }
        out.into()
    }
}

/// What is plugged in, read on a worker: at first, when the charger or a screen comes or goes, and once more
/// two seconds later, when the firmware knows the kind of charger.
/// shortcut: headphones plugged in while About is open light up at the next of these reads; listen to the sound
/// device events of `pilot_data` if that is missed.
struct Sockets {
    tx: std::sync::mpsc::Sender<Ports>,
    rx: std::sync::mpsc::Receiver<Ports>,
    seen: Option<(Option<bool>, u64)>,
    again: Option<std::time::Instant>,
}
impl Sockets {
    fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            tx,
            rx,
            seen: None,
            again: None,
        }
    }
    fn poll(&mut self) -> Option<Ports> {
        let ac = glass_sys::status::power().ok().and_then(|p| p.ac);
        let now = Some((ac, glass_ui::display_generation()));
        if self.seen != now {
            // At the first look nothing just changed, so one read is enough.
            let later = std::time::Instant::now() + std::time::Duration::from_secs(2);
            self.again = self.seen.is_some().then_some(later);
            self.seen = now;
            self.read();
        } else if self.again.is_some_and(|t| std::time::Instant::now() >= t) {
            self.again = None;
            self.read();
        }
        self.rx.try_iter().last()
    }
    fn read(&self) {
        let (tx, wake) = (self.tx.clone(), glass_sys::preview::wake());
        std::thread::spawn(move || {
            let _ = tx.send(Ports::read());
            wake()
        });
    }
}

fn middle(points: impl Iterator<Item = [f32; 2]>) -> [f32; 2] {
    let (mut sum, mut n) = ([0f32; 2], 0f32);
    for [x, y] in points {
        (sum, n) = ([sum[0] + x, sum[1] + y], n + 1.);
    }
    sum.map(|v| v / n.max(1.))
}
fn rgb(argb: u32) -> [u8; 3] {
    [argb >> 16, argb >> 8, argb].map(|v| v as u8)
}
fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    [0, 1, 2].map(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t) as u8)
}

/// Fill convex shapes in order, later ones on top. Point samples, so neighbours that share an edge
/// leave no hairline between them.
fn raster([w, h]: [usize; 2], shapes: &[(&[[f32; 2]], [u8; 3])], n: usize) -> Vec<u8> {
    let fine = n as f32;
    let spans: Vec<[f32; 2]> = shapes
        .iter()
        .map(|(points, _)| {
            points
                .iter()
                .fold([f32::MAX, f32::MIN], |[t, b], p| [t.min(p[1]), b.max(p[1])])
        })
        .collect();
    let mut out = vec![0u8; w * h * 4];
    let mut line = vec![0u32; w * n];
    let mut sum = vec![[0u16; 4]; w];
    for y in 0..h {
        let (mut left, mut right) = (w * n, 0);
        for row in 0..n {
            let at = y as f32 + (row as f32 + 0.5) / fine;
            let (mut l, mut r) = (w * n, 0);
            for ((points, colour), [top, bottom]) in shapes.iter().zip(&spans) {
                if at < *top || at >= *bottom {
                    continue;
                }
                let [a, b] = across(points, at)
                    .map(|x| (x * fine - 0.5).ceil().clamp(0., (w * n) as f32) as usize);
                if a < b {
                    let [red, green, blue] = *colour;
                    line[a..b].fill(u32::from_le_bytes([blue, green, red, 255]));
                    (l, r) = (l.min(a), r.max(b));
                }
            }
            for (i, pixel) in line[l.min(r)..r].iter_mut().enumerate() {
                let to = &mut sum[(l + i) / n];
                for (to, from) in to.iter_mut().zip(std::mem::take(pixel).to_le_bytes()) {
                    *to += u16::from(from);
                }
            }
            (left, right) = (left.min(l), right.max(r));
        }
        for x in left / n..right.div_ceil(n) {
            let from = std::mem::take(&mut sum[x]);
            for (to, from) in out[(y * w + x) * 4..][..4].iter_mut().zip(from) {
                *to = (from / (n * n) as u16) as u8;
            }
        }
    }
    out
}
/// The left and right edge of a convex outline at height `y`.
fn across(points: &[[f32; 2]], y: f32) -> [f32; 2] {
    let mut span = [f32::MAX, f32::MIN];
    let mut from = points[points.len() - 1];
    for &to in points {
        // Always from the upper end, so both neighbours of an edge get the same number.
        let (a, b) = if from[1] <= to[1] {
            (from, to)
        } else {
            (to, from)
        };
        if a[1] <= y && y < b[1] {
            let x = a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            span = [span[0].min(x), span[1].max(x)];
        }
        from = to;
    }
    span
}
/// A soft round light over premultiplied pixels.
fn light(
    out: &mut [u8],
    [w, h]: [usize; 2],
    at: [f32; 2],
    radius: f32,
    colour: [u8; 3],
    alpha: f32,
) {
    let range = |c: f32, max: usize| {
        ((c - radius).max(0.) as usize).min(max)..((c + radius).ceil().max(0.) as usize).min(max)
    };
    let [red, green, blue] = colour;
    for y in range(at[1], h) {
        for x in range(at[0], w) {
            let away = (x as f32 + 0.5 - at[0]).hypot(y as f32 + 0.5 - at[1]) / radius;
            let a = alpha * (1. - away).max(0.).powi(2);
            let pixel = &mut out[(y * w + x) * 4..][..4];
            for (to, from) in pixel.iter_mut().zip([blue, green, red, 255]) {
                *to = (f32::from(from) * a + f32::from(*to) * (1. - a)).round() as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const BLUE: u32 = 0xff0a84ff;
    fn at(yaw: f32, pitch: f32, lid: f32) -> Laptop {
        let mut l = Laptop::new(1., BLUE, true);
        l.now[..3].copy_from_slice(&[yaw, pitch, lid]);
        l.to = l.now;
        l
    }
    fn settle(l: &mut Laptop) -> usize {
        (0..).take_while(|_| l.step(1. / 120.)).count()
    }

    #[test]
    fn it_never_leaves_its_picture() {
        for yaw in (0..360).step_by(6) {
            for pitch in [TILT.0, 12., 24., TILT.1] {
                for lid in [0., 40., 80., REST[2]] {
                    let shown = frame(&at(yaw as f32, pitch, lid).view(1.));
                    for [x, y] in shown.polys.iter().flat_map(|p| shown.points(p)) {
                        assert!((0. ..=PICTURE[0] as f32).contains(x), "{yaw} {pitch} {lid}");
                        assert!((0. ..=PICTURE[1] as f32).contains(y), "{yaw} {pitch} {lid}");
                    }
                }
            }
        }
    }
    #[test]
    fn the_lid_opens_once_and_then_nothing_moves() {
        let mut l = Laptop::new(1., BLUE, false);
        assert!(l.moving() && l.now[2] == 0.);
        let frames = settle(&mut l);
        assert!((40..240).contains(&frames), "{frames} frames");
        assert!(l.now == REST && l.at_rest() && !l.step(1.));
        let still = Laptop::new(1., BLUE, true);
        assert!(still.at_rest(), "Reduce motion: open from the start");
        assert_eq!(still.still(), l.still());
    }
    #[test]
    fn a_drag_turns_it_and_home_brings_it_back() {
        let mut l = at(REST[0], REST[1], REST[2]);
        l.jump = false;
        for x in 1..=60 {
            l.drag(x as f32 * 10., -500.);
            l.step(1. / 120.);
        }
        assert!(
            !l.at_rest() && l.now[0] > REST[0] + 300. && l.now[1] >= TILT.0 && l.to[1] == TILT.0
        );
        let end = l.to[0];
        l.release();
        assert!(l.to[0] > end, "runs on");
        settle(&mut l);
        l.home();
        assert!((l.now[0] - l.to[0]).abs() <= 180. && !l.boxes().is_empty());
        settle(&mut l);
        assert_eq!((l.now[0] - REST[0]).rem_euclid(360.), 0.);
        l.jump = true;
        l.drag(100., 0.);
        l.release();
        assert_eq!(l.to[0], l.now[0] + 100. * TURN, "Reduce motion: no run-on");
    }
    #[test]
    fn small_parts_win_over_big_ones() {
        let l = Laptop::new(1., BLUE, true);
        let boxes = l.boxes();
        let top = |[x, y]: [f32; 2]| {
            let inside = |&&(_, [l, t, w, h]): &&(Spot, [u32; 4])| {
                let (x, y) = (x as u32, y as u32);
                x >= l && x < l + w && y >= t && y < t + h
            };
            boxes.iter().rev().find(inside).map(|b| b.0)
        };
        let ports = [Part::Power, Part::Hdmi, Part::Audio].map(Spot::Port);
        let inner = Inside::ALL.map(Spot::In);
        for spot in [Spot::Screen].into_iter().chain(ports).chain(inner) {
            assert_eq!(top(l.anchor(spot)), Some(spot));
        }
        let behind = at(180., 20., 110.).boxes();
        assert!(
            !behind
                .iter()
                .any(|b| matches!(b.0, Spot::In(_) | Spot::Screen))
        );
    }
    #[test]
    fn a_part_gives_light_and_the_corners_stay_clear() {
        let mut l = Laptop::new(2., BLUE, true);
        let [w, h] = l.pixels();
        let plain = l.draw(None);
        let pixel = |px: &[u8], [x, y]: [f32; 2]| {
            let i = ((y * 2.) as usize * w as usize + (x * 2.) as usize) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!(plain.len() as u32, w * h * 4);
        assert_eq!(
            (pixel(&plain, [0., 0.]), pixel(&plain, [219., 183.])),
            ([0; 4], [0; 4])
        );
        // Premultiplied everywhere.
        assert!(
            plain
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[..3].iter().all(|c| *c <= p[3]))
        );
        for part in Inside::ALL {
            let spot = Spot::In(part);
            let lit = l.draw(Some(spot));
            // Memory's middle lies between its two strips.
            if part != Inside::Memory {
                assert!(pixel(&lit, l.anchor(spot))[0] > 200, "{part:?}");
            }
            let body = l.anchor(Spot::Screen);
            assert!(pixel(&lit, body)[0] < pixel(&plain, body)[0], "{part:?}");
        }
        let power = l.anchor(Spot::Port(Part::Power));
        assert!(pixel(&plain, power)[0] < 160);
        let charger = |usb_c| Ports {
            ac: Some(true),
            usb_c,
            ..Default::default()
        };
        for kind in [None, Some(true)] {
            l.plug(charger(kind));
            assert!(l.at_rest(), "no socket is claimed");
        }
        l.plug(charger(Some(false)));
        l.jump = false;
        assert!(settle(&mut l) > 10, "the light comes up, it does not pop");
        assert!(pixel(&l.still(), power)[0] > 200, "the plugged-in socket");
        l.plug(Ports::default());
        settle(&mut l);
        assert_eq!(l.still(), plain, "unplugged");
    }
    #[test]
    fn neighbours_leave_no_hairline() {
        let (a, b) = (
            [[3.3, 1.7], [20.1, 9.2], [4.6, 30.3]],
            [[20.1, 9.2], [31.7, 28.8], [4.6, 30.3]],
        );
        let px = raster([36, 36], &[(&a, [200; 3]), (&b, [200; 3])], 4);
        // Along the shared edge every pixel is fully covered.
        for i in 1..40 {
            let t = i as f32 / 41.;
            let (x, y) = (20.1 + (4.6 - 20.1) * t, 9.2 + (30.3 - 9.2) * t);
            if (0.12..0.88).contains(&t) {
                assert_eq!(px[(y as usize * 36 + x as usize) * 4 + 3], 255, "{t}");
            }
        }
    }
}
