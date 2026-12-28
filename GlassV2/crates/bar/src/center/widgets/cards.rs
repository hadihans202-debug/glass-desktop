use super::*;
const GREEN: u32 = 0xff82efbc;
pub(super) const ROW_H: u32 = 34;
/// A reminder's own layer keys, so ticking one lets the others glide up (slot < 16).
pub(in crate::center) fn rkey(id: u64, slot: usize) -> usize {
    (1usize << 52) | ((id as usize & 0xff_ffff) << 4) | slot
}
/// A file's own layer keys in Recent files (slot < 16), so a new file pushes the rest down.
fn file_key(path: &str, slot: usize) -> usize {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    let h = BuildHasherDefault::<DefaultHasher>::default().hash_one(path) as usize;
    (1usize << 51) | ((h & 0xff_ffff) << 4) | slot
}
fn pile_key(i: usize) -> usize {
    1000 + i * 8
}
/// Return only an artwork layer. Labels, count badges, drag handles and
/// scrub targets stay fixed. A scrolled row is keyed by the file it shows.
pub(super) fn file_artwork(d: &Data, id: usize) -> Option<usize> {
    if d.stack.is_none() {
        let i = id.checked_sub(440)?;
        return d.snapshot.stacks.get(i).map(|_| pile_key(i) + 3);
    }
    if !(430..=437).contains(&id) {
        return None;
    }
    d.files().nth(id - 430).map(|file| file_key(&file.path, 0))
}
fn ring(side: u32, v: u32) -> Result<Node> {
    // A low battery stays red with "Colourful icons" off.
    let green = glass_sys::tint::hue(GREEN, WHITE);
    raster(side, side, |x, y| {
        let (x, y) = (x - 0.5, y - 0.5);
        let r = x.hypot(y);
        let alpha = ((0.045 - (r - 0.448).abs()) * side as f32 * 2. + 0.5).clamp(0., 1.);
        let phase = x.atan2(-y).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        if phase < v as f32 / 100. {
            opacity(if v <= 15 { 0xffff8872 } else { green }, alpha)
        } else {
            opacity(green, alpha * 0.19)
        }
    })
}
fn percent(s: &str) -> Option<u32> {
    s.split_once('%')?
        .0
        .split_whitespace()
        .last()?
        .parse::<u32>()
        .ok()
        .map(|x| x.min(100))
}
pub(super) fn sample(rows: &[String]) -> [Option<u32>; 2] {
    ["CPU", "Memory"].map(|key| {
        rows.iter()
            .find(|s| s.starts_with(key))
            .and_then(|s| percent(s))
    })
}
pub(super) fn clock_face(
    side: u32,
    hour: u32,
    min: u32,
    light: bool,
    second: bool,
) -> Result<Node> {
    let ink = if light { 0xff162539 } else { WHITE };
    let hand_colour = glass_sys::tint::hue(0xffff955e, ink);
    let ring = plain(0xffd9efff);
    let face = plain(if light { 0xffffe6d1 } else { 0xff15243e });
    texture(side, side, side * 2, side * 2, |x, y| {
        let (x, y) = (x - 0.5, y - 0.5);
        let rad = x.hypot(y);
        let hand = |phase: f32, len: f32, width: f32| {
            let (s, c) = (phase * std::f32::consts::TAU).sin_cos();
            let z = x * s - y * c;
            (x * c + y * s).abs() < width && (-0.04..len).contains(&z)
        };
        if second {
            return if hand(0., 0.40, 0.006) || rad < 0.022 {
                hand_colour
            } else {
                0
            };
        }
        if rad > 0.498 {
            return 0;
        }
        let tick = |(n, w): (f32, f32)| (x.atan2(y) * n * 0.5).sin().abs() < w;
        let thick = if side < 50 { 0.025 } else { 0.010 };
        if rad > 0.490 {
            opacity(ring, 0.44)
        } else if rad > 0.404 && rad < 0.46 && tick((12., thick * 12.))
            || hand((hour as f32 + min as f32 / 60.) / 12., 0.24, thick * 1.3)
            || hand(min as f32 / 60., 0.336, thick)
        {
            ink
        } else if side >= 50 && rad > 0.425 && rad < 0.46 && tick((60., 0.39)) {
            MUTED
        } else {
            face
        }
    })
}
fn time(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s
        .split_whitespace()
        .find(|t| t.contains(':'))?
        .split_once(':')?;
    Some((a.parse().ok()?, b.get(..2)?.parse().ok()?))
}
fn clock(ui: &Ui, p: &mut Parts, rows: &[String], w: u32, h: u32) -> Result<()> {
    let (hour, m) = time(&rows[0]).unwrap_or_default();
    let side = h - 46;
    p.push((
        (w - side) / 2,
        8,
        clock_face(side, hour, m, false, false)?.keyed(20),
    ));
    p.push((
        (w - side) / 2,
        8,
        clock_face(side, 0, 0, false, true)?.keyed(21),
    ));
    label(ui, p, 16, h - 31, &rows[0], 16., w / 2, WHITE, 10)?;
    label(ui, p, w - 83, h - 29, "Local time", 12., 72, MUTED, 11)
}
fn plot(w: u32, h: u32, values: &[u32], accent: u32) -> Result<Node> {
    raster(w, h, |x, y| {
        if values.is_empty() {
            return 0;
        }
        let u = x * (values.len() - 1) as f32;
        let i = u.floor() as usize;
        let a = values[i] as f32;
        let b = values[(i + 1).min(values.len() - 1)] as f32;
        let v = 0.97 - (a + (b - a) * u.fract()) / 104.;
        // Distance to finite segments keeps sharp changes rounded at the joins.
        let step = w as f32 / (values.len() - 1).max(1) as f32;
        let py = |value: u32| (0.97 - value as f32 / 104.) * h as f32;
        let mut dist = if values.len() == 1 {
            ((x - 0.97) * w as f32).hypot((y - v) * h as f32)
        } else {
            f32::INFINITY
        };
        for k in i.saturating_sub(1)..(i + 2).min(values.len() - 1) {
            let dx = (u - k as f32) * step;
            let dy = y * h as f32 - py(values[k]);
            let rise = py(values[k + 1]) - py(values[k]);
            let f = ((dx * step + dy * rise) / (step * step + rise * rise)).clamp(0., 1.);
            dist = dist.min((dx - f * step).hypot(dy - f * rise));
        }
        if dist < 1.25 {
            opacity(accent, (1.25 - dist) * 2.)
        } else if values.len() > 1 && y > v {
            opacity(accent, 0.28 * (1. - y))
        } else {
            0
        }
    })
}
fn usage_minutes(s: &str) -> u32 {
    let mut t = 0;
    let mut prev = 0;
    for part in s.split_whitespace() {
        match part {
            "h" => t += prev * 60,
            "min" => t += prev,
            _ => prev = part.parse::<u32>().unwrap_or(0).min(86400),
        }
    }
    t
}
// V1 exposes today's cumulative minutes. Retain only daily totals observed
// by this process. Never infer the distribution of activity before launch.
#[derive(Default)]
pub(crate) struct Usage {
    pub week: bool,
    days: VecDeque<(i32, u32)>,
}
fn local_day() -> i32 {
    let t = preview::time();
    let m = i32::from(t.wMonth);
    let y = i32::from(t.wYear) - i32::from(m <= 2);
    y * 365 + y / 4 - y / 100 + y / 400 + (153 * ((m + 9) % 12) + 2) / 5 + i32::from(t.wDay)
}
impl Usage {
    pub fn observe(&mut self, rows: &[String]) {
        let Some(row) = rows.first() else {
            return;
        };
        if row == "Screen Time off" {
            *self = Self::default();
            return;
        }
        self.record(local_day(), usage_minutes(row));
    }
    fn record(&mut self, day: i32, minutes: u32) {
        self.days.retain(|(k, _)| *k < day && *k > day - 7);
        self.days.push_back((day, minutes));
    }
}
fn duration(min: u32) -> String {
    if min >= 60 {
        format!("{}h {}m", min / 60, min % 60)
    } else {
        format!("{min}m")
    }
}
/// A decorative colour, greyed with "Colourful icons" off.
fn plain(c: u32) -> u32 {
    glass_sys::tint::hue(c, glass_sys::tint::grey(c))
}
pub(super) fn backdrop(k: usize) -> u32 {
    // Weather's card is clear (its sky paints it): plain, it takes its own dark fill.
    if k == 1 && !glass_sys::tint::colourful() {
        return 0xe6262930;
    }
    plain(
        [
            0xf9fff4ee, 0x0016374e, 0xe12c3056, 0xe312414b, 0xe83b2c57, 0xe41b3659, 0xca181b3f,
            0xe6223a53, 0xe64e3343, 0xe91a4c60, 0xec18283b, 0xe2242e4f,
        ][k],
    )
}
pub(super) fn draw(
    ui: &Ui,
    p: &mut Parts,
    t: Tile,
    d: &Data,
    rows: &[String],
    a: &cue::Agenda,
) -> Result<()> {
    let [w, h] = t.extent().map(|x| x as u32);
    let k = t.kind;
    let title = |p: &mut Parts| label(ui, p, 15, 12, NAMES[k], 15., w - 52, WHITE, 3);
    match k {
        0 => {
            let date = preview::time();
            let (month, day, weekday) = if d.sample {
                (12, 17, 4)
            } else {
                (
                    date.wMonth as usize,
                    date.wDay as i32,
                    date.wDayOfWeek as i32,
                )
            };
            let year = if d.sample { 2026 } else { date.wYear };
            let days = |m: usize| match m {
                2 if year.is_multiple_of(4)
                    && (!year.is_multiple_of(100) || year.is_multiple_of(400)) =>
                {
                    29
                }
                2 => 28,
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            let first = day - (weekday + 6) % 7;
            let today = d.today_column();
            let picked = d.picked.unwrap_or(today).min(6);
            // Each column's date: (day of month, its month).
            let column = |i: usize| {
                let value = first + i as i32;
                if value <= 0 {
                    (days(if month == 1 { 12 } else { month - 1 }) + value, month)
                } else if value > days(month) {
                    (value - days(month), month % 12 + 1)
                } else {
                    (value, month)
                }
            };
            let (shown, shown_month) = column(picked);
            let dow = [
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
            ][picked];
            label(
                ui,
                p,
                15,
                11,
                &dow.to_uppercase(),
                11.,
                w - 56,
                glass_sys::tint::hue(0xffba3426, 0xff192537),
                3,
            )?;
            label(ui, p, 14, 26, &shown.to_string(), 32., 55, 0xff192537, 10)?;
            label(
                ui,
                p,
                62,
                40,
                [
                    "",
                    "January",
                    "February",
                    "March",
                    "April",
                    "May",
                    "June",
                    "July",
                    "August",
                    "September",
                    "October",
                    "November",
                    "December",
                ][shown_month],
                16.,
                w - 80,
                0xff192537,
                11,
            )?;
            let span = (w - 22) / 7;
            let x_of = |i: usize| 11 + i as u32 * span;
            // One highlight that glides to the picked day: red for today, ink for another.
            p.push((
                x_of(picked) + (span - 20) / 2,
                70,
                rect(
                    20,
                    20,
                    if picked == today {
                        glass_sys::tint::hue(0xffe9503b, 0xff192537)
                    } else {
                        0xff192537
                    },
                    10.,
                )?
                .keyed(50),
            ));
            for i in 0..7 {
                center(
                    ui,
                    p,
                    x_of(i),
                    72,
                    span,
                    &column(i).0.to_string(),
                    11.,
                    if i == picked {
                        WHITE
                    } else if i == today {
                        glass_sys::tint::hue(0xffe9503b, 0xff293445)
                    } else {
                        0xff293445
                    },
                    60 + i,
                )?;
            }
            // The whole cell is the click target, above the highlight and the numbers.
            for i in 0..7 {
                p.push((x_of(i), 66, rect(span, 28, 0, 0.)?.keyed(300 + i)));
            }
            p.push((
                15,
                h - 51,
                rect(3, 36, glass_sys::tint::hue(0xffff7456, 0xff495463), 1.5)?.keyed(12),
            ));
            label(
                ui,
                p,
                25,
                h - 52,
                rows.get(2).map_or("No events", String::as_str),
                14.,
                w - 38,
                0xff182335,
                13,
            )?;
            if let Some(event) = d.event(a) {
                label(ui, p, 25, h - 30, &when(event), 11., w - 38, 0xff495463, 14)?;
            }
        }
        1 => scene::draw(ui, p, d, rows, w, h)?,
        2 => {
            title(p)?;
            let n = rows.len().min(3) as u32;
            center(
                ui,
                p,
                w - 85,
                12,
                50,
                if d.twelve { "12 hr" } else { "24 hr" },
                12.,
                WHITE,
                19,
            )?;
            for (i, line) in rows.iter().take(3).enumerate() {
                let y = 38 + i as u32 * ((h - 44) / n);
                let (city, tm) = line.split_once("  ").unwrap_or((line, ""));
                if let Some((hr, m)) = time(tm) {
                    p.push((
                        14,
                        y,
                        clock_face(31, hr, m, (6..18).contains(&hr), false)?.keyed(50 + i),
                    ))
                }
                label(ui, p, 54, y + 6, city, 13., w - 145, WHITE, 10 + i)?;
                let mut parts = tm.split_whitespace();
                let mut value = parts.next().unwrap_or_default().to_string();
                if d.twelve
                    && let Some((hour, min)) = time(tm)
                {
                    value = format!(
                        "{}:{min:02} {}",
                        (hour + 11) % 12 + 1,
                        if hour < 12 { "AM" } else { "PM" }
                    );
                }
                label(ui, p, w - 91, y + 5, &value, 14., 85, WHITE, 15 + i)?;
                if let Some(shift) = parts.next() {
                    label(ui, p, w - 41, y + 20, shift, 10., 39, MUTED, 20 + i)?;
                }
            }
        }
        3 => {
            title(p)?;
            let n = rows.len().min(3) as u32;
            let span = (w - 20) / n;
            let side = (span - 8).min(h - 98).min(72);
            let y = (h - side - 16) / 2;
            for (i, line) in rows.iter().take(3).enumerate() {
                let left = 10 + i as u32 * span;
                let x = left + (span - side) / 2;
                let name = line.split_once("  ").map_or(line.as_str(), |v| v.0);
                let pct = percent(line);
                let glyph = if name == "Laptop" {
                    '\u{e7f8}'
                } else if name.to_lowercase().contains("key") {
                    '\u{e765}'
                } else {
                    '\u{e7f6}'
                };
                if let Some(v) = pct {
                    p.push((x, y, ring(side, v)?.keyed(50 + i)))
                }
                let icon = ui.symbol(glyph, 19., WHITE)?;
                let (a, b) = icon.size();
                p.push((x + (side - a) / 2, y + (side - b) / 2, icon.keyed(56 + i)));
                center(
                    ui,
                    p,
                    left,
                    y + side + 2,
                    span,
                    &pct.map_or("—".into(), |v| format!("{v}%")),
                    14.,
                    WHITE,
                    60 + i,
                )?;
                center(ui, p, left, y + side + 22, span, name, 11., MUTED, 65 + i)?;
                if line.contains("Charging") {
                    p.push((
                        x + side - 15,
                        y,
                        ui.symbol('\u{e945}', 15., glass_sys::tint::hue(GREEN, WHITE))?
                            .keyed(70 + i),
                    ))
                }
            }
        }
        4 => {
            title(p)?;
            let width = (w - 48) / 2;
            for (i, name) in ["CPU", "Memory"].iter().enumerate() {
                let x = 16 + i as u32 * (width + 16);
                let values: Vec<_> = d.history.iter().filter_map(|v| v[i]).collect();
                label(ui, p, x, 44, name, 12., width, MUTED, 10 + i)?;
                let latest = sample(rows)[i].map_or("—".into(), |v| format!("{v}%"));
                label(ui, p, x, 60, &latest, 22., width, WHITE, 14 + i)?;
                p.push((
                    x,
                    93,
                    plot(
                        width,
                        h - 107,
                        &values,
                        glass_sys::tint::hue([0xffc9a4ff, 0xff8ae4ff][i], MUTED),
                    )?
                    .keyed(22 + i),
                ));
            }
            if let Some(power) = rows
                .last()
                .filter(|s| s.contains("battery") || s.contains("saver") || s.contains("Plugged"))
            {
                label(ui, p, w - 131, 14, power, 11., 98, MUTED, 17)?;
            }
        }
        5 => {
            title(p)?;

            if rows[0] == "Screen Time off" {
                return nothing(ui, p, k, &rows[0], w, (h - 156) / 2 + 10);
            }
            let weekly = d.usage.week;
            p.push((
                w - if weekly { 77 } else { 115 },
                10,
                rect(41, 22, 0x30ffffff, 11.)?.keyed(26),
            ));
            center(ui, p, w - 115, 13, 41, "Day", 11., WHITE, 27)?;
            center(ui, p, w - 76, 13, 41, "Week", 11., WHITE, 28)?;
            for i in 0..2 {
                p.push((
                    w - 115 + i * 40,
                    7,
                    rect(40, 27, 0, 0.)?.keyed(410 + i as usize),
                ));
            }
            if weekly {
                let today = local_day();
                let mut values = [None; 7];
                for &(day, v) in &d.usage.days {
                    if (0..7).contains(&(today - day)) {
                        values[(6 + day - today) as usize] = Some(v);
                    }
                }
                let max = values.iter().flatten().copied().max().unwrap_or(0).max(1);
                let total = values.iter().flatten().sum();
                label(
                    ui,
                    p,
                    15,
                    41,
                    &format!(
                        "{}  ·  {} of 7 days",
                        duration(total),
                        values.iter().flatten().count()
                    ),
                    14.,
                    w - 30,
                    WHITE,
                    10,
                )?;
                let weekday = preview::time().wDayOfWeek as usize;
                let slot = (w - 24) / 7;
                for (i, v) in values.iter().enumerate() {
                    let x = 12 + slot * i as u32;
                    let height = v.map_or(2, |v| (v * (h - 101) / max).max(3));
                    p.push((
                        x + 3,
                        h - 35 - height,
                        rect(
                            slot - 6,
                            height,
                            if v.is_some() {
                                glass_sys::tint::hue(0xff8cdec8, MUTED)
                            } else {
                                0x42ffffff
                            },
                            3.,
                        )?
                        .keyed(50 + i),
                    ));
                    center(
                        ui,
                        p,
                        x,
                        h - 27,
                        slot,
                        ["S", "M", "T", "W", "T", "F", "S"][(weekday + i + 1) % 7],
                        11.,
                        MUTED,
                        60 + i,
                    )?;
                }
                return Ok(());
            }
            let total = rows[0].trim_end_matches(" today");
            let mins = usage_minutes(total);
            label(ui, p, 15, 39, total, 19., w - 30, WHITE, 10)?;
            let mut used = 0;
            // Three greys keep the apps apart with "Colourful icons" off.
            let colors = [
                (0xff7fdaff, 0xffeef0f4),
                (0xffceb1ff, 0xffc3c7cf),
                (0xff83e6c6, 0xff9a9fa9),
            ]
            .map(|(c, plain)| glass_sys::tint::hue(c, plain));
            for (i, row) in rows.iter().skip(1).take(2).enumerate() {
                let (name, amount) = row.rsplit_once("  ").unwrap_or((row, ""));
                let m = usage_minutes(amount);
                used += m;
                let x = 15 + i as u32 * ((w - 24) / 3);
                label(
                    ui,
                    p,
                    x,
                    h - 51,
                    name.trim(),
                    11.,
                    (w - 32) / 3,
                    colors[i],
                    11 + i,
                )?;
                label(
                    ui,
                    p,
                    x,
                    h - 33,
                    &duration(m),
                    13.,
                    (w - 32) / 3,
                    WHITE,
                    15 + i,
                )?;
                if let Some(mins) = std::num::NonZeroU32::new(mins) {
                    let left = (w - 30) * (used - m) / mins;
                    let right = (w - 30) * used / mins;
                    p.push((
                        15 + left,
                        76,
                        rect(
                            (right - left).saturating_sub(2).max(1),
                            h - 137,
                            colors[i],
                            4.,
                        )?
                        .keyed(20 + i),
                    ));
                }
            }
            if mins > used {
                let x = 15 + 2 * ((w - 24) / 3);
                label(ui, p, x, h - 51, "Other", 11., (w - 32) / 3, colors[2], 13)?;
                label(
                    ui,
                    p,
                    x,
                    h - 33,
                    &duration(mins - used),
                    13.,
                    (w - 32) / 3,
                    WHITE,
                    17,
                )?;
                let start = 15 + (w - 30) * used / mins;
                p.push((
                    start,
                    76,
                    rect(w - 15 - start, h - 137, colors[2], 4.)?.keyed(22),
                ));
            }
        }
        6 => {
            let img = if let Some(img) = &d.snapshot.photo {
                let ratio = (w as f32 / img.width as f32).min(h as f32 / img.height as f32);
                let iw = ((img.width as f32 * ratio) as u32).clamp(1, w);
                let ih = ((img.height as f32 * ratio) as u32).clamp(1, h);
                Node::leaf(
                    iw,
                    ih,
                    Paint::Image {
                        width: img.width,
                        height: img.height,
                        bgra: img.pixels.clone(),
                    },
                )?
            } else {
                scenic(w, h)?
            };
            p.push(((w - img.size().0) / 2, (h - img.size().1) / 2, img.keyed(8)));
            p.push((
                0,
                h - 60,
                raster(w, 60, |_, v| opacity(0xff0a1229, v * 0.9))?.keyed(7),
            ));
            label(ui, p, 16, h - 35, "Photos", 16., w - 68, WHITE, 10)?;
            label(ui, p, w - 40, h - 34, "›", 16., 22, WHITE, 11)?;
        }
        7 if d.stack.is_none() => {
            label(ui, p, 15, 12, "Desktop", 15., w - 52, WHITE, 3)?;
            let cols = if rows.len() > 9 { 4 } else { 3 };
            let cw = (w - 20) / cols;
            let ch = (h - 46) / (rows.len() as u32).div_ceil(cols).max(2);
            for (i, &(name, count)) in d.snapshot.stacks.iter().enumerate() {
                let (color, icon) = match name {
                    "Downloads" => (0xff30be58, '\u{e896}'),
                    "Images" => (0xffbf5af2, '\u{e91b}'),
                    "Documents" => (0xff0a84ff, '\u{e8a5}'),
                    "Videos" => (0xffff453a, '\u{e714}'),
                    "Audio" => (0xffff375f, '\u{e8d6}'),
                    "Archives" => (0xffac8e68, '\u{e7b8}'),
                    "Installers" => (0xff5e5ce6, '\u{ecaa}'),
                    "Shortcuts" => (0xff64a0ff, '\u{e71b}'),
                    "Folders" => (0xff32ade6, '\u{e8b7}'),
                    _ => (0xff888890, '\u{e7c3}'),
                };
                let color = glass_sys::tint::hue(color, 0xff6c7079);
                let x = 10 + i as u32 % cols * cw;
                let y = 38 + i as u32 / cols * ch;
                let side = (ch - 18).min(54).min(cw - 12);
                let left = x + (cw - side) / 2 - 3;
                let key = pile_key(i);
                for j in (0..count.min(3)).rev() {
                    p.push((
                        left + 3 * j as u32,
                        y + 4 - 2 * j as u32,
                        rect(
                            side,
                            side - 2,
                            if j == 0 { color } else { opacity(color, 0.48) },
                            5.,
                        )?
                        .keyed(key + j),
                    ));
                }
                let preview = d.scrub.filter(|s| s.0 == i).and_then(|s| {
                    d.snapshot
                        .recent
                        .iter()
                        .filter(|f| f.group == name)
                        .nth(s.1)
                });
                let symbol = if let Some(img) = preview.and_then(|f| f.icon.as_ref()) {
                    let scale = (side - 4) as f32 / img.width.max(img.height) as f32;
                    Node::leaf(
                        ((img.width as f32 * scale) as u32).max(1),
                        ((img.height as f32 * scale) as u32).max(1),
                        Paint::Image {
                            width: img.width,
                            height: img.height,
                            bgra: img.pixels.clone(),
                        },
                    )?
                } else {
                    ui.symbol(icon, (side / 2) as f32, WHITE)?
                }
                .keyed(key + 3);
                p.push((
                    left + (side - symbol.size().0) / 2,
                    y + 3 + side.saturating_sub(symbol.size().1) / 2,
                    symbol,
                ));
                // V1 caps pile counts at 99+ and overlays a white count badge
                // on the top corner. A side label clipped multi-digit counts.
                let count = if count > 99 {
                    "99+".to_owned()
                } else {
                    count.to_string()
                };
                let badge = ui
                    .label(&count, 10., 650, 24, false, 0xff182234)?
                    .keyed(key + 4);
                let (bw, bh) = badge.size();
                let width = (bw + 6).max(18);
                let height = (bh + 2).max(16);
                p.push((
                    (left + side).saturating_sub(width / 2).min(x + cw - width),
                    y,
                    rect(width, height, WHITE, height as f32 / 2.)?
                        .keyed(key + 6)
                        .with_children(vec![((width - bw) / 2, (height - bh) / 2, badge)])?,
                ));
                center(
                    ui,
                    p,
                    x,
                    y + side + 2,
                    cw,
                    preview.map_or(name, |f| &f.name),
                    if cw >= 80 { 12. } else { 10. },
                    WHITE,
                    key + 5,
                )?;
                p.push((x, y, rect(cw, ch, 0, 0.)?.keyed(440 + i)));
            }
        }
        7 => {
            label(
                ui,
                p,
                15,
                12,
                &format!("‹  {}", d.stack.unwrap_or_default()),
                15.,
                w.saturating_sub(89),
                WHITE,
                3,
            )?;
            let glyph = ui.symbol('\u{e8a7}', 14., WHITE)?;
            p.push((
                w - 69,
                7,
                rect(28, 28, 0, 14.)?
                    .keyed(450)
                    .accessible("Show all in Explorer", glass_ui::Role::Button)
                    .with_children(vec![(7, 7, glyph)])?,
            ));
            let room = (h.saturating_sub(44) / ROW_H) as usize;
            let n = rows.len().min(room);
            for (i, row) in rows.iter().take(room).enumerate() {
                let bow = if n > 1 {
                    (26. * (std::f32::consts::PI * i as f32 / (n - 1) as f32).sin()) as u32
                } else {
                    0
                };
                let y = 40 + i as u32 * ROW_H;
                let (name, ago) = row.split_once('\t').unwrap_or((row, ""));
                let file = d.files().nth(i);
                let slot = |n: usize| file.map_or(100 + i * 4 + n, |f| file_key(&f.path, n));
                let side = 28;
                match file.and_then(|f| f.icon.as_ref()) {
                    Some(img) => {
                        let scale = side as f32 / img.width.max(img.height) as f32;
                        let (iw, ih) = (
                            ((img.width as f32 * scale).round() as u32).max(1),
                            ((img.height as f32 * scale).round() as u32).max(1),
                        );
                        p.push((
                            14 + bow + (side - iw) / 2,
                            y + (side - ih) / 2,
                            Node::leaf(
                                iw,
                                ih,
                                Paint::Image {
                                    width: img.width,
                                    height: img.height,
                                    bgra: img.pixels.clone(),
                                },
                            )?
                            .keyed(slot(0)),
                        ))
                    }
                    None => {
                        let folder = file.is_some_and(|f| f.folder);
                        p.push((
                            14 + bow,
                            y,
                            rect(
                                side,
                                side,
                                glass_sys::tint::hue(
                                    if folder { 0xff4a9fe0 } else { 0xff6b7fd8 },
                                    0xff6c7079,
                                ),
                                7.,
                            )?
                            .keyed(slot(0))
                            .with_children(vec![(
                                6,
                                5,
                                ui.symbol(
                                    if folder { '\u{e8b7}' } else { '\u{e8a5}' },
                                    16.,
                                    WHITE,
                                )?
                                .keyed(slot(3)),
                            )])?,
                        ))
                    }
                }
                label(
                    ui,
                    p,
                    52 + bow,
                    y,
                    name,
                    13.,
                    w - 52 - 14 - bow,
                    WHITE,
                    slot(1),
                )?;
                label(
                    ui,
                    p,
                    52 + bow,
                    y + 16,
                    ago,
                    11.,
                    w - 52 - 14 - bow,
                    MUTED,
                    slot(2),
                )?;
            }
            // Click targets last: they sit above everything else in the row.
            for i in 0..rows.len().min(room) {
                p.push((
                    6,
                    38 + i as u32 * ROW_H,
                    rect(w - 12, ROW_H - 2, 0, 0.)?.keyed(430 + i),
                ));
            }
        }
        8 => {
            title(p)?;
            let list: Vec<_> = a.items.iter().filter(|e| e.reminder).take(8).collect();
            let open = a
                .items
                .iter()
                .filter(|e| e.reminder && !d.done.contains(&e.id))
                .count();
            let peach = glass_sys::tint::hue(0xffffd197, MUTED);
            p.push((w - 57, 12, rect(22, 18, peach, 9.)?.keyed(56)));
            center(
                ui,
                p,
                w - 57,
                13,
                22,
                &open.to_string(),
                11.,
                0xff382136,
                57,
            )?;
            let room = (h.saturating_sub(40 + 36) / 26) as usize;
            for (i, e) in list.iter().take(room).enumerate() {
                let y = 40 + i as u32 * 26;
                let done = d.done.contains(&e.id);
                p.push((
                    15,
                    y + 1,
                    Node::leaf(
                        16,
                        16,
                        Paint::Rect {
                            argb: if done { peach } else { 0 },
                            radius: 8.,
                            border: Some(peach),
                        },
                    )?
                    .keyed(rkey(e.id, 0)),
                ));
                if done {
                    p.push((
                        18,
                        y + 4,
                        ui.symbol('\u{e73e}', 10., 0xff382136)?.keyed(rkey(e.id, 3)),
                    ));
                }
                // 37: the day when it is not today, and red once it is late.
                let due = (e.start > 0).then(|| {
                    let time = widget_data::local_clock(e.start, glass_sys::preview::clock_24h());
                    cue::due_text(e.start, feed::today(), feed::now(), &time)
                });
                let wide = match &due {
                    Some((text, _)) => ui
                        .label(text, 11., 400, 120, false, MUTED)?
                        .size()
                        .0
                        .max(42),
                    None => 0,
                };
                let room_w = w - 42 - if due.is_some() { wide + 16 } else { 14 };
                let retry = d
                    .retry
                    .contains(&e.id)
                    .then(|| format!("Retry · {}", e.title));
                label(
                    ui,
                    p,
                    40,
                    y,
                    retry.as_deref().unwrap_or(&e.title),
                    13.,
                    room_w,
                    if done { 0xffb8abb5 } else { WHITE },
                    rkey(e.id, 1),
                )?;
                if let Some((due, late)) = due {
                    let ink = if late && !done { 0xffff8a80 } else { MUTED };
                    label(
                        ui,
                        p,
                        w - 12 - wide,
                        y + 2,
                        &due,
                        11.,
                        wide,
                        ink,
                        rkey(e.id, 2),
                    )?;
                }
            }
            if list.is_empty() {
                nothing(ui, p, k, "All done", w, (h - 156) / 2)?;
            } else if list.len() > room {
                label(
                    ui,
                    p,
                    w - 80,
                    h - 26,
                    &format!("+{} more", list.len() - room),
                    11.,
                    66,
                    MUTED,
                    58,
                )?;
            }
            // "+ New", always the last row: one click opens the field.
            p.push((16, h - 24, ui.symbol('\u{e710}', 12., peach)?.keyed(59)));
            label(ui, p, 38, h - 28, "New", 13., 60, peach, 54)?;
            for i in 0..list.len().min(room) {
                p.push((
                    10,
                    38 + i as u32 * 26,
                    rect(w - 20, 26, 0, 0.)?.keyed(400 + i),
                ));
            }
            p.push((10, h - 32, rect(96, 28, 0, 0.)?.keyed(420)));
        }
        9 => {
            title(p)?;
            let event = a.meeting(feed::now());
            let teal = glass_sys::tint::hue(0xffa0ffeb, MUTED);
            label(ui, p, 15, 38, &rows[0], 13., w - 30, teal, 10)?;
            if let Some(e) = event {
                label(ui, p, 15, 58, &e.title, 17., w - 30, WHITE, 11)?;
                let details = if d.details {
                    format!(
                        "{}  ·  {} min",
                        when(e),
                        (e.end - e.start).max(0) / (60 * feed::SECOND)
                    )
                } else {
                    when(e)
                };
                label(
                    ui,
                    p,
                    15,
                    if h < 170 { 81 } else { 84 },
                    &details,
                    12.,
                    w - 30,
                    MUTED,
                    12,
                )?;
                let ratio =
                    1. - (e.start - feed::now()).max(0) as f32 / (15 * 60 * feed::SECOND) as f32;
                p.push((14, h - 52, crate::draw::rail(20, w - 30, 4, WHITE)?));
                p.push((
                    15,
                    h - 51,
                    rect(
                        (((w - 30) as f32 * ratio.clamp(0., 1.)) as u32).max(1),
                        4,
                        glass_sys::tint::hue(0xff97f5f3, WHITE),
                        2.,
                    )?
                    .keyed(21),
                ));
                label(
                    ui,
                    p,
                    15,
                    h - 36,
                    if e.join.is_some() && a.upcoming(feed::now()).is_some_and(|v| v.id == e.id) {
                        "Join meeting ↗"
                    } else if d.details {
                        "Back"
                    } else {
                        "Details ›"
                    },
                    13.,
                    w - 30,
                    0xff9bfff3,
                    13,
                )?;
            }
        }
        10 => clock(ui, p, rows, w, h)?,
        11 => player::draw(ui, p, d, w, h)?,
        _ => {}
    }
    Ok(())
}
fn when(e: &glass_sys::agenda::Event) -> String {
    if glass_sys::gcal_api::all_day(e) {
        return "All day".into();
    }
    format!(
        "{} – {}",
        widget_data::local_time(e.start),
        widget_data::local_time(e.end)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usage_rollover() {
        let mut u = Usage::default();
        for day in 1..=9 {
            u.record(day, 20);
        }
        u.record(9, 45);
        assert_eq!(u.days.len(), 7);
        assert_eq!(u.days.back(), Some(&(9, 45)));
        assert_eq!(usage_minutes("1 h 13 min today"), 73);
        assert_eq!(sample(&["Memory  51%".into()]), [None, Some(51)]);
    }
}

#[test]
fn local_depth_tracks_visible_file_art_and_releases_on_reduced_motion() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut d = Data::fixture();
    let blank = cue::Agenda::default();
    let motion = glass_ui::Motion::resolve(
        glass_ui::Preset::Press,
        "widgets",
        |_| None,
        true,
        false,
        false,
    );
    for (stack, id) in [(None, 440), (Some("Downloads"), 430)] {
        d.stack = stack;
        let (tree, keys) = super::controls(&ui, 7, &blank, &d)?;
        let mut host = ui.host(glass_ui::Kind::Popup, &tree, 200, false)?;
        let art = file_artwork(&d, id).ok_or("missing file art")?;
        assert!(!keys.contains(&art));
        assert!(file_artwork(&d, 4).is_none());
        host.layer(art)?;
        for active in [true, false, true] {
            host.icon_depth(art, active, motion)?;
        }
        host.icon_depth(
            art,
            false,
            glass_ui::Motion {
                fade: true,
                ..motion
            },
        )?;
        assert_eq!(host.layer(art)?.Scale()?.X, 1.);
    }
    let second = file_artwork(&d, 431).ok_or("missing second item")?;
    d.file_offset = 1;
    assert_eq!(file_artwork(&d, 430), Some(second));
    Ok(())
}
