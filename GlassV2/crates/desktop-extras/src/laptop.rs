//! The 3D laptop of About This Laptop: `g14_model`'s polygons as a picture, turned by dragging.
//! The model changes shape with every angle, so the compositor cannot turn it: while it moves (the lid
//! opening, a drag) the sheet's loop draws one picture per frame; at rest nothing runs.
use g14_model::{
    Apart, Frame, Inside, PITCH, Part, Piece, View, apart, frame, inner,
    pixels::{light, paste, raster},
    slash,
};
use glass_core::lid_look::{self, Look as LidLook};
use glass_sys::ports::Ports;

/// Its place on the sheet, and the box in the middle of it that the picture fills (DIP).
pub const STAGE: [u32; 2] = [400, 184];
pub const PICTURE: [u32; 2] = [220, 184];
/// The whole stage once 'Look inside' has lifted the laptop apart: it takes the place of the cards.
pub const APART: [u32; 2] = [400, 560];
/// The picture's place in the stage while together.
const LEFT: u32 = (STAGE[0] - PICTURE[0]) / 2;
/// Fits [`PICTURE`] at every turn within [`TILT`] (test `it_never_leaves_its_picture`).
const ZOOM: f32 = 1.4;
/// The same for [`APART`] with all layers out (test `apart_it_never_leaves_its_stage`).
const ZOOM_APART: f32 = 1.1;
/// The middle of the model apart is a little above its turning point.
const DOWN_APART: f32 = 31.;
const TILT: (f32, f32) = (0., 35.);
/// Yaw, pitch, lid, the light in each [`SOCKETS`], then in percent how much of its way out each layer is, lid first.
/// The whole model grows into [`APART`] in step with the lid: on a way of its own it shrank first on the way back, and
/// the lid, still far out, stood above the stage and was cut off.
const REST: [f32; N] = [34., 21., 110., 0., 0., 0., 0., 0., 0., 0., 0.];
const N: usize = 11;
const LAYERS: usize = 6;
/// Seconds between one layer and the next.
const STAGGER: f32 = 0.05;
/// Seconds the words the model grows over, or the light on a layer, have to fade before it moves (`Appear::EXIT`).
const LEAD: f32 = 0.1;
const SOCKETS: [Part; 3] = [Part::Power, Part::Hdmi, Part::Audio];
/// The little screen's picture, pixels.
const SCREEN: [u32; 2] = [480, 300];
/// The lid must be open this far before the screen wakes, and it takes this long.
const WAKES: f32 = 40.;
const WAKE_TAKES: f32 = 0.3;
/// Degrees per DIP of a drag.
const TURN: f32 = 0.6;

/// A part that can be pointed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    In(Inside),
    Screen,
    Port(Part),
    /// Of the laptop apart.
    Piece(Piece),
}
impl Spot {
    /// A steady number for keys: the insides, the screen, the sockets, the pieces.
    pub fn index(self) -> usize {
        let at = |found: Option<usize>| found.unwrap_or(0);
        match self {
            Self::In(part) => at(Inside::ALL.iter().position(|p| *p == part)),
            Self::Screen => 5,
            Self::Port(part) => 6 + at(Part::PORTS.iter().position(|p| *p == part)),
            Self::Piece(piece) => 14 + piece as usize,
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
            Self::Piece(Piece::Display) => "Display",
            Self::Piece(Piece::Keyboard) => "Keyboard",
            Self::Piece(Piece::Mainboard) => "Mainboard",
            Self::Piece(Piece::Chip) => "Chip",
            Self::Piece(Piece::Graphics) => "Graphics",
            Self::Piece(Piece::Fans) => "Fans",
            Self::Piece(Piece::Battery) => "Battery",
            Self::Piece(Piece::Bottom) => "Bottom cover",
        }
    }
}

