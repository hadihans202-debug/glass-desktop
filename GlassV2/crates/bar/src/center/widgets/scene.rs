//! One landscape. Sun, moon and stars sit behind the ridgeline, weather in front.
use super::*;
use widget_data::Forecast;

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
fn mountain(u: f32, v: f32, s: Sky, snow: bool) -> u32 {
    let ridge = range(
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
    );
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
    let lit = |night, day| mix(night, day, s.light);
    let mut color = if v >= 0.61 {
        let wave = hash((v * 380.).floor() as u32 * 100 + (u * 16.) as u32);
        let water = mix(lit(0x252f56, 0x7ab6c6), 0x071837, (v - 0.61) * 2.55);
        let glow = if s.night { s.moon } else { s.sun };
        let t = ease((0.45 - glow[1]) * 6.)
            * (1. - (u - glow[0]).abs() * 7.).max(0.)
            * (wave % 100) as f32
            / 250.;
        mix(
            water,
            if s.night { 0xa4cbff } else { 0xffcb8c },
            t * (1. - (v - 0.61) * 2.),
        )
    } else if v > front {
        mix(lit(0x182443, 0x34567a), 0xffb693, s.warmth * 0.24)
    } else if v > ridge {
        if snow && v < ridge + 0.048 {
            lit(0x435172, 0xe6effc)
        } else {
            mix(lit(0x283259, 0x7094b4), 0xe68883, s.warmth * 0.45)
        }
    } else {
        return 0;
    };
    let shore = if u < 0.4 {
        0.40 + u * 0.61
    } else {
        0.61 - (u - 0.58) * 0.27
    };
    let trunk = (u * 83.) as u32;
    let peak = (hash(trunk) % 70) as f32 / 540.;
    let branch = (1. - ((u * 83.).fract() - 0.5).abs() * 2.).max(0.);
    if v < 0.625 && (u < 0.34 || u > 0.61) && v > shore - peak * branch {
        color = lit(0x0a142b, 0x163851);
    }
    let x = (u - 0.735).abs();
    if x < 0.051 && (0.475..0.559).contains(&v) {
        color = lit(0x382434, 0x884c39);
        if (0.493..0.531).contains(&v) && (0.014..0.034).contains(&x) {
            color = mix(0xfffdeaa5, 0xffdfb888, s.light)
        }
    }
    if x < 0.067 && v > 0.421 + x * 0.91 && v < 0.484 {
        color = if snow {
            lit(0x52627e, 0xf9fbff)
        } else {
            0xff24243c
        }
    }
    mix(color, 0x07162f, (v - 0.58).max(0.) * 1.73)
}
fn precip(code: i32) -> u8 {
    match code {
        71..=77 | 85 | 86 => 2,
        51..=67 | 80..=82 | 95..=99 => 1,
        _ => 0,
    }
}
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
fn cloud(w: u32) -> Result<Node> {
    raster(w, w * 2 / 3, |x, y| {
        let a = ((x - 0.39) * 1.5).hypot(y - 0.44);
        let b = ((x - 0.69) * 1.5).hypot(y - 0.54);
        let c = ((x - 0.2) * 1.5).hypot(y - 0.58);
        if a < 0.36
            || b < 0.27
            || c < 0.23
            || ((0.2..0.69).contains(&x) && (0.5..0.81).contains(&y))
        {
            mix(0xfafdff, 0x85a7d3, ease(y))
        } else {
            0
        }
    })
}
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
    let selected = f.outlook.iter().find(|row| d.selected_day == Some(row.0));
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
    let sky = texture(w, h, 58, 72, |u, v| {
        let noon = mix(0x166fcc, 0xbbe8fc, v * 1.8);
        let twilight = mix(0x685892, 0xffaf72, v * 2.1);
        let base = mix(mix(0x081335, 0x515790, v * 1.6), noon, s.light);
        let color = mix(base, twilight, s.warmth);
        mix(color, 0x132944, 0.43 * ease((0.52 - u) * 2.))
    })?;
    p.push((0, 0, sky.keyed(200)));
    let stars = raster(w, h, |x, y| {
        let n = hash((y * h as f32) as u32 * w + (x * w as f32) as u32);
        if n % 650 < 2 {
            opacity(0xffffffff, (1. - s.light) * 0.96)
        } else {
            0
        }
    })?;
    p.push((0, 0, stars.keyed(201)));
    let side = (h * 28 / 100).min(w / 3);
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
    // One cloud bank gathers over the sun as cover rises. Keep a separate,
    // smaller foreground icon so the weather stays legible after sunset.
    let cloud_bank = |amount: f32| {
        texture(w, h, 100, 78, |x, y| {
            let edge = 0.30 + 0.05 * (x * 14.).sin() + 0.03 * (x * 33.).cos();
            opacity(
                mix(0x374e70, 0xbad0df, ease(y * 2.)),
                amount * ease((edge - y) * 5. + 0.5),
            )
        })
    };
    p.push((0, 0, cloud_bank(cover)?.keyed(204)));
    if let Some(old) = d.prior_cover
        && old > coverage(&f, code)
    {
        p.push((
            0,
            0,
            cloud_bank((old as f32 / 100. - cover) / (1. - cover))?.keyed(215),
        ));
    }
    p.push((0, 0, landscape(w, h, s, wet == 2)?.keyed(205)));
    if wet > 0 {
        // A wrapped texture plus a second copy crossing the seam. No UI tick per drop.
        let sheet = raster(w, h, |x, y| {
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
        })?;
        p.push((0, 0, sheet.clone().keyed(206)));
        p.push((0, 0, sheet.keyed(207)));
    }
    if code >= 2 || wet > 0 {
        let cw = (w / 4).min(86);
        p.push((w - cw - 19, 13, cloud(cw)?.keyed(208)));
        if wet > 0 {
            for i in 0..4 {
                let x = w - cw - 9 + i * cw / 5;
                let y = 14 + cw / 2 + (i % 2) * 5;
                p.push((
                    x,
                    y,
                    rect(
                        3,
                        if wet == 2 { 3 } else { 8 },
                        if wet == 2 { 0xffffffff } else { 0xff8ddfff },
                        1.5,
                    )?
                    .keyed(209 + i as usize),
                ));
            }
        }
    }
    let shade = texture(w, h, 60, 60, |x, y| {
        opacity(
            0xff071328,
            (0.64 * ease((0.6 - x) * 2.)).max(0.89 * ease((y - 0.54) * 3.3)),
        )
    })?;
    p.push((0, 0, shade.keyed(214)));
    let left = 14;
    let city = if !d.snapshot.weather[1].is_empty() {
        format!("{}  {}", rows[0], if d.city == 0 { "● ○" } else { "○ ●" })
    } else {
        rows[0].clone()
    };
    label(ui, p, left, 12, &city, 14., w - 105, WHITE, 10)?;
    let (t, condition) = rows
        .get(1)
        .and_then(|s| s.split_once("  "))
        .unwrap_or(("—", "Unavailable"));
    let updated;
    let forecast_line;
    let (t, condition) = if let Some(&(day, high, _, kind)) = selected {
        updated = format!("{high}°");
        forecast_line = format!(
            "{} · {}",
            weekday(day),
            widget_data::weather_condition(kind)
        );
        (updated.as_str(), forecast_line.as_str())
    } else if let Some((temp, kind)) = hourly_update(&f, now).filter(|_| !d.sample) {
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
    if let Some(hl) = stale
        .as_ref()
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
        let col = if mark == '☀' { 0xffffd872 } else { WHITE };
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
pub(super) fn animate(host: &Host, d: &Data, m: Motion, prior: Option<u8>) -> Result<()> {
    let (f, now, code) = conditions(d);
    let curr = Sky::at(&f, now);
    let next = Sky::at(&f, now + 60);
    let live = m.live && !m.fade && !m.instant;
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
    if host.layer(208).is_ok() {
        host.widget_bob(208, live)?;
    }
    let wet = precip(code);
    if wet > 0 && host.layer(206).is_ok() {
        for j in 0..2 {
            let phase = j as f32;
            if live && prior.is_some_and(|old| old < 75) {
                host.widget_fade(206 + j, 0., 0)?;
                host.widget_fade(206 + j, 1., 3200)?;
            } else {
                host.widget_fade(206 + j, if j == 0 || live { 1. } else { 0. }, 0)?;
            }
            host.widget_travel(
                206 + j,
                [0., -h * phase],
                [0., h * (1. - phase)],
                if live {
                    if wet == 1 { 1.1 } else { 6. }
                } else {
                    0.
                },
                true,
            )?;
        }
        for i in 0..4 {
            host.widget_travel(
                209 + i,
                [0., 0.],
                [-4., 13.],
                if live { 0.6 + i as f32 * 0.12 } else { 0. },
                true,
            )?;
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
}
