//! The small Earth beside "time in Tokyo": the cities Spotlight knows, where the sun stands, and the
//! picture of a ball of dots. Pure; the window draws and paces it.
//!
//! The ball's own space: y through the North Pole, z out of the Gulf of Guinea (0 N, 0 E), x to the
//! east of it. All sizes are in radii.
use std::sync::OnceLock;

mod map;

pub struct City {
    names: &'static [&'static str],
    pub zone: &'static str,
    /// Latitude and longitude in degrees, north and east positive.
    pub at: [f32; 2],
}
const fn city(names: &'static [&'static str], zone: &'static str, lat: f32, lon: f32) -> City {
    City {
        names,
        zone,
        at: [lat, lon],
    }
}
const GMT: &str = "GMT Standard Time";
const EASTERN: &str = "Eastern Standard Time";
const PACIFIC: &str = "Pacific Standard Time";
const CENTRAL: &str = "Central Standard Time";
const GULF: &str = "Arabian Standard Time";
const PAKISTAN: &str = "Pakistan Standard Time";
const INDIA: &str = "India Standard Time";
const CHINA: &str = "China Standard Time";
const SINGAPORE: &str = "Singapore Standard Time";
const SYDNEY: &str = "AUS Eastern Standard Time";
const NZ: &str = "New Zealand Standard Time";
const EUROPE: &str = "W. Europe Standard Time";
const TURKEY: &str = "Turkey Standard Time";
const ARAB: &str = "Arab Standard Time";
const BRAZIL: &str = "E. South America Standard Time";
const SOUTH_AFRICA: &str = "South Africa Standard Time";
const EAST_AFRICA: &str = "E. Africa Standard Time";
const SE_ASIA: &str = "SE Asia Standard Time";
const ISRAEL: &str = "Israel Standard Time";
const GREENWICH: &str = "Greenwich Standard Time";
/// Every city "time in ..." answers, with its Windows time zone and its place.
const CITIES: &[City] = &[
    city(&["tokyo", "japan"], "Asia/Tokyo", 35.7, 139.7),
    city(&["osaka"], "Asia/Tokyo", 34.7, 135.5),
    city(&["london", "uk"], GMT, 51.5, -0.1),
    city(&["dublin"], GMT, 53.3, -6.3),
    city(&["lisbon"], GMT, 38.7, -9.1),
    city(&["new york", "nyc"], EASTERN, 40.7, -74.0),
    city(&["toronto"], EASTERN, 43.7, -79.4),
    city(&["miami"], EASTERN, 25.8, -80.2),
    city(&["boston"], EASTERN, 42.4, -71.1),
    city(&["washington"], EASTERN, 38.9, -77.0),
    city(&["los angeles", "la"], PACIFIC, 34.1, -118.2),
    city(&["san francisco"], PACIFIC, 37.8, -122.4),
    city(&["seattle"], PACIFIC, 47.6, -122.3),
    city(&["vancouver"], PACIFIC, 49.3, -123.1),
    city(&["chicago"], CENTRAL, 41.9, -87.6),
    city(&["dallas"], CENTRAL, 32.8, -96.8),
    city(&["houston"], CENTRAL, 29.8, -95.4),
    city(&["denver"], "Mountain Standard Time", 39.7, -105.0),
    city(&["dubai", "uae"], GULF, 25.2, 55.3),
    city(&["abu dhabi"], GULF, 24.5, 54.4),
    city(&["karachi", "pakistan"], PAKISTAN, 24.9, 67.0),
    city(&["lahore"], PAKISTAN, 31.5, 74.3),
    city(&["islamabad"], PAKISTAN, 33.7, 73.1),
    city(&["delhi", "new delhi", "india"], INDIA, 28.6, 77.2),
    city(&["mumbai"], INDIA, 19.1, 72.9),
    city(&["kolkata"], INDIA, 22.6, 88.4),
    city(&["bangalore"], INDIA, 13.0, 77.6),
    city(&["dhaka"], "Bangladesh Standard Time", 23.8, 90.4),
    city(&["beijing", "china"], CHINA, 39.9, 116.4),
    city(&["shanghai"], CHINA, 31.2, 121.5),
    city(&["hong kong"], CHINA, 22.3, 114.2),
    city(&["singapore"], SINGAPORE, 1.4, 103.8),
    city(&["kuala lumpur"], SINGAPORE, 3.1, 101.7),
    city(&["manila"], SINGAPORE, 14.6, 121.0),
    city(&["sydney"], SYDNEY, -33.9, 151.2),
    city(&["melbourne"], SYDNEY, -37.8, 145.0),
    city(&["canberra"], SYDNEY, -35.3, 149.1),
    city(&["auckland"], NZ, -36.8, 174.8),
    city(&["wellington"], NZ, -41.3, 174.8),
    city(&["paris"], EUROPE, 48.9, 2.4),
    city(&["berlin"], EUROPE, 52.5, 13.4),
    city(&["rome"], EUROPE, 41.9, 12.5),
    city(&["madrid"], EUROPE, 40.4, -3.7),
    city(&["amsterdam"], EUROPE, 52.4, 4.9),
    city(&["vienna"], EUROPE, 48.2, 16.4),
    city(&["zurich"], EUROPE, 47.4, 8.5),
    city(&["stockholm"], EUROPE, 59.3, 18.1),
    city(&["oslo"], EUROPE, 59.9, 10.8),
    city(&["istanbul"], TURKEY, 41.0, 29.0),
    city(&["ankara"], TURKEY, 39.9, 32.9),
    city(&["moscow"], "Russian Standard Time", 55.8, 37.6),
    city(&["cairo"], "Egypt Standard Time", 30.0, 31.2),
    city(&["riyadh"], ARAB, 24.7, 46.7),
    city(&["doha"], ARAB, 25.3, 51.5),
    city(&["kuwait"], ARAB, 29.4, 48.0),
    city(&["baghdad"], ARAB, 33.3, 44.4),
    city(&["mecca"], ARAB, 21.4, 39.8),
    city(&["tehran"], "Iran Standard Time", 35.7, 51.4),
    city(&["kabul"], "Afghanistan Standard Time", 34.5, 69.2),
    city(
        &["mexico city"],
        "Central Standard Time (Mexico)",
        19.4,
        -99.1,
    ),
    city(&["sao paulo", "são paulo"], BRAZIL, -23.6, -46.6),
    city(&["rio"], BRAZIL, -22.9, -43.2),
    city(&["johannesburg"], SOUTH_AFRICA, -26.2, 28.0),
    city(&["cape town"], SOUTH_AFRICA, -33.9, 18.4),
    city(&["lagos"], "W. Central Africa Standard Time", 6.5, 3.4),
    city(&["nairobi"], EAST_AFRICA, -1.3, 36.8),
    city(&["addis ababa"], EAST_AFRICA, 9.0, 38.8),
    city(&["seoul"], "Korea Standard Time", 37.6, 127.0),
    city(&["bangkok"], SE_ASIA, 13.8, 100.5),
    city(&["jakarta"], SE_ASIA, -6.2, 106.8),
    city(&["hanoi"], SE_ASIA, 21.0, 105.8),
    city(&["jerusalem"], ISRAEL, 31.8, 35.2),
    city(&["tel aviv"], ISRAEL, 32.1, 34.8),
    city(&["reykjavik"], GREENWICH, 64.1, -21.9),
    city(&["accra"], GREENWICH, 5.6, -0.2),
];
pub(crate) fn named(name: &str) -> Option<&'static City> {
    CITIES.iter().find(|c| c.names.contains(&name))
}