/// Every number of [`REST`] is on a spring of its own.
pub struct Laptop {
    now: [f32; N],
    speed: [f32; N],
    to: [f32; N],
    /// Asked to be apart.
    inside: bool,
    /// Has been apart since About opened.
    been: bool,
    /// Nothing of the model lies on the title or on the cards under it.
    clear: bool,
    /// [`LEAD`] at the speed of the sheet's animations.
    pub lead: f32,
    /// Seconds until each layer is told to leave or come back.
    late: [f32; 5],
    /// Apart and still: a point on each piece that shows.
    spots: Vec<(Piece, [f32; 2])>,
    /// Where the pointer rests on the stage, and the piece there (or the one Tab chose).
    aim: Option<[f32; 2]>,
    over: Option<Piece>,
    /// Yaw and pitch where the drag began.
    held: Option<[f32; 2]>,
    /// Pixels per DIP.
    scale: f32,
    accent: u32,
    /// Reduce motion or animations off: no turning, no lid.
    jump: bool,
    sockets: Option<Sockets>,
    still: std::sync::Arc<[u8]>,
    /// What the little screen shows, BGRA of [`SCREEN`]; None: it stays blue.
    screen: Option<Vec<u8>>,
    coming: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
    /// 0 blue, 1 the picture.
    on: f32,
    /// Turned to the lid light: what the strip shows now.
    light: Option<Option<LidLook>>,
    /// Milliseconds into the light's pattern.
    ms: f32,
    /// On battery or under Energy Saver: the pattern holds after 10 s.
    saving: bool,
}
impl Laptop {
    /// The lid starts shut and opens with the sheet, except with `jump`.
    pub fn new(scale: f32, accent: u32, jump: bool) -> Self {
        let mut laptop = Self {
            now: REST,
            speed: [0.; N],
            to: REST,
            inside: false,
            been: false,
            clear: true,
            lead: LEAD,
            late: [0.; 5],
            spots: vec![],
            aim: None,
            over: None,
            held: None,
            scale,
            accent,
            jump,
            sockets: None,
            still: [].into(),
            screen: None,
            coming: None,
            on: 0.,
            light: None,
            ms: 0.,
            saving: false,
        };
        if !jump {
            laptop.now[2] = 0.;
        }
        laptop.redraw();
        laptop
    }
    fn redraw(&mut self) {
        self.still = self.paint(None, if self.moving() { 2 } else { 4 });
        self.spots.clear();
        if self.big() && !self.moving() {
            self.spots = self.apart(1.).spots(5.);
        }
        self.aimed();
    }
    /// 'Look inside': the layers leave one after the other, lid first. Again: they come back, the last one first.
    pub fn toggle(&mut self) {
        let lead = if self.clear || self.over.is_some() {
            self.lead
        } else {
            0.
        };
        (self.inside, self.been, self.clear) = (!self.inside, true, false);
        if self.jump {
            self.to[LAYERS..].fill(if self.inside { 100. } else { 0. });
        } else {
            let turn = |i: usize| if self.inside { i } else { 4 - i };
            // (never 0: `step` counts it down and then sends the layer)
            self.late = std::array::from_fn(|i| lead + turn(i) as f32 * STAGGER + 0.001);
        }
        // The big picture may be laid out before the next frame.
        self.redraw();
    }
    pub fn inside(&self) -> bool {
        self.inside
    }
    /// The model has the whole stage, on the way out and back too.
    pub fn big(&self) -> bool {
        self.inside || self.now[LAYERS..] != REST[LAYERS..]
    }
    /// The title and the cards stand under the stage.
    pub fn cards(&self) -> bool {
        self.clear
    }
    /// It came back together: the cards return, they do not open with the sheet.
    pub fn been(&self) -> bool {
        self.been
    }
    pub fn jumps(&self) -> bool {
        self.jump
    }
    /// Everything a new layout of the sheet depends on.
    pub fn scene(&self) -> (bool, bool, bool, bool, Option<Piece>) {
        let (big, cards) = (self.big(), self.cards());
        (self.at_rest(), self.inside, big, cards, self.over)
    }
    /// The size of the picture and its place in the stage.
    pub fn place(&self) -> [u32; 4] {
        if self.big() {
            [0, 0, APART[0], APART[1]]
        } else {
            [LEFT, 0, PICTURE[0], PICTURE[1]]
        }
    }
    /// The pointer is here on the stage (DIP), or has left it.
    pub fn point(&mut self, at: Option<[f32; 2]>) {
        self.aim = at;
        self.aimed();
    }
    fn aimed(&mut self) {
        let still = self.big() && self.at_rest();
        self.over = self
            .aim
            .filter(|_| still)
            .and_then(|at| self.apart(1.).piece(at));
    }
    /// The keyboard chose this piece.
    pub fn focus(&mut self, spot: Option<Spot>) {
        self.aim = None;
        self.over = match spot {
            Some(Spot::Piece(piece)) => Some(piece),
            _ => None,
        };
    }
    pub fn over(&self) -> Option<Spot> {
        self.over.map(Spot::Piece)
    }
    /// Pixels of the picture's box at the current scale.
    pub fn pixels(&self) -> [u32; 2] {
        let [_, _, w, h] = self.place();
        [w, h].map(|v| (v as f32 * self.scale).round() as u32)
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
        self.now != self.to || self.late.iter().any(|t| *t > 0.) || self.on != self.wakes()
    }
    /// How far the screen's picture should be shown.
    fn wakes(&self) -> f32 {
        f32::from(u8::from(self.screen.is_some() && self.now[2] > WAKES))
    }
    /// The picture the little screen shows from now.
    pub fn show(&mut self, screen: Vec<u8>) {
        if screen.len() == (SCREEN[0] * SCREEN[1] * 4) as usize {
            self.screen = Some(screen);
        }
    }
    /// 'Lid light': turns to the lid, where the strip plays `look`; again: back to the front.
    pub fn toggle_light(&mut self, look: Option<LidLook>) {
        if self.light.take().is_none() {
            (self.light, self.ms) = (Some(look), 0.);
            let turns = ((self.now[0] - REST[0]) / 360.).round();
            self.to[..2].copy_from_slice(&[REST[0] + 180. + turns * 360., REST[1]]);
        } else {
            self.home();
        }
        if self.jump {
            (self.now, self.speed) = (self.to, [0.; N]);
        }
        self.redraw();
    }
    pub fn lit(&self) -> bool {
        self.light.is_some()
    }
    /// The words under the model while it shows its lid light.
    pub fn light_words(&self) -> Option<String> {
        self.light.map(|look| match look {
            None => "Lid light not known".into(),
            Some(LidLook::Off) => "Lid light is off".into(),
            Some(look) => format!("Lid light: {}", look.words()),
        })
    }
    /// The strip's pattern runs: not Off or Static, not with Reduce motion, and on battery for
    /// 10 s only.
    pub fn playing(&self) -> bool {
        matches!(self.light, Some(Some(LidLook::Show { pattern, .. })) if usize::from(pattern) != slash::STATIC)
            && !self.jump
            && (!self.saving || self.ms < 10_000.)
    }
    /// How bright each of the seven segments is.
    fn segments(&self) -> [f32; 7] {
        match self.light {
            None => [1.; 7],
            Some(None) => [0.15; 7],
            Some(Some(LidLook::Off)) => [0.; 7],
            Some(Some(LidLook::Show {
                pattern,
                brightness,
                pause,
            })) => {
                let by = 0.25 + 0.25 * f32::from(brightness);
                let ms = if self.jump { 0 } else { self.ms as u64 };
                let levels = if self.jump {
                    [1.; 7]
                } else {
                    slash::levels(pattern.into(), ms, pause)
                };
                levels.map(|v| v * by)
            }
            Some(Some(LidLook::Bar { level, brightness })) => {
                let by = 0.25 + 0.25 * f32::from(brightness);
                std::array::from_fn(|i| (f32::from(level) / 4. - i as f32).clamp(0., 1.) * by)
            }
        }
    }
    pub fn at_rest(&self) -> bool {
        self.held.is_none() && !self.moving()
    }
    /// Light the sockets in use, now and whenever something is plugged in or out.
    pub fn watch(&mut self) {
        self.sockets = Some(Sockets::new());
        let (tx, rx) = std::sync::mpsc::channel();
        self.coming = Some(rx);
        let wake = glass_sys::preview::wake();
        std::thread::spawn(move || {
            if let Some(picture) = desktop_picture() {
                let _ = tx.send(picture);
                wake()
            }
        });
    }
    /// Called on every wake of the sheet.
    pub fn look(&mut self) {
        if let Some(picture) = self.coming.as_ref().and_then(|c| c.try_recv().ok()) {
            self.coming = None;
            self.show(picture);
        }
        if self.light.is_some() {
            self.saving = glass_sys::status::power().is_ok_and(|p| p.ac == Some(false) || p.saver);
        }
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
        for (to, on) in self.to[3..LAYERS].iter_mut().zip(used) {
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
        let playing = self.playing();
        if playing {
            self.ms += dt * 1000.;
        }
        if !self.moving() {
            if playing {
                self.redraw();
            }
            return playing;
        }
        for (late, to) in self.late.iter_mut().zip(&mut self.to[LAYERS..]) {
            if *late > 0. {
                *late -= dt;
                if *late <= 0. {
                    *to = if self.inside { 100. } else { 0. };
                }
            }
        }
        for i in 0..self.now.len() {
            // What the hand holds follows it closely.
            let response = if self.held.is_some() && i < LAYERS {
                0.12
            } else {
                0.55
            };
            let rate = std::f32::consts::TAU / response;
            // A critically damped spring, exact for any step.
            let away = self.now[i] - self.to[i];
            let push = (self.speed[i] + rate * away) * dt;
            let fade = (-rate * dt).exp();
            self.now[i] = self.to[i] + (away + push) * fade;
            self.speed[i] = (self.speed[i] - rate * push) * fade;
            // The light of a socket always fades: that is no movement.
            if self.jump && !(3..LAYERS).contains(&i)
                || (self.now[i] - self.to[i]).abs() < 0.02 && self.speed[i].abs() < 0.5
            {
                (self.now[i], self.speed[i]) = (self.to[i], 0.);
            }
        }
        // The screen wakes once the lid is up; with Reduce motion at once.
        let wakes = self.wakes();
        let by = if self.jump { 1. } else { dt / WAKE_TAKES };
        self.on += (wakes - self.on).clamp(-by, by);
        // Once clear it stays so: a drag of the last bit does not take the words away again.
        self.clear = self.clear || (!self.inside && self.bottom() <= STAGE[1] as f32);
        self.redraw();
        true
    }
    /// The lowest point of the model on the stage.
    fn bottom(&self) -> f32 {
        let shown = self.apart(1.).frame;
        let points = shown.polys.iter().flat_map(|p| shown.points(p));
        points.fold(0., |low, p| p[1].max(low))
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
    /// The layers on the big stage. Together they stand exactly where the small picture stood.
    fn apart(&self, scale: f32) -> Apart {
        let grown = self.now[LAYERS] / 100.;
        let on = |from: f32, to: f32| from + (to - from) * grown;
        let [w, h] = APART.map(|v| v as f32);
        // The zoom counts from the shorter side of the box.
        let zoom = ZOOM * PICTURE[1] as f32 / w;
        let view = View {
            zoom: on(zoom, ZOOM_APART),
            width: w * scale,
            height: h * scale,
            ..self.view(scale)
        };
        let share = std::array::from_fn(|i| self.now[LAYERS + i] / 100.);
        let mut out = apart(&view, share);
        let up = on(PICTURE[1] as f32 / 2. - h / 2., DOWN_APART);
        out.shift([0., up * scale]);
        out
    }
    /// The parts that can be pointed at now, with their boxes inside [`PICTURE`] (x, y, width, height),
    /// big ones first: a later box wins the pointer.
    pub fn boxes(&self) -> Vec<(Spot, [u32; 4])> {
        if self.big() {
            // For the keyboard; under the pointer the picture itself is asked (`point`).
            let small = |[x, y]: [f32; 2]| [x as u32 - 1, y as u32 - 1, 3, 3];
            let spots = self.spots.iter();
            return spots.map(|&(p, at)| (Spot::Piece(p), small(at))).collect();
        }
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
            Spot::Piece(piece) => {
                let found = self.spots.iter().find(|s| s.0 == piece);
                found.map_or([0.; 2], |s| s.1)
            }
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
        let (shown, pieces) = if self.big() {
            let Apart { frame, pieces } = self.apart(self.scale);
            (frame, pieces)
        } else {
            (frame(&view), vec![])
        };
        let accent = rgb(self.accent);
        let lit: Vec<_> = match spot {
            Some(Spot::In(part)) => inner(&view, part).collect(),
            _ => vec![],
        };
        let segments = self.segments();
        let mut segment = 0;
        let mut strip = vec![];
        let mut shapes: Vec<(&[[f32; 2]], [u8; 3])> = shown
            .polys
            .iter()
            .enumerate()
            .map(|(i, poly)| {
                let mut colour = match spot {
                    None => poly.colour,
                    Some(Spot::Piece(piece)) if pieces.get(i) == Some(&piece) => {
                        mix(poly.colour, accent, 0.5)
                    }
                    Some(Spot::Screen) if poly.part == Part::Screen => mix(accent, [255; 3], 0.25),
                    Some(Spot::Port(port)) if poly.part == port => accent,
                    Some(Spot::In(_)) => mix(poly.colour, [0x20, 0x2c, 0x40], 0.62),
                    _ => mix(poly.colour, [0x10, 0x14, 0x1c], 0.3),
                };
                if self.light.is_some() && poly.part == Part::LidStrip && poly.glow {
                    let level = segments.get(segment).copied().unwrap_or(0.);
                    colour = mix([0x3a, 0x3d, 0x44], colour, level);
                    strip.push((middle(shown.points(poly).iter().copied()), level));
                    segment += 1;
                }
                (shown.points(poly), colour)
            })
            .collect();
        let bright = mix(accent, [255; 3], 0.2);
        shapes.extend(lit.iter().map(|quad| (&quad[..], bright)));
        let [w, h] = self.pixels().map(|v| v as usize);
        // (the model apart has its lid on top: the picture goes with it)
        let mut out = self.pictured([w, h], &shapes, fine, &shown, spot);
        for (at, level) in strip {
            if level > 0. {
                light(
                    &mut out,
                    [w, h],
                    at,
                    9. * self.scale,
                    [255; 3],
                    0.55 * level,
                );
            }
        }
        let mut glow = |at: [f32; 2], dip: f32, alpha: f32| {
            light(&mut out, [w, h], at, dip * self.scale, accent, alpha)
        };
        for (port, on) in SOCKETS.into_iter().zip(&self.now[3..LAYERS]) {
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
    /// `shapes` as pixels, with the desktop's picture lying on the screen.
    fn pictured(
        &self,
        size: [usize; 2],
        shapes: &[(&[[f32; 2]], [u8; 3])],
        fine: usize,
        shown: &Frame,
        spot: Option<Spot>,
    ) -> Vec<u8> {
        let screen = shown
            .screen()
            .zip(self.screen.as_ref())
            .filter(|_| self.on > 0. && spot != Some(Spot::Screen));
        let Some(((at, corners), picture)) = screen else {
            return raster(size, shapes, fine);
        };
        // What was drawn before the screen, the picture on it, then what lies in front.
        let mut out = raster(size, &shapes[..=at], fine);
        let share = glass_ui::Curve::Out.at(self.on) * if spot.is_some() { 0.6 } else { 1. };
        let small = [SCREEN[0] as usize, SCREEN[1] as usize];
        paste(
            &mut out,
            size,
            shapes[at].0,
            corners,
            (picture, small),
            share,
        );
        let over = raster(size, &shapes[at + 1..], fine);
        for (to, over) in out
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(over.as_chunks::<4>().0)
        {
            let under = 255 - u32::from(over[3]);
            for (to, over) in to.iter_mut().zip(over) {
                *to = (u32::from(*over) + (u32::from(*to) * under + 127) / 255).min(255) as u8;
            }
        }
        out
    }
}

/// The desktop as it looks now: the moving scene if one is on, else the Windows picture.
fn desktop_picture() -> Option<Vec<u8>> {
    let _com = glass_sys::status::Worker::new().ok()?;
    let settings = glass_core::shared().ok()?;
    let moving = matches!(settings.get("velvet_wallpaper"), Some("1" | "true" | "on"));
    moving
        .then(|| crate::velvet::still(settings.get("wall_scene").unwrap_or("velvet"), SCREEN))
        .flatten()
        .or_else(|| glass_sys::wallpaper::small(SCREEN))
}
/// What the strip shows now, as ModePicker last wrote it.
pub fn lid_now() -> Option<LidLook> {
    lid_look::read_now(&lid_look::now_path()?)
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
    /// Over a dark grey, to be looked at in `GLASS_V6_PROOF`.
    fn proof(l: &Laptop, name: &str) {
        let Some(dir) = std::env::var_os("GLASS_V6_PROOF") else {
            return;
        };
        let [w, h] = l.pixels();
        let mut px = l.still().to_vec();
        for p in px.as_chunks_mut::<4>().0 {
            let under = 255 - u32::from(p[3]);
            for c in p.iter_mut().take(3) {
                *c = (u32::from(*c) + 50 * under / 255).min(255) as u8;
            }
            p[3] = 255;
        }
        let _com = glass_sys::status::Worker::new().expect("COM");
        let file = std::path::PathBuf::from(dir).join(name);
        glass_ui::diagnostics::png(&file, w, h, px).expect("proof picture");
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
    /// Apart (or, with `share` below 100, on the way) at any turn.
    fn lifted(yaw: f32, pitch: f32, share: f32) -> Laptop {
        let mut l = at(yaw, pitch, REST[2]);
        l.inside = true;
        l.now[LAYERS..].fill(share);
        l.to = l.now;
        l.redraw();
        l
    }
    #[test]
    fn apart_it_never_leaves_its_stage() {
        let mut l = at(REST[0], REST[1], REST[2]);
        for yaw in (0..360).step_by(6) {
            for pitch in [TILT.0, 12., REST[1], TILT.1] {
                for share in [0., 40., 100.] {
                    (l.now[0], l.now[1]) = (yaw as f32, pitch);
                    l.now[LAYERS..].fill(share);
                    let shown = l.apart(1.).frame;
                    for [x, y] in shown.polys.iter().flat_map(|p| shown.points(p)) {
                        assert!((0. ..=APART[0] as f32).contains(x), "{yaw} {pitch} {x}");
                        assert!((0. ..=APART[1] as f32).contains(y), "{yaw} {pitch} {y}");
                    }
                }
            }
        }
    }
    /// On the way too, where the layers are not equally far, and it keeps off the title and the cards.
    #[test]
    fn on_its_way_it_is_never_cut_and_never_on_the_words() {
        for yaw in (0..360).step_by(30) {
            for pitch in [TILT.0, REST[1], TILT.1] {
                let mut l = at(yaw as f32, pitch, REST[2]);
                (l.jump, l.scale) = (false, 0.1);
                for inside in [true, false] {
                    l.toggle();
                    let mut ms = 0.;
                    while l.step(1. / 60.) {
                        ms += 1000. / 60.;
                        let shown = l.apart(1.).frame;
                        for [x, y] in shown.polys.iter().flat_map(|p| shown.points(p)) {
                            let on = (0. ..=APART[0] as f32).contains(x)
                                && (0. ..=APART[1] as f32).contains(y);
                            assert!(on, "{inside} {yaw} {pitch} {ms} ms: {x} {y}");
                        }
                        let words = l.cards() || inside && ms < 120.;
                        let low = l.bottom();
                        assert!(
                            !words || low <= STAGE[1] as f32,
                            "{inside} {yaw} {pitch} {ms} ms: {low}"
                        );
                    }
                    assert_eq!(l.cards(), !inside);
                }
            }
        }
    }
    #[test]
    fn the_layers_leave_one_by_one_and_come_back_in_reverse() {
        let mut l = Laptop::new(1., BLUE, true);
        l.jump = false;
        let before = l.still();
        l.toggle();
        assert!(l.big() && l.inside() && !l.cards() && l.moving());
        // The first big picture is the small one, where it stood.
        let [w, h] = l.pixels().map(|v| v as usize);
        assert_eq!([w as u32, h as u32], APART);
        let still = l.still();
        let (small, big) = (before.as_chunks::<4>().0, still.as_chunks::<4>().0);
        let far = |x: usize, y: usize| {
            let a = small[y * PICTURE[0] as usize + x];
            let b = big[y * w + x + LEFT as usize];
            (0..4).any(|i| a[i].abs_diff(b[i]) > 70)
        };
        let all = (PICTURE[0] * PICTURE[1]) as usize;
        let other = (0..all).filter(|i| far(i % PICTURE[0] as usize, i / PICTURE[0] as usize));
        let other = other.count();
        assert!(other * 100 < all, "{other} of {all} pixels jump");

        let share = |l: &Laptop| -> [f32; 5] { std::array::from_fn(|i| l.now[LAYERS + i]) };
        let mut frames = 0;
        while l.step(1. / 120.) {
            frames += 1;
            let s = share(&l);
            assert!(s.is_sorted_by(|a, b| a >= b), "the lid first: {s:?}");
            assert_eq!(l.over(), None);
            if frames == 32 {
                assert!(s[0] > s[4] + 30., "{s:?}");
            }
        }
        assert!((60..240).contains(&frames), "{frames} frames");
        assert!(share(&l) == [100.; 5] && l.at_rest() && !l.step(1.));
        assert_eq!(l.spots.len(), Piece::ALL.len(), "every piece shows");

        l.toggle();
        assert!(l.big() && !l.inside() && !l.cards(), "the cards wait");
        for _ in 0..20 {
            l.step(1. / 120.);
        }
        let s = share(&l);
        assert!(s.is_sorted_by(|a, b| a >= b) && s[0] > s[4] + 30., "{s:?}");
        // Changed his mind half way: it goes on from where it is.
        l.toggle();
        assert_eq!(share(&l), s);
        l.step(1. / 120.);
        assert!((0..5).all(|i| (share(&l)[i] - s[i]).abs() < 8.));
        settle(&mut l);
        assert_eq!(share(&l), [100.; 5]);
        l.toggle();
        let mut cards = 0;
        while l.step(1. / 120.) {
            cards += usize::from(l.cards());
        }
        assert!(cards > 5, "they come in before the last frames");
        assert!(!l.big() && l.cards() && l.at_rest());
        assert_eq!(l.still(), before, "as if nothing had happened");
    }
    #[test]
    fn reduce_motion_has_it_apart_at_once() {
        let mut l = Laptop::new(1., BLUE, true);
        for _ in 0..2 {
            l.toggle();
            assert!(l.step(1. / 120.) && l.at_rest() && !l.step(1. / 120.));
            assert_eq!(l.big(), l.inside());
        }
        assert!(!l.big());
    }
    #[test]
    fn the_pointer_finds_the_layer_under_it() {
        let mut l = lifted(REST[0], REST[1], 100.);
        for (piece, at) in l.spots.clone() {
            l.point(Some(at));
            assert_eq!(l.over(), Some(Spot::Piece(piece)));
            // The one pointed at takes the accent, the others go darker.
            let lit = l.draw(l.over());
            let i = (at[1] as usize * APART[0] as usize + at[0] as usize) * 4;
            assert!(lit[i] > l.still()[i].saturating_add(20), "{piece:?}");
        }
        l.point(Some([1., 1.]));
        assert_eq!(l.over(), None, "beside it");
        let fans = l.spots.iter().find(|s| s.0 == Piece::Fans).map(|s| s.1);
        l.point(fans);
        // Nothing is named while it turns; at rest again it looks where the pointer is now.
        l.jump = false;
        l.drag(300., 0.);
        l.step(1. / 120.);
        assert_eq!(l.over(), None);
        l.release();
        settle(&mut l);
        let under = fans.and_then(|at| l.apart(1.).piece(at));
        assert_eq!(l.over(), under.map(Spot::Piece));
        l.focus(Some(Spot::Piece(Piece::Battery)));
        assert_eq!(l.over(), Some(Spot::Piece(Piece::Battery)));
        l.point(None);
        assert_eq!(l.over(), None);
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
    fn the_screen_wakes_with_the_desktop_on_it() {
        let red: Vec<u8> = [0, 0, 255, 255].repeat((SCREEN[0] * SCREEN[1]) as usize);
        let pixel = |px: &[u8], [x, y]: [f32; 2]| {
            let i = (y as usize * PICTURE[0] as usize + x as usize) * 4;
            [px[i + 2], px[i + 1], px[i]]
        };
        let mut l = Laptop::new(1., BLUE, false);
        let plain = Laptop::new(1., BLUE, true).still();
        l.show(red.clone());
        assert!(l.step(1. / 120.) && l.on == 0., "not while the lid is shut");
        settle(&mut l);
        proof(&l, "laptop-screen.png");
        let at = l.anchor(Spot::Screen);
        let lit = pixel(&l.still(), at);
        assert!(l.on == 1. && lit[0] > 200 && lit[2] < 60, "{lit:?}");
        assert!(pixel(&plain, at)[2] > lit[2], "blue before");
        // The port light and the rest of the model are as before.
        let base = l.anchor(Spot::In(Inside::Battery));
        assert_eq!(pixel(&l.still(), base), pixel(&plain, base));
        // Reduce motion: at once. From behind there is no screen to show it on.
        let mut still = Laptop::new(1., BLUE, true);
        still.show(red);
        assert!(still.step(1. / 120.) && still.on == 1. && still.at_rest());
        still.toggle_light(None);
        assert!(
            still
                .still()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[2] < 200 || p[0] > 100)
        );
    }
    #[test]
    fn the_lid_light_turns_to_us_and_plays() {
        let mut l = Laptop::new(2., BLUE, true);
        l.jump = false;
        let show = |pattern| {
            Some(LidLook::Show {
                pattern,
                brightness: 3,
                pause: 0,
            })
        };
        l.toggle_light(show(0));
        assert_eq!(l.light_words().as_deref(), Some("Lid light: Bounce · High"));
        assert!(l.playing() && l.lit());
        for _ in 0..200 {
            l.step(1. / 120.);
        }
        assert!((l.now[0] - REST[0] - 180.).abs() < 1., "turned to the lid");
        assert!(l.at_rest(), "a playing light is no movement of the model");
        proof(&l, "laptop-lid-light.png");
        let one = l.still();
        assert!(l.step(0.2) && one != l.still(), "the light moves");
        // Battery: it holds after 10 s.
        l.saving = true;
        l.ms = 10_000.;
        assert!(!l.playing() && !l.step(0.2));
        // Static and Off draw once.
        for look in [show(slash::STATIC as u8), Some(LidLook::Off), None] {
            l.toggle_light(look);
            l.toggle_light(look);
            assert!(!l.playing(), "{look:?}");
        }
        assert_eq!(l.light_words().as_deref(), Some("Lid light not known"));
        l.toggle_light(None);
        assert_eq!(l.light_words(), None);
        settle(&mut l);
        assert_eq!((l.now[0] - REST[0]).rem_euclid(360.), 0.);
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
}
