//! One landscape. Sun, moon and stars sit behind the ridgeline, weather in front.
use super::*;
use widget_data::Forecast;
mod day;
pub(super) use day::{Pull, Shown};

impl ForecastTime for Forecast {
    fn offset_at(&self, time: i64) -> i64 {
        self.hours
            .partition_point(|h| h.0 <= time)
            .checked_sub(1)
            .and_then(|i| self.hourly_offsets.get(i))
            .copied()
            .unwrap_or(self.offset)
    }
}
trait ForecastTime {
    fn offset_at(&self, time: i64) -> i64;
}
fn hourly_update(f: &Forecast, now: i64) -> Option<(i32, i32)> {
    let &(ts, temp, code) = f.hours.iter().rev().find(|h| h.0 <= now)?;
    (f.current.is_none()
        || f.reported
            .is_some_and(|t| t < ts && now.saturating_sub(t) >= 1800))
    .then_some((temp, code))
}
fn weather_code(f: &Forecast, now: i64) -> i32 {
    hourly_update(f, now)
        .map(|h| h.1)
        .or(f.current)
        .unwrap_or_default()
}
fn utc() -> i64 {
    feed::now() / feed::SECOND - 11_644_473_600
}
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sky {
    light: f32,
    warmth: f32,
    sun: [f32; 2],
    moon: [f32; 2],
    night: bool,
}
fn ease(x: f32) -> f32 {
    let t = x.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
impl Sky {
    fn at(f: &Forecast, at: i64) -> Self {
        let local = (at + f.offset_at(at)).rem_euclid(86400);
        let midnight = at - local;
        let day = |time: i64| {
            f.days.iter().copied().find(|(r, _)| {
                (r + f.offset_at(*r)).div_euclid(86400)
                    == (time + f.offset_at(time)).div_euclid(86400)
            })
        };
        let (rise, set) = day(at).unwrap_or_else(|| {
            if let Some(is_day) = f.daylight {
                if is_day {
                    (midnight - 3600, midnight + 90000)
                } else {
                    (midnight + 90000, midnight + 133200)
                }
            } else {
                (midnight + 21600, midnight + 64800)
            }
        });
        let night = at < rise || at >= set;
        let (dusk, dawn) = if at < rise {
            (day(at - 86400).map_or(set - 86400, |d| d.1), rise)
        } else {
            (set, day(at + 86400).map_or(rise + 86400, |d| d.0))
        };
        let phase = |start: i64, end: i64| (at - start) as f32 / ((end - start) as f32).max(1.);
        let arc = |t: f32| {
            let q = t.clamp(0., 1.);
            [
                0.29 + 0.60 * q,
                0.53 - 0.386 * (std::f32::consts::PI * q).sin().max(0.).powf(0.34),
            ]
        };
        let daylight = phase(rise, set);
        let horizon = (at - rise).min(set - at) as f32 / 60.;
        let light = ease((horizon + 42.) / 92.);
        let warmth = (1. - ease((horizon.abs() - 4.) / 77.))
            .max(0.33 * ease((daylight - 0.50) * 3.) * light);
        Self {
            light,
            warmth,
            sun: arc(daylight),
            moon: arc(phase(dusk, dawn)),
            night,
        }
    }
}
pub(super) fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| {
        let x = ((a >> shift) & 255) as f32;
        let y = ((b >> shift) & 255) as f32;
        ((x + (y - x) * t.clamp(0., 1.)) as u32) << shift
    };
    0xff000000 | ch(16) | ch(8) | ch(0)
}
fn hash(n: u32) -> u32 {
    let mut n = n.wrapping_mul(0x9e3779b9);
    n ^= n >> 16;
    n.wrapping_mul(0x85ebca6b)
}
fn range(x: f32, points: &[(f32, f32)]) -> f32 {
    let i = points
        .partition_point(|p| p.0 < x)
        .clamp(1, points.len() - 1);
    let (l, a) = points[i - 1];
    let (r, b) = points[i];
    a + (x - l) / (r - l) * (b - a)
}
// The landscape is the expensive 2x raster. Keep a single immutable image
// for incidental board repaints; a new solar position or snowfall replaces it.
#[derive(PartialEq)]
struct Landscape(u32, u32, Sky, bool);
thread_local! {
    static LAST: std::cell::RefCell<Option<(Landscape, Node)>> = const {std::cell::RefCell::new(None)};
}
pub(super) fn release_landscape() {
    LAST.with_borrow_mut(|last| *last = None);
}
#[test]
fn gallery_landscape_can_be_released() -> Result<()> {
    let _ = landscape(276, 180, Sky::at(&Forecast::default(), 0), false)?;
    assert!(LAST.with_borrow(Option::is_some));
    release_landscape();
    assert!(LAST.with_borrow(Option::is_none));
    Ok(())
}
fn landscape(w: u32, h: u32, sky: Sky, snow: bool) -> Result<Node> {
    LAST.with(|cache| {
        let key = Landscape(w, h, sky, snow);
        let mut entry = cache.borrow_mut();
        if let Some((prior, node)) = &*entry
            && *prior == key
        {
            return Ok(node.clone());
        }
        let image = texture(w, h, w * 2, h * 2, |x, y| mountain(x, y, sky, snow))?;
        *entry = Some((key, image.clone()));
        Ok(image)
    })
}
fn ridge(u: f32) -> f32 {
    range(
        u,
        &[
            (0., 0.37),
            (0.12, 0.25),
            (0.23, 0.39),
            (0.34, 0.28),
            (0.42, 0.34),
            (0.55, 0.219),
            (0.69, 0.39),
            (0.78, 0.31),
            (0.9, 0.40),
            (1., 0.26),
        ],
    )
}
/// Ground at one point: by night, by day, and what the low sun paints it with, how much.
#[derive(Clone, Copy)]
struct Ground {
    night: u32,
    day: u32,
    low: u32,
    warm: f32,
    water: bool,
}
impl Ground {
    fn new(night: u32, day: u32) -> Self {
        Self {
            night,
            day,
            low: 0,
            warm: 0.,
            water: false,
        }
    }
    fn at(self, light: f32, warmth: f32) -> u32 {
        mix(
            mix(self.night, self.day, light),
            self.low,
            warmth * self.warm,
        )
    }
}
/// It all sinks into the dark at the foot, under the hours.
fn sunk(color: u32, v: f32) -> u32 {
    mix(color, 0x07162f, (v - 0.58).max(0.) * 1.73)
}
/// The mountains at the back. None: sky.
fn far(u: f32, v: f32, snow: bool) -> Option<Ground> {
    let ridge = ridge(u);
    (v > ridge).then(|| {
        if snow && v < ridge + 0.048 {
            Ground::new(0x435172, 0xe6effc)
        } else {
            Ground {
                low: 0xe68883,
                warm: 0.45,
                ..Ground::new(0x283259, 0x7094b4)
            }
        }
    })
}
/// What stands in front of them: hills, lake, trees and the hut.
fn near(u: f32, v: f32, snow: bool) -> Option<Ground> {
    if v <= ridge(u) {
        return None;
    }
    let front = range(
        u,
        &[
            (0., 0.45),
            (0.17, 0.39),
            (0.4, 0.57),
            (0.58, 0.45),
            (0.73, 0.29),
            (0.82, 0.39),
            (1., 0.32),
        ],
    );
    let mut ground = if v >= 0.61 {
        let deep = |c| mix(c, 0x071837, (v - 0.61) * 2.55);
        Some(Ground {
            water: true,
            ..Ground::new(deep(0x252f56), deep(0x7ab6c6))
        })
    } else {
        (v > front).then(|| Ground {
            low: 0xffb693,
            warm: 0.24,
            ..Ground::new(0x182443, 0x34567a)
        })
    };
    let shore = if u < 0.4 {
        0.40 + u * 0.61
    } else {
        0.61 - (u - 0.58) * 0.27
    };
    let trunk = (u * 83.).floor();
    let peak = (hash(trunk as i32 as u32) % 70) as f32 / 540.;
    let branch = (1. - (u * 83. - trunk - 0.5).abs() * 2.).max(0.);
    if v < 0.625 && (u < 0.34 || u > 0.61) && v > shore - peak * branch {
        ground = Some(Ground::new(0x0a142b, 0x163851));
    }
    let x = (u - 0.735).abs();
    if x < 0.051 && (0.475..0.559).contains(&v) {
        let window = (0.493..0.531).contains(&v) && (0.014..0.034).contains(&x);
        ground = Some(if window {
            Ground::new(0xfffdeaa5, 0xffdfb888)
        } else {
            Ground::new(0x382434, 0x884c39)
        });
    }
    if x < 0.067 && v > 0.421 + x * 0.91 && v < 0.484 {
        ground = Some(if snow {
            Ground::new(0x52627e, 0xf9fbff)
        } else {
            Ground::new(0xff24243c, 0xff24243c)
        });
    }
    ground
}
/// How bright the lake shines under a sun or moon at `centre` across, without its height.
fn shine(u: f32, v: f32, centre: f32) -> f32 {
    let wave = hash((v * 380.).floor() as u32 * 100 + (u * 16.) as u32);
    (1. - (u - centre).abs() * 7.).max(0.) * (wave % 100) as f32 / 250. * (1. - (v - 0.61) * 2.)
}
/// How much of it there is with the sun or moon this high.
fn shines(height: f32) -> f32 {
    ease((0.45 - height) * 6.)
}
const SHINE: [u32; 2] = [0xffcb8c, 0xa4cbff];
fn mountain(u: f32, v: f32, s: Sky, snow: bool) -> u32 {
    let Some(ground) = near(u, v, snow).or_else(|| far(u, v, snow)) else {
        return 0;
    };
    let mut color = ground.at(s.light, s.warmth);
    if ground.water {
        let glow = if s.night { s.moon } else { s.sun };
        let t = shines(glow[1]) * shine(u, v, glow[0]);
        color = mix(color, SHINE[usize::from(s.night)], t);
    }
    sunk(color, v)
}
use glass_sys::widget_data::wet as precip;
fn glyph(code: i32, night: bool) -> char {
    match precip(code) {
        2 => '❄',
        1 => '☂',
        _ if code >= 2 => '☁',
        _ if night => '☾',
        _ => '☀',
    }
}
fn globe(w: u32, moon: bool) -> Result<Node> {
    raster(w, w, |x, y| {
        let r = (x - 0.5).hypot(y - 0.5);
        let col = if moon { 0xffd1e7ff } else { 0xffffdb73 };
        if r < 0.33 {
            mix(col, 0xffffff, 1. - y)
        } else {
            opacity(col, ((0.5 - r) * 2.2).max(0.).powi(2))
        }
    })
}
fn cloud(w: u32, alpha: f32) -> Result<Node> {
    raster(w, w * 2 / 3, |x, y| {
        let a = ((x - 0.39) * 1.5).hypot(y - 0.44);
        let b = ((x - 0.69) * 1.5).hypot(y - 0.54);
        let c = ((x - 0.2) * 1.5).hypot(y - 0.58);
        if a < 0.36
            || b < 0.27
            || c < 0.23
            || ((0.2..0.69).contains(&x) && (0.5..0.81).contains(&y))
        {
            opacity(mix(0xfafdff, 0x85a7d3, ease(y)), alpha)
        } else {
            0
        }
    })
}
/// Fine rain (or snow) far away, for behind the ridge. It repeats every `h / 4`, so one sprite
/// that travels that far wraps unseen.
fn far_rain(w: u32, h: u32, snow: bool) -> Result<Node> {
    let period = h / 4;
    let tall = h * 3 / 5 + period;
    raster(w, tall, |x, y| {
        let a = x * w as f32;
        let salt = hash((a / 11.) as u32 + 977);
        let fall = (y * tall as f32 + (salt % 127) as f32).rem_euclid(period as f32);
        let from = a.rem_euclid(11.) - 4. - (salt % 5) as f32;
        if snow {
            opacity(0xffc2d5e4, (1.5 - from.hypot(fall - 3.)).clamp(0., 0.5))
        } else if fall < 7. {
            opacity(
                0xffd3e6f5,
                (1. - (from + fall * 0.26).abs()).max(0.) * fall / 16.,
            )
        } else {
            0
        }
    })
}
/// The sky's colours at one height ([night, noon, low sun]), joined by `at`.
fn air(w: u32, h: u32, at: impl Fn([u32; 3]) -> u32) -> Result<Node> {
    texture(w, h, 58, 72, |u, v| {
        let color = at([
            mix(0x081335, 0x515790, v * 1.6),
            mix(0x166fcc, 0xbbe8fc, v * 1.8),
            mix(0x685892, 0xffaf72, v * 2.1),
        ]);
        mix(color, 0x132944, 0.43 * ease((0.52 - u) * 2.))
    })
}
fn stars(w: u32, h: u32, dark: f32) -> Result<Node> {
    raster(w, h, |x, y| {
        let n = hash((y * h as f32) as u32 * w + (x * w as f32) as u32);
        if n % 650 < 2 {
            opacity(0xffffffff, dark * 0.96)
        } else {
            0
        }
    })
}
/// One cloud bank gathers over the sun as cover rises. Keep a separate,
/// smaller foreground icon so the weather stays legible after sunset.
fn cloud_bank(w: u32, h: u32, amount: f32) -> Result<Node> {
    texture(w, h, 100, 78, |x, y| {
        let edge = 0.30 + 0.05 * (x * 14.).sin() + 0.03 * (x * 33.).cos();
        opacity(
            mix(0x374e70, 0xbad0df, ease(y * 2.)),
            amount * ease((edge - y) * 5. + 0.5),
        )
    })
}
/// Two clouds give the sky depth: a small dim one behind the sun or moon, a bigger one in
/// front. They step 8 DIP at a time, so a minute's sunlight rarely moves them mid-drift,
/// and stay right of the text.
fn beside(s: Sky, [w, h]: [u32; 2], cw: u32, right: f32, down: f32) -> (u32, u32) {
    let pos = if s.night { s.moon } else { s.sun };
    let step = |v: f32| (v.max(0.) / 8.) as u32 * 8;
    let x = step(w as f32 * pos[0] - cw as f32 * right);
    let y = step(h as f32 * pos[1] - cw as f32 * down);
    (x.max(96).min(w - cw), y)
}
fn rain_sheet(w: u32, h: u32, wet: u8) -> Result<Node> {
    raster(w, h, |x, y| {
        let a = x * w as f32;
        let b = y * h as f32;
        let x = if wet == 1 { a + b * 0.26 } else { a };
        let cell = (x / 15.) as u32;
        let salt = hash(cell);
        let yy = (b + (salt % 127) as f32).rem_euclid(h as f32 / 4.);
        let xx = (x + (salt % 7) as f32).rem_euclid(15.);
        if wet == 1 && xx < 0.85 && yy < 10. {
            opacity(0xffe8faff, yy / 19.)
        } else if wet == 2 && (xx - 4.).hypot(yy - 3.) < 1.45 {
            0xbfc2d5e4
        } else {
            0
        }
    })
}
/// The four drops (or flakes) under the icon cloud, keyed from `key` on.
fn drops(p: &mut Parts, w: u32, cw: u32, wet: u8, key: usize) -> Result<()> {
    let (tall, color) = if wet == 2 {
        (3, 0xffffffff)
    } else {
        (8, 0xff8ddfff)
    };
    for i in 0..4 {
        let x = w - cw - 9 + i * cw / 5;
        let y = 14 + cw / 2 + (i % 2) * 5;
        p.push((x, y, rect(3, tall, color, 1.5)?.keyed(key + i as usize)));
    }
    Ok(())
}
/// Behind the words and the hours.
fn shade(w: u32, h: u32) -> Result<Node> {
    texture(w, h, 60, 60, |x, y| {
        opacity(
            0xff071328,
            (0.64 * ease((0.6 - x) * 2.)).max(0.89 * ease((y - 0.54) * 3.3)),
        )
    })
}
const SHADE: usize = 214;
fn coverage(f: &Forecast, code: i32) -> u8 {
    f.cover.max(if precip(code) > 0 { 90 } else { 0 })
}
pub(super) fn cover(d: &Data) -> u8 {
    let (f, _, code) = conditions(d);
    coverage(&f, code)
}
fn conditions(d: &Data) -> (std::borrow::Cow<'_, Forecast>, i64, i32) {
    if d.sample {
        let hours = (0..30)
            .map(|i| {
                (
                    i * 3600,
                    if d.snow {
                        -2
                    } else if d.city == 0 {
                        21
                    } else {
                        16 + (i as i32 - 11).clamp(0, 3)
                    },
                    if d.snow {
                        73
                    } else if d.city == 1 && i < 14 {
                        61
                    } else {
                        0
                    },
                )
            })
            .collect();
        return (
            std::borrow::Cow::Owned(Forecast {
                days: vec![(21600, 64800)],
                outlook: d.snapshot.forecast[d.city].outlook.clone(),
                hours,
                cover: if d.city == 1 { 92 } else { 0 },
                ..Default::default()
            }),
            d.demo_time,
            if d.snow {
                73
            } else if d.city == 1 {
                61
            } else {
                0
            },
        );
    }
    let f = &d.snapshot.forecast[d.city];
    let now = utc();
    (std::borrow::Cow::Borrowed(f), now, weather_code(f, now))
}
fn weekday(day: i64) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize]
}
pub(super) fn draw(
    ui: &Ui,
    p: &mut Parts,
    d: &Data,
    rows: &[String],
    w: u32,
    h: u32,
) -> Result<()> {
    let (f, now, code) = conditions(d);
    let s = Sky::at(&f, now - now.rem_euclid(60));
    if !d.sample && f.current.is_none() && f.hours.is_empty() {
        label(ui, p, 15, 14, &rows[0], 14., w - 50, WHITE, 10)?;
        return label(
            ui,
            p,
            15,
            h / 2,
            "Weather unavailable",
            14.,
            w - 30,
            MUTED,
            11,
        );
    }
    let wet = precip(code);
    let cover = coverage(&f, code) as f32 / 100.;
    let pulled = d.day.as_ref();
    // "Colourful icons" off: a plain card, no painted sky.
    if let Some(layers) = pulled.and_then(|p| p.layers.as_ref()) {
        p.extend(layers.iter().cloned());
    } else if glass_sys::tint::colourful() {
        let sky = air(w, h, |[night, noon, twilight]| {
            mix(mix(night, noon, s.light), twilight, s.warmth)
        })?;
        p.push((0, 0, sky.keyed(200)));
        p.push((0, 0, stars(w, h, 1. - s.light)?.keyed(201)));
        let side = (h * 28 / 100).min(w / 3);
        let clouded = code >= 2 || wet > 0;
        if clouded {
            let cw = w / 6;
            let (x, y) = beside(s, [w, h], cw, 0.9, 0.5);
            p.push((x, y, cloud(cw, 0.5)?.keyed(FAR_CLOUD)));
        }
        for (i, pos) in [s.sun, s.moon].into_iter().enumerate() {
            let a = if i == 0 { !s.night } else { s.night };
            if a {
                p.push((
                    (w as f32 * pos[0]) as u32 - side / 2,
                    ((h as f32 * pos[1]) as u32).saturating_sub(side / 2),
                    globe(side, i == 1)?.keyed(202 + i),
                ))
            }
        }
        if clouded {
            let cw = w / 4;
            let (x, y) = beside(s, [w, h], cw, 0.6, 0.05);
            p.push((x, y, cloud(cw, 1.)?.keyed(NEAR_CLOUD)));
        }
        p.push((0, 0, cloud_bank(w, h, cover)?.keyed(204)));
        if let Some(old) = d.prior_cover
            && old > coverage(&f, code)
        {
            p.push((
                0,
                0,
                cloud_bank(w, h, (old as f32 / 100. - cover) / (1. - cover))?.keyed(215),
            ));
        }
        // shortcut: far rain on the large tile only (about 1.1 MB at 200%), until memory allows more.
        if wet > 0 && h > 180 {
            p.push((0, 0, far_rain(w, h, wet == 2)?.keyed(FAR_RAIN)));
        }
        p.push((0, 0, landscape(w, h, s, wet == 2)?.keyed(205)));
        if wet > 0 {
            // A wrapped texture plus a second copy crossing the seam. No UI tick per drop.
            let sheet = rain_sheet(w, h, wet)?;
            p.push((0, 0, sheet.clone().keyed(206)));
            p.push((0, 0, sheet.keyed(207)));
        }
        if code >= 2 || wet > 0 {
            let cw = (w / 4).min(86);
            p.push((w - cw - 19, 13, cloud(cw, 1.)?.keyed(208)));
            if wet > 0 {
                drops(p, w, cw, wet, 209)?;
            }
        }
        p.push((0, 0, shade(w, h)?.keyed(SHADE)));
    }
    let left = 14;
    let city = if !d.snapshot.weather[1].is_empty() {
        format!("{}  {}", rows[0], if d.city == 0 { "● ○" } else { "○ ●" })
    } else {
        rows[0].clone()
    };
    label(ui, p, left, 12, &city, 14., w - 105, WHITE, 10)?;
    words(ui, p, d, rows, (&f, now), [w, h])?;
    let start = h - 56;
    if !d.hourly && !f.outlook.is_empty() {
        let slot = (w - 24) / 4;
        for (i, &(date, high, low, kind)) in f.outlook.iter().take(4).enumerate() {
            let x = 12 + i as u32 * slot;
            let fill = if d.selected_day == Some(date) {
                0x36ffffff
            } else {
                0
            };
            p.push((x, start - 2, rect(slot, 48, fill, 10.)?.keyed(240 + i)));
            for (j, (val, size, dy)) in [
                (weekday(date).to_owned(), 10., 0),
                (glyph(kind, false).to_string(), 14., 12),
                (format!("{high}° {low}°"), 10., 30),
            ]
            .into_iter()
            .enumerate()
            {
                center(
                    ui,
                    p,
                    x,
                    start + dy,
                    slot,
                    &val,
                    size,
                    WHITE,
                    220 + i * 3 + j,
                )?;
            }
        }
        return Ok(());
    }
    let hours: Vec<_> = f
        .hours
        .iter()
        .skip_while(|(time, _, _)| *time + 3600 <= now)
        .take(6)
        .collect();
    for (i, &&(ts, temp, kind)) in hours.iter().enumerate() {
        let x = 8 + i as u32 * ((w - 16) / 6);
        let slot = (w - 16) / 6;
        let hour = (ts + f.offset_at(ts)).rem_euclid(86400) / 3600;
        let name = if i == 0 {
            "Now".into()
        } else {
            format!("{hour:02}")
        };
        let night = Sky::at(&f, ts.max(now)).night;
        let mark = glyph(if i == 0 { code } else { kind }, night);
        let col = if mark == '☀' {
            glass_sys::tint::hue(0xffffd872, WHITE)
        } else {
            WHITE
        };
        for (j, (val, size, color, dy)) in [
            (name, 10., MUTED, 0),
            (mark.to_string(), 14., col, 12),
            (format!("{temp}°"), 11., WHITE, 30),
        ]
        .into_iter()
        .enumerate()
        {
            center(
                ui,
                p,
                x,
                start + dy,
                slot,
                &val,
                size,
                color,
                220 + i * 3 + j,
            )?;
        }
    }
    if hours.is_empty() {
        label(
            ui,
            p,
            left,
            start + 15,
            rows.last()
                .filter(|_| rows.len() > 3)
                .map_or("Hourly forecast unavailable", String::as_str),
            11.,
            w - 28,
            MUTED,
            220,
        )?;
    }
    Ok(())
}
/// The temperature, the weather and the line under them (keys 11 to 13).
fn words(
    ui: &Ui,
    p: &mut Parts,
    d: &Data,
    rows: &[String],
    (f, now): (&Forecast, i64),
    [w, h]: [u32; 2],
) -> Result<()> {
    let left = 14;
    let pulled = d.day.as_ref();
    let selected = (f.outlook.iter()).find(|row| d.selected_day == Some(row.0) && pulled.is_none());
    let first = p.len();
    let (t, condition) = rows
        .get(1)
        .and_then(|s| s.split_once("  "))
        .unwrap_or(("—", "Unavailable"));
    let updated;
    let forecast_line;
    let (t, condition) = if let Some((_, temp, kind)) = pulled.and_then(|p| p.hour) {
        updated = format!("{temp}°");
        (updated.as_str(), widget_data::weather_condition(kind))
    } else if let Some(&(day, high, _, kind)) = selected {
        updated = format!("{high}°");
        forecast_line = format!(
            "{} · {}",
            weekday(day),
            widget_data::weather_condition(kind)
        );
        (updated.as_str(), forecast_line.as_str())
    } else if let Some((temp, kind)) = hourly_update(f, now).filter(|_| !d.sample) {
        updated = format!("{temp}°");
        (updated.as_str(), widget_data::weather_condition(kind))
    } else {
        (t, condition)
    };
    label(
        ui,
        p,
        left,
        29,
        t,
        if h > 180 { 42. } else { 32. },
        w / 2,
        WHITE,
        11,
    )?;
    let y = if h > 180 { 87 } else { 67 };
    label(ui, p, left, y, condition, 12., w / 2, WHITE, 12)?;
    let selected_range = selected.map(|&(_, high, low, _)| format!("H {high}°   L {low}°"));
    let stale = d.weather_stale[d.city].then(|| {
        f.reported.map_or_else(
            || "Offline".to_owned(),
            |stamp| {
                let minutes = (stamp + f.offset).rem_euclid(86400) / 60;
                format!("Offline · {:02}:{:02}", minutes / 60, minutes % 60)
            },
        )
    });
    let hour = pulled.map(|p| match p.hour {
        Some((time, _, kind)) => {
            let mark = glyph(kind, Sky::at(f, time + 1800).night);
            format!("{mark}  {}", day::hour_name(f, now, time))
        }
        None => "Now".to_owned(),
    });
    if let Some(hl) = hour
        .as_ref()
        .or(stale.as_ref())
        .or(selected_range.as_ref())
        .or_else(|| rows.get(2))
    {
        label(
            ui,
            p,
            left,
            if h > 180 { 105 } else { 83 },
            hl,
            10.,
            w / 2 - 8,
            WHITE,
            13,
        )?;
    }
    if pulled.is_some() {
        // One size for every hour: only these three are painted again as it slides.
        for (_, _, node) in &mut p[first..] {
            *node = node.clone().fixed_width(w / 2, glass_ui::Align::Start)?;
        }
    }
    Ok(())
}
const FAR_CLOUD: usize = 216;
const NEAR_CLOUD: usize = 217;
const FAR_RAIN: usize = 218;
/// Seconds the clouds and the rain move before they rest.
const BURST: f32 = 6.2;
/// One tile's last burst: the weather it was for, and when it is over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Burst {
    key: BurstKey,
    until: Instant,
}
/// City, kind of rain, clouds, and the tile's size in pixels.
type BurstKey = (usize, u8, bool, [u32; 2]);
#[derive(Debug, PartialEq)]
enum Step {
    /// New weather: move from the start.
    Start,
    /// Still moving: a repaint must not touch it.
    Run,
    Rest,
}
fn step(seen: Option<Burst>, key: BurstKey, live: bool, now: Instant) -> Step {
    match seen {
        _ if !live => Step::Rest,
        Some(b) if b.key == key && now < b.until => Step::Run,
        Some(b) if b.key == key => Step::Rest,
        _ => Step::Start,
    }
}
type Keys = Vec<(f32, [f32; 2], glass_ui::Curve)>;
/// `n` laps of `lap` seconds from `from` to `to`. The last takes three times as long, which is
/// the speed `Curve::Out` starts at, so it slows down from full speed instead of stopping dead.
fn laps(from: [f32; 2], to: [f32; 2], lap: f32, n: usize) -> Keys {
    use glass_ui::Curve::{Linear, Out};
    let mut keys = vec![(0., from, Linear)];
    for i in 1..n {
        let at = i as f32 * lap;
        keys.extend([(at, to, Linear), (at + 1e-5, from, Linear)]);
    }
    keys.push(((n + 2) as f32 * lap, to, Out));
    keys
}
/// How each cloud and rain layer moves in one burst. Clouds, drops and far rain end where layout
/// put them; the two near sheets end on the picture that one of them shows there. (Rain slants,
/// so it repeats after a whole tile; snow after a quarter.)
fn paths(wet: u8, h: f32) -> Vec<(usize, Keys)> {
    use glass_ui::Curve::{Linear, Standard};
    let rest = [0., 0.];
    let mut all = vec![
        (FAR_CLOUD, laps([-4., 0.], rest, 5. / 3., 1)),
        (NEAR_CLOUD, laps([-14., 0.], rest, 5. / 3., 1)),
        (
            208,
            vec![
                (0., rest, Linear),
                (2.9, [-3., 2.], Standard),
                (5.8, rest, Standard),
            ],
        ),
    ];
    if wet > 0 {
        let quarter = (h / 4.).floor();
        let (fall, near, n, far, m) = if wet == 1 {
            (h, 1.1, 3, 0.45, 10)
        } else {
            (quarter, 1.5, 2, 2., 1)
        };
        all.push((206, laps(rest, [0., fall], near, n)));
        all.push((207, laps([0., -h], [0., fall - h], near, n)));
        all.push((FAR_RAIN, laps([0., -quarter], rest, far, m)));
        for i in 0..4 {
            let lap = 0.6 + i as f32 * 0.12;
            let n = (5.5 / lap) as usize - 2;
            all.push((209 + i, laps([4., -13.], rest, lap, n)));
        }
    }
    all
}
/// Whether a widget still has the layers its burst moves: a weather widget whose front is up.
/// One that lay on its back gets a new front, with nothing moving on it yet.
pub(super) fn kept(kind: usize, front: bool) -> bool {
    kind == 1 && front
}
/// `seen` is this tile's own last burst. Clearing it lets the sky move again.
pub(super) fn animate(
    host: &Host,
    d: &Data,
    m: Motion,
    prior: Option<u8>,
    seen: &mut Option<Burst>,
) -> Result<()> {
    let (f, now, code) = conditions(d);
    let curr = Sky::at(&f, now);
    let next = Sky::at(&f, now + 60);
    let live = m.live && !m.fade && !m.instant;
    // A plain card (or no forecast) has no sky to move.
    if host.layer(204).is_err() {
        *seen = None;
        return Ok(());
    }
    let size = host.layer(1)?.Size()?;
    let (w, h) = (size.X / host.scale(), size.Y / host.scale());
    for (i, (a, b)) in [(curr.sun, next.sun), (curr.moon, next.moon)]
        .into_iter()
        .enumerate()
    {
        if host.layer(202 + i).is_ok() {
            host.widget_travel(
                202 + i,
                [0., 0.],
                [(b[0] - a[0]) * w, (b[1] - a[1]) * h],
                if live { 60. } else { 0. },
                false,
            )?;
        }
    }
    if host.layer(201).is_ok() {
        host.repeat(
            201,
            glass_ui::Loop::Pulse,
            0.12,
            15,
            live && curr.light < 0.6,
        )?;
    }
    if let Some(old) = prior
        && old < coverage(&f, code)
        && host.layer(204).is_ok()
        && live
    {
        // Thicken across the entire sky. Translating a tile-wide texture would
        // expose a straight vertical edge in the middle of the landscape.
        host.widget_fade(204, old as f32 / coverage(&f, code) as f32, 0)?;
        host.widget_fade(204, 1., 3400)?;
    } else if !live {
        host.widget_fade(204, 1., 0)?;
    }
    if host.layer(215).is_ok() {
        host.widget_fade(215, if live { 1. } else { 0. }, 0)?;
        if live {
            host.widget_fade(215, 0., 3400)?;
        }
    }
    let wet = precip(code);
    let key = (
        d.city,
        wet,
        code >= 2 || wet > 0,
        [size.X as u32, size.Y as u32],
    );
    let time = Instant::now();
    let step = step(*seen, key, live, time);
    if !live {
        *seen = None;
    }
    if step == Step::Run {
        return Ok(());
    }
    let start = step == Step::Start;
    if start {
        *seen = Some(Burst {
            key,
            until: time + Duration::from_secs_f32(BURST),
        });
    }
    if wet > 0 {
        for id in [206, 207, FAR_RAIN] {
            if host.layer(id).is_err() {
                continue;
            }
            if start && prior.is_some_and(|old| old < 75) {
                host.widget_fade(id, 0., 0)?;
                host.widget_fade(id, 1., 3200)?;
            } else {
                // At rest one sheet is the whole picture; its copy would double it.
                host.widget_fade(id, if id != 207 || start { 1. } else { 0. }, 0)?;
            }
        }
    }
    for (id, keys) in paths(wet, h) {
        if host.layer(id).is_ok() {
            host.widget_path(id, if start { &keys } else { &[] })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_solar_cycle() {
        let f = Forecast {
            days: vec![(3600, 46800), (90000, 133200)],
            offset: 18000,
            ..Default::default()
        };
        let at = |h: i64| Sky::at(&f, (h - 5) * 3600);
        assert!(at(12).sun[1] < 0.15 && at(15).warmth > at(12).warmth);
        assert!(at(17).sun[1] > at(15).sun[1] && at(17).sun[0] > at(15).sun[0]);
        assert!(at(18).night && at(18).moon[1] > 0.5 && at(18).sun[1] > 0.5);
        assert!(at(19).moon[1] < at(18).moon[1] && at(19).light < at(18).light);
        assert!(at(24).moon[1] < 0.15 && at(24).light == 0.);
        for t in [3600, 46800, 90000] {
            assert!((Sky::at(&f, t - 1).light - Sky::at(&f, t).light).abs() < 0.001);
        }
        assert_eq!(coverage(&f, 63), 90);
        assert_eq!(precip(73), 2);
        let stale = Forecast {
            current: Some(0),
            reported: Some(1),
            hours: vec![(3600, 8, 61)],
            ..Default::default()
        };
        assert_eq!(weather_code(&stale, 3650), 61);
        assert_eq!(
            widget_data::weather_condition(weather_code(&stale, 3650)),
            "Rain"
        );
    }
    #[test]
    fn a_burst_ends_at_rest_within_six_seconds() {
        for wet in 0..3 {
            for (id, keys) in paths(wet, 228.) {
                let (end, to, curve) = *keys.last().expect("keys");
                assert!((4. ..BURST).contains(&end), "{id}: {end} s");
                assert_ne!(curve, glass_ui::Curve::Linear, "{id} stops dead");
                assert!(keys.is_sorted_by(|a, b| a.0 < b.0), "{id}");
                if !matches!(id, 206 | 207) {
                    assert_eq!(to, [0., 0.], "{id} rests where layout put it");
                }
            }
        }
        // The last lap starts at the speed of the ones before it.
        let v = glass_ui::Curve::Out.at(0.01) / 0.01 / 3.;
        assert!((v - 1.).abs() < 0.05, "{v}");
    }
    #[test]
    fn the_sky_moves_once_for_each_new_weather() {
        let now = Instant::now();
        let key = (0, 1, true, [348, 228]);
        let seen = Some(Burst {
            key,
            until: now + Duration::from_secs(6),
        });
        let later = now + Duration::from_secs(7);
        assert_eq!(step(None, key, true, now), Step::Start);
        // The minute's repaint: hands off while it moves, still after.
        assert_eq!(step(seen, key, true, now), Step::Run);
        assert_eq!(step(seen, key, true, later), Step::Rest);
        // Another city, rain, clouds or tile size.
        for other in [
            (1, 1, true, key.3),
            (0, 2, true, key.3),
            (0, 0, false, key.3),
            (0, 1, true, [228, 156]),
        ] {
            assert_eq!(step(seen, other, true, now), Step::Start);
        }
        // Reduce motion, the row off, simple battery motion, the screen off.
        assert_eq!(step(None, key, false, now), Step::Rest);
        assert_eq!(step(seen, key, false, now), Step::Rest);
        // Turned over, the front and its layers are gone: the burst goes with them.
        assert!(kept(1, true) && !kept(1, false) && !kept(2, true));
    }
    /// Hidden window: it moves, a minute's repaint does not disturb it, and it comes to rest on
    /// the very picture that Reduce motion shows.
    #[test]
    fn weather_moves_a_few_seconds_then_rests() -> Result<()> {
        let ui = Ui::new_proof()?;
        let motion = Motion::resolve(Preset::Default, "weather", |_| None, true, false, false);
        let mut d = Data::fixture();
        for snow in [false, true] {
            d.snow = snow;
            let draw = |d: &Data| {
                let t = Tile {
                    kind: 1,
                    size: 2,
                    x: 0,
                    y: 0,
                };
                tile(&ui, t, d, &cue::Agenda::default(), false, false)
            };
            let mut host = ui.host(Kind::Bar, &draw(&d)?, 100, false)?;
            let mut observer = glass_ui::diagnostics::Observer::proof(&host)?;
            let mut shot = |host: &Host, ms: u64| -> Result<Vec<u8>> {
                let end = Instant::now() + Duration::from_millis(ms);
                let mut last = vec![];
                while Instant::now() < end || last.is_empty() {
                    Input::pump(&mut [])?;
                    Input::wait(host, Duration::from_millis(12))?;
                    observer.inspect_fixture(None, |_, _, px| last = px.to_vec())?;
                    assert!(Instant::now() < end + Duration::from_secs(5), "no frame");
                }
                Ok(last)
            };
            let differ = |a: &[u8], b: &[u8]| {
                assert_eq!(a.len(), b.len());
                a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 6).count()
            };
            let mut seen = None;
            let begun = Instant::now();
            animate(&host, &d, motion, None, &mut seen)?;
            let first = seen;
            let a = shot(&host, 500)?;
            // The minute's repaint.
            host.set_tree(draw(&d)?)?;
            animate(&host, &d, motion, None, &mut seen)?;
            assert_eq!(seen, first, "the same burst");
            let b = shot(&host, 700)?;
            assert!(differ(&a, &b) > 300, "moving: {}", differ(&a, &b));
            let left = Duration::from_millis(6400).saturating_sub(begun.elapsed());
            let rest = shot(&host, left.as_millis() as u64)?;
            // Half a second on it is still that picture (the sun creeps a third of a pixel).
            let on = shot(&host, 500)?;
            assert!(differ(&rest, &on) < 60, "at rest: {}", differ(&rest, &on));
            // The next minute, then Reduce motion: the same still picture, rain never doubled.
            let still = Motion {
                fade: true,
                live: false,
                ..motion
            };
            for (m, name) in [(motion, "minute"), (still, "reduce motion")] {
                animate(&host, &d, m, None, &mut seen)?;
                let end = Instant::now() + Duration::from_millis(300);
                let mut now = rest.clone();
                while Instant::now() < end {
                    Input::pump(&mut [])?;
                    Input::wait(&host, Duration::from_millis(12))?;
                    observer.inspect_fixture(None, |_, _, px| now = px.to_vec())?;
                }
                let n = differ(&rest, &now);
                assert!(n < 60, "{name}: {n} bytes moved");
            }
            assert!(seen.is_none(), "it moves again when motion is back");
        }
        Ok(())
    }
}