type V3 = [f32; 3];
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
/// The way from the middle of the Earth to a place.
pub fn direction([lat, lon]: [f32; 2]) -> V3 {
    let ((sa, ca), (so, co)) = (lat.to_radians().sin_cos(), lon.to_radians().sin_cos());
    [ca * so, sa, ca * co]
}
/// Where the sun stands straight overhead: latitude and longitude. The Astronomical Almanac's
/// short formula, good to about 0.01 degrees in this century.
pub fn sun(unix: i64) -> [f32; 2] {
    // Days since noon on 1 January 2000.
    let days = unix as f64 / 86400. - 10957.5;
    let mean = (357.528 + 0.985_600_3 * days).to_radians();
    let along = 280.460 + 0.985_647_4 * days + 1.915 * mean.sin() + 0.020 * (2. * mean).sin();
    let (along, tilt) = (along.to_radians(), (23.439 - 4e-7 * days).to_radians());
    let lat = (tilt.sin() * along.sin()).asin().to_degrees();
    let right = (tilt.cos() * along.sin()).atan2(along.cos()).to_degrees();
    let turned = 280.460_618_37 + 360.985_647_366_29 * days;
    let lon = (right - turned + 180.).rem_euclid(360.) - 180.;
    [lat as f32, lon as f32]
}
/// The sun's height over a place: 1 straight above, 0 on the day and night line, below 0 at night.
pub fn height(place: [f32; 2], sun: [f32; 2]) -> f32 {
    dot(direction(place), direction(sun))
}

/// How the ball is turned: the latitude and longitude that face the viewer.
struct Turn((f32, f32), (f32, f32));
impl Turn {
    fn new([lat, lon]: [f32; 2]) -> Self {
        Self(
            lat.to_radians().sin_cos(),
            lon.rem_euclid(360.).to_radians().sin_cos(),
        )
    }
    /// Into the viewer's space: x right, y up, z towards the viewer.
    fn place(&self, [x, y, z]: V3) -> V3 {
        let ((sa, ca), (so, co)) = (self.0, self.1);
        let (x, z) = (x * co - z * so, x * so + z * co);
        [x, y * ca - z * sa, y * sa + z * ca]
    }
}

/// The viewer's distance from the middle.
const EYE: f32 = 3.2;
/// The poles never tip over the edge while it is dragged.
const TILT: f32 = 85.;
/// The first city comes round from this far away.
const SPIN: f32 = 150.;
const MOST: f32 = 0.05;

pub struct Globe {
    /// Latitude and longitude in front, each on a spring of its own.
    now: [f32; 2],
    speed: [f32; 2],
    to: [f32; 2],
    city: [f32; 2],
    sun: V3,
    held: Option<[f32; 2]>,
    /// Reduce motion or animations off: it stands turned at once.
    jump: bool,
}
impl Globe {
    pub fn new(city: [f32; 2], unix: i64, jump: bool) -> Self {
        let mut globe = Self {
            now: [city[0] * 0.3, city[1] + SPIN],
            speed: [0.; 2],
            to: city,
            city,
            sun: direction(sun(unix)),
            held: None,
            jump,
        };
        globe.aim(city, unix, jump);
        globe
    }
    /// Another city, or the same one again: it turns on from where it stands, the short way round.
    pub fn aim(&mut self, city: [f32; 2], unix: i64, jump: bool) {
        (self.city, self.sun, self.jump) = (city, direction(sun(unix)), jump);
        self.held = None;
        self.home();
        if jump {
            (self.now, self.speed) = (self.to, [0.; 2]);
        }
    }
    fn home(&mut self) {
        // (the first turn is 150 degrees, so the short way is the way it came)
        let turns = ((self.now[1] - self.city[1]) / 360.).round();
        self.to = [self.city[0], self.city[1] + turns * 360.];
    }
    /// A drag so far, in parts of the ball's drawn radius: what lies under the finger stays there.
    pub fn drag(&mut self, dx: f32, dy: f32) {
        let [lat, lon] = *self.held.get_or_insert(self.now);
        let grip = ((EYE - 1.) / (EYE + 1.)).sqrt().to_degrees();
        // The circles of longitude lie closer together away from the Equator.
        let close = self.city[0].to_radians().cos().max(0.4);
        self.to = [
            (lat + dy * grip).clamp(-TILT, TILT),
            lon - dx * grip / close,
        ];
    }
    /// Let go: it eases back to its city, with the speed it has. True if it was held.
    pub fn release(&mut self) -> bool {
        let held = self.held.take().is_some();
        if held {
            self.home();
        }
        held
    }
    pub fn moving(&self) -> bool {
        self.now != self.to
    }
    /// One frame of `dt` seconds; false at rest.
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.moving() {
            return false;
        }
        let response = if self.held.is_some() { 0.12 } else { 0.9 };
        let (rate, dt) = (std::f32::consts::TAU / response, dt.clamp(0., MOST));
        for i in 0..2 {
            // A critically damped spring, exact for any step.
            let away = self.now[i] - self.to[i];
            let push = (self.speed[i] + rate * away) * dt;
            let fade = (-rate * dt).exp();
            self.now[i] = self.to[i] + (away + push) * fade;
            self.speed[i] = (self.speed[i] - rate * push) * fade;
            if self.jump || (self.now[i] - self.to[i]).abs() < 0.03 && self.speed[i].abs() < 0.5 {
                (self.now[i], self.speed[i]) = (self.to[i], 0.);
            }
        }
        true
    }
}

/// A picture's fixed part: for each of its pixels the point of the ball seen there.
pub struct Canvas {
    side: usize,
    radius: f32,
    seen: Vec<V3>,
    /// What no turn changes at each pixel: the ball's cover, the air's, the haze at the edge and
    /// the light on the glass.
    fixed: Vec<[f32; 4]>,
}
/// Room round the ball for its thin air, as a part of the radius.
const AIR: f32 = 0.09;
/// Half a dot of land, half the city's dot, and how far its light reaches, in radians.
const DOT: f32 = 0.0165;
const CITY: f32 = 0.034;
const GLOW: f32 = 0.17;
impl Canvas {
    /// A square picture of `side` pixels.
    pub fn new(side: u32) -> Self {
        let radius = side as f32 / 2. / (1. + AIR);
        let (step, half) = (Self::pace(radius), side as f32 / 2.);
        let seen: Vec<_> = (0..side * side)
            .map(|i| {
                let [x, y] = [i % side, i / side].map(|v| (v as f32 + 0.5 - half) * step);
                // The line from the eye through this pixel meets the ball.
                let a = 1. + x * x + y * y;
                let under = (EYE * EYE - a * (EYE * EYE - 1.)).max(0.);
                let far = (EYE - under.sqrt()) / a;
                let p = [far * x, -far * y, EYE - far];
                // (past the edge: the way outwards, for the air)
                let size = dot(p, p).sqrt();
                p.map(|v| v / size)
            })
            .collect();
        let fixed = (0..side * side)
            .zip(&seen)
            .map(|(i, p)| {
                let [x, y] = [i % side, i / side].map(|v| v as f32 + 0.5 - half);
                let away = (x * x + y * y).sqrt() - radius;
                let ball = (0.5 - away).clamp(0., 1.);
                let air = (1. - away.max(0.) / (AIR * radius)).max(0.).powi(2) * (1. - ball);
                let rim = 1. - ((EYE * p[2] - 1.) / (EYE - 1.)).clamp(0., 1.);
                // One soft light on the glass, always from the viewer's upper left.
                let shine = dot(*p, [-0.42, 0.56, 0.714]).max(0.).powi(26) * 0.30;
                [ball, air, rim.powi(3), shine]
            })
            .collect();
        Self {
            side: side as usize,
            radius,
            seen,
            fixed,
        }
    }
    /// Pixels from the middle to the ball's edge.
    pub fn radius(&self) -> f32 {
        self.radius
    }
    /// How far one pixel is at distance 1 from the eye.
    fn pace(radius: f32) -> f32 {
        1. / (EYE * EYE - 1.).sqrt() / radius
    }
    /// Where a point in the viewer's space is drawn; None behind the edge.
    fn project(&self, p: V3) -> Option<[f32; 2]> {
        let k = 1. / ((EYE - p[2]) * Self::pace(self.radius));
        let half = self.side as f32 / 2.;
        (p[2] > 1. / EYE).then(|| [half + p[0] * k, half - p[1] * k])
    }
    /// Premultiplied BGRA.
    pub fn paint(&self, globe: &Globe) -> Vec<u8> {
        const BANDS: usize = 4;
        let mut out = vec![0; self.side * self.side * 4];
        let rows = self.side.div_ceil(BANDS);
        // Four threads: one alone takes more than half a frame at 200 %.
        std::thread::scope(|s| {
            for (i, band) in out.chunks_mut(rows * self.side * 4).enumerate() {
                s.spawn(move || self.band(globe, i * rows, band));
            }
        });
        out
    }
    /// The rows of the picture from `top` on, as many as `to` holds.
    fn band(&self, globe: &Globe, top: usize, to: &mut [u8]) {
        let turn = Turn::new(globe.now);
        let sun = turn.place(globe.sun);
        let first = top * self.side;
        let mut out = vec![[0f32; 4]; to.len() / 4];
        let pixels = self.seen[first..].iter().zip(&self.fixed[first..]);
        for (to, (p, &[ball, air, rim, shine])) in out.iter_mut().zip(pixels) {
            if ball + air <= 0. {
                continue;
            }
            let day = daylight(dot(*p, sun));
            let air = air * (0.10 + 0.45 * day);
            // The sea; paler towards the edge, where one looks through more air.
            let sea = mix([10., 18., 46.], [34., 104., 196.], day);
            let sea = mix(sea, [150., 205., 255.], rim * (0.12 + 0.55 * day));
            let sea = mix(sea, [255.; 3], shine);
            let [r, g, b] = sea.map(|v| v * ball);
            *to = [
                r + 120. * air,
                g + 185. * air,
                b + 255. * air,
                255. * (ball + air),
            ];
        }
        for land in dots() {
            let p = turn.place(*land);
            let day = daylight(dot(p, sun));
            let colour = mix([74., 92., 140.], [226., 246., 236.], day);
            self.disc(&mut out, top, p, [DOT, 0.], colour, 0.92);
        }
        let p = turn.place(direction(globe.city));
        self.disc(&mut out, top, p, [GLOW; 2], [255., 170., 60.], 0.75);
        self.disc(&mut out, top, p, [CITY, 0.], [255., 244., 214.], 1.);
        for (to, [r, g, b, a]) in to.as_chunks_mut::<4>().0.iter_mut().zip(out) {
            *to = [b, g, r, a].map(|v| (v + 0.5) as u8);
        }
    }
    /// A round patch lying on the ball: `size` to its edge, faded over `soft` (0: a sharp edge).
    fn disc(
        &self,
        out: &mut [[f32; 4]],
        top: usize,
        p: V3,
        [size, soft]: [f32; 2],
        colour: V3,
        alpha: f32,
    ) {
        let Some(at) = self.project(p) else { return };
        // One pixel as seen in the middle of the ball, in radians.
        let pixel = (EYE - 1.) * Self::pace(self.radius);
        let reach = size / pixel + 1.;
        let span = |c: f32| {
            let edge = |v: f32| (v.max(0.) as usize).min(self.side);
            edge(c - reach)..edge(c + reach + 1.)
        };
        let rows = span(at[1]);
        for y in rows.start.max(top)..rows.end.min(top + out.len() / self.side) {
            for x in span(at[0]) {
                let i = y * self.side + x;
                let (seen, to) = (self.seen[i], &mut out[i - top * self.side]);
                let far = 2. - 2. * dot(seen, p);
                if far > (size + pixel) * (size + pixel) {
                    continue;
                }
                let away = far.max(0.).sqrt();
                let cover = if soft > 0. {
                    (1. - away / soft).max(0.).powi(2)
                } else {
                    ((size - away) / pixel + 0.5).clamp(0., 1.)
                } * alpha;
                // (never on the air beside the ball)
                if cover > 0. && to[3] >= 254.5 {
                    for (to, from) in to.iter_mut().zip(colour) {
                        *to += (from - *to) * cover;
                    }
                }
            }
        }
    }
}
fn mix(a: V3, b: V3, t: f32) -> V3 {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}
/// 0 at night, 1 by day, with a soft band of dusk on the line itself.
fn daylight(height: f32) -> f32 {
    let t = ((height + 0.10) / 0.20).clamp(0., 1.);
    t * t * (3. - 2. * t)
}
/// The dots that are land, worked out once.
fn dots() -> &'static [V3] {
    static DOTS: OnceLock<Vec<V3>> = OnceLock::new();
    DOTS.get_or_init(|| {
        const STEP: f32 = 2.5;
        let rows = (180. / STEP) as usize;
        (0..rows)
            .flat_map(|row| {
                let lat = -90. + STEP * (row as f32 + 0.5);
                let n = (360. / STEP * lat.to_radians().cos()).round().max(1.) as usize;
                (0..n).map(move |i| [lat, -180. + 360. * (i as f32 + 0.5) / n as f32])
            })
            .filter(|p| map::land(*p))
            .map(direction)
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 2026-12-26 09:00 UTC.
    const NOW: i64 = 1_798_275_600;
    const STEP: f32 = 1. / 120.;
    const TOKYO: [f32; 2] = [35.7, 139.7];

    #[test]
    fn the_sun_stands_where_the_almanac_says() {
        // The equinoxes and solstices of 2024 and 2026 (to the minute), and how far sun time
        // is ahead of the clock on two days (the equation of time: +16.4 and -14.2 minutes).
        for (unix, lat) in [
            (1_710_903_960, 0.),
            (1_718_916_660, 23.44),
            (1_727_009_040, 0.),
            (1_797_886_200, -23.44),
        ] {
            assert!((sun(unix)[0] - lat).abs() < 0.03, "{unix}: {:?}", sun(unix));
        }
        for (noon, lon) in [(1_730_635_200, -4.11), (1_707_652_800, 3.55)] {
            assert!((sun(noon)[1] - lon).abs() < 0.06, "{noon}: {:?}", sun(noon));
        }
        // Six hours on, it stands a quarter turn further west.
        let [a, b] = [NOW, NOW + 6 * 3600].map(|t| sun(t)[1]);
        assert!(((a - b).rem_euclid(360.) - 90.).abs() < 0.1);
    }
    #[test]
    fn the_day_and_night_line_runs_through_sunrise_and_sunset() {
        // London on 21 June 2024: sunrise 03:43, sunset 20:21 UTC. The sun's middle is 0.83
        // degrees under the horizon then.
        for unix in [1_718_941_380, 1_719_001_260] {
            let up = height([51.5, -0.1], sun(unix)).asin().to_degrees();
            assert!((up + 0.83).abs() < 0.3, "{up}");
        }
        let june = sun(1_718_916_660);
        for lon in (-180..180).step_by(15) {
            assert!(height([80., lon as f32], june) > 0., "no night up north");
            assert!(height([-80., lon as f32], june) < 0., "no day down south");
        }
        assert!(daylight(-0.2) == 0. && daylight(0.2) == 1. && (daylight(0.) - 0.5).abs() < 1e-6);
    }
    #[test]
    fn a_city_comes_to_the_front_and_stands_upright() {
        for c in CITIES {
            let turn = Turn::new(c.at);
            let [x, y, z] = turn.place(direction(c.at));
            assert!(x.abs() < 1e-5 && y.abs() < 1e-5 && (z - 1.).abs() < 1e-5);
            // North of it is above it, east of it to the right.
            let [x, y, _] = turn.place(direction([c.at[0] + 1., c.at[1]]));
            assert!(x.abs() < 1e-5 && y > 0.017);
            let [x, _, _] = turn.place(direction([c.at[0], c.at[1] + 1.]));
            assert!(x > 0.005);
        }
        // In front is the middle of the picture; the far side is not drawn.
        let canvas = Canvas::new(200);
        assert_eq!(canvas.project([0., 0., 1.]), Some([100., 100.]));
        assert_eq!(canvas.project([0., 0., -1.]), None);
        assert_eq!(canvas.project([1., 0., 0.]), None, "hidden by the edge");
    }
    #[test]
    fn every_name_is_there_once_and_every_city_is_on_land() {
        let names: Vec<_> = CITIES.iter().flat_map(|c| c.names).collect();
        for (i, n) in names.iter().enumerate() {
            assert!(!names[..i].contains(n), "{n} twice");
        }
        for c in CITIES {
            let near = dots().iter().map(|d| dot(*d, direction(c.at)));
            let away = near.fold(-1f32, f32::max).min(1.).acos().to_degrees();
            assert!(away < 3.2, "{:?} is {away} degrees from land", c.names);
        }
        for sea in [
            [0., -30.],
            [0., -140.],
            [30., -40.],
            [-30., 80.],
            [35., 165.],
            [41., 51.],
            [35., 18.],
        ] {
            assert!(!map::land(sea), "{sea:?}");
        }
        // About 29 of 100 parts of the real Earth are land.
        let all: f32 = 360. * 360. / std::f32::consts::PI / 2.5 / 2.5;
        let part = dots().len() as f32 / all;
        assert!((0.24..0.34).contains(&part), "{part}");
    }
    fn settle(g: &mut Globe) -> usize {
        (0..).take_while(|_| g.step(STEP)).count()
    }
    #[test]
    fn it_turns_to_the_city_once_and_then_rests() {
        let mut g = Globe::new(TOKYO, NOW, false);
        assert!(g.moving() && (g.now[1] - TOKYO[1]).abs() > 100.);
        let frames = settle(&mut g);
        assert!((60..240).contains(&frames), "{frames}");
        assert!(g.now == TOKYO && !g.step(1.));
        // The next city: the short way round, over the date line.
        g.aim([34.1, -118.2], NOW, false);
        settle(&mut g);
        assert_eq!(g.now, [34.1, 241.8]);
        let still = Globe::new(TOKYO, NOW, true);
        assert!(!still.moving() && still.now == TOKYO, "Reduce motion");
    }
    #[test]
    fn a_drag_spins_it_under_the_finger_and_it_eases_back() {
        let mut g = Globe::new(TOKYO, NOW, true);
        g.jump = false;
        g.drag(0.5, 0.);
        assert!(g.step(STEP));
        settle(&mut g);
        // Half a radius to the right: the city lies there now, but for the ball's curve.
        let canvas = Canvas::new(218);
        let at = canvas.project(Turn::new(g.now).place(direction(TOKYO)));
        let [x, _] = at.expect("in sight");
        assert!((x - 109. - 0.5 * canvas.radius).abs() < 6., "{x}");
        g.drag(0., 9.);
        settle(&mut g);
        assert_eq!(g.now[0], TILT);
        assert!(g.release() && !g.release());
        let mut way = vec![g.now[0]];
        while g.step(STEP) {
            way.push(g.now[0]);
        }
        assert!(way.len() > 60 && way.is_sorted_by(|a, b| a >= b), "eases");
        assert_eq!(g.now, TOKYO);
        // A whole turn by hand is not wound back.
        g.drag(12., 0.);
        settle(&mut g);
        let far = g.now[1];
        g.release();
        assert!((g.to[1] - far).abs() <= 180.);
        settle(&mut g);
        assert_eq!((g.now[1] - TOKYO[1]).rem_euclid(360.), 0.);
    }
    #[test]
    fn the_picture_is_a_ball_half_in_the_dark_with_the_city_lit() {
        let canvas = Canvas::new(218);
        let side = 218;
        let at = |px: &[u8], x: usize, y: usize| -> [i32; 4] {
            let p = &px[(y * side + x) * 4..][..4];
            [p[2], p[1], p[0], p[3]].map(i32::from)
        };
        // Over the sunset line on the Equator, the city itself out of the way.
        let [_, lon] = sun(NOW);
        let mut g = Globe::new([0., lon + 90.], NOW, true);
        g.city = [0., lon - 90.];
        let px = canvas.paint(&g);
        assert_eq!(px.len(), side * side * 4);
        assert_eq!(at(&px, 0, 0), [0; 4]);
        assert_eq!(at(&px, 109, 109)[3], 255);
        let bright = |x: usize| -> i32 {
            let column = (60..160).map(|y| at(&px, x, y));
            column.map(|p| p[0] + p[1] + p[2]).sum()
        };
        assert!(bright(50) > bright(168) * 2, "day in the west");
        let edge = (0..side).filter(|x| at(&px, *x, 109)[3] == 255).count();
        assert!((edge as f32 - canvas.radius * 2.).abs() < 3., "{edge}");
        // The city's dot in the middle.
        let px = canvas.paint(&Globe::new(TOKYO, NOW, true));
        let [r, g, b, _] = at(&px, 109, 109);
        assert!(r > 240 && g > 230 && b > 190, "{r} {g} {b}");
        let p = px.as_chunks::<4>().0;
        assert!(p.iter().all(|p| p[..3].iter().all(|c| *c <= p[3])));
    }
}
