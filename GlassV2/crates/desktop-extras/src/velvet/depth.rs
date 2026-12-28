//! The depth wallpaper's parts that are plain numbers: the layers of the Windows picture (the
//! subject, how near each place is, and what lies behind the subject), the clock drawn as a
//! picture, and the spring the pointer pulls. Everything stays in memory.
use glass_sys::file_tools::subject;

/// The layers are made from the picture at this width (and the screen's shape).
pub(super) const SMALL: u32 = 480;

pub(super) struct Layers {
    pub(super) size: [u32; 2],
    /// Two bytes a pixel: the subject (0..255), and how near (255 = nearest).
    pub(super) pairs: Vec<u8>,
    /// BGRA: the picture with the subject's place filled from around it.
    pub(super) fill: Vec<u8>,
    /// A clear subject was found (else Settings says to draw a box around it).
    pub(super) subject: bool,
}

/// `picture`: BGRA of `size`, the screen's crop. `hint`: the box the owner drew, parts 0..1.
/// Real depth when the model file is there and runs; else colour groups and a ground ramp.
pub(super) fn layers(picture: &[u8], size: [u32; 2], hint: Option<[f32; 4]>) -> Layers {
    layers_from(picture, size, hint, subject::depth(picture, size))
}

fn layers_from(
    picture: &[u8],
    size: [u32; 2],
    hint: Option<[f32; 4]>,
    depth: Option<Vec<u8>>,
) -> Layers {
    let [w, h] = size.map(|v| v as usize);
    let mask = match &depth {
        Some(depth) if hint.is_none() => nearest(depth),
        _ => subject::mask(picture, size, hint),
    };
    let mask = mask.unwrap_or_else(|| vec![0; w * h]);
    let near = depth.unwrap_or_else(|| {
        // Lower on the screen is nearer; the subject stands in front of all of it.
        (0..w * h)
            .map(|i| {
                let ramp = ((i / w) * 200 / h.max(1)) as u8;
                ramp.max(mask[i])
            })
            .collect()
    });
    let fill = fill(picture, [w, h], &mask);
    let subject = mask.iter().any(|&m| m > 0);
    let pairs = mask.iter().zip(&near).flat_map(|(m, n)| [*m, *n]).collect();
    Layers {
        size,
        pairs,
        fill,
        subject,
    }
}

/// The near part of a real depth picture as a soft mask: split where the two halves differ most
/// (Otsu). `None` unless it is a fair part of the picture and clearly nearer.
fn nearest(depth: &[u8]) -> Option<Vec<u8>> {
    let mut count = [0f64; 256];
    for d in depth {
        count[usize::from(*d)] += 1.;
    }
    let total = depth.len() as f64;
    let all: f64 = count.iter().enumerate().map(|(i, c)| i as f64 * c).sum();
    let (mut below, mut sum, mut best) = (0., 0., (0., 0., 0., 0.));
    for (i, c) in count.iter().enumerate() {
        below += c;
        sum += i as f64 * c;
        let above = total - below;
        if below == 0. || above == 0. {
            continue;
        }
        let (far, near) = (sum / below, (all - sum) / above);
        let apart = near - far;
        let score = below * above * apart * apart;
        if score > best.0 {
            // Halfway between the two groups' means, not at the edge of one of them.
            best = (score, (far + near) / 2., apart, above / total);
        }
    }
    let (_, cut, apart, share) = best;
    if apart < 40. || !(0.04..=0.6).contains(&share) {
        return None;
    }
    let cut = cut as f32;
    Some(
        depth
            .iter()
            .map(|d| {
                let t = ((f32::from(*d) - cut) / 16. + 0.5).clamp(0., 1.);
                (t * t * (3. - 2. * t) * 255.).round() as u8
            })
            .collect(),
    )
}

/// The subject's place (grown a little, so its fringe does not stay) filled from around it:
/// averaged down until nothing is missing, then up into the hole.
fn fill(picture: &[u8], [w, h]: [usize; 2], mask: &[u8]) -> Vec<u8> {
    const GROW: usize = 3;
    let across: Vec<bool> = (0..w * h)
        .map(|i| {
            let (x, row) = (i % w, i - i % w);
            (x.saturating_sub(GROW)..(x + GROW + 1).min(w)).any(|x| mask[row + x] > 8)
        })
        .collect();
    let hole = |i: usize| {
        let (x, y) = (i % w, i / w);
        (y.saturating_sub(GROW)..(y + GROW + 1).min(h)).any(|y| across[y * w + x])
    };
    let dots: Vec<[f32; 4]> = (0..w * h)
        .map(|i| {
            let p = &picture[i * 4..i * 4 + 3];
            let known = f32::from(u8::from(!hole(i)));
            [f32::from(p[0]), f32::from(p[1]), f32::from(p[2]), 1.].map(|v| v * known)
        })
        .collect();
    let grey = [128.; 3];
    pull_push(&dots, [w, h], grey)
        .into_iter()
        .flat_map(|[b, g, r]| {
            [b, g, r]
                .map(|v| v.round().clamp(0., 255.) as u8)
                .into_iter()
                .chain([255])
        })
        .collect()
}
/// `dots`: colour times weight, and weight. A dot without weight takes the coarser level's.
fn pull_push(dots: &[[f32; 4]], [w, h]: [usize; 2], empty: [f32; 3]) -> Vec<[f32; 3]> {
    let own = |d: &[f32; 4]| [0, 1, 2].map(|i| d[i] / d[3]);
    if dots.iter().all(|d| d[3] > 0.) {
        return dots.iter().map(own).collect();
    }
    if w == 1 && h == 1 {
        return vec![empty];
    }
    let [sw, sh] = [w.div_ceil(2), h.div_ceil(2)];
    let mut small = vec![[0f32; 4]; sw * sh];
    for (i, d) in dots.iter().enumerate() {
        let to = &mut small[(i / w / 2) * sw + (i % w) / 2];
        for (t, v) in to.iter_mut().zip(d) {
            *t += v;
        }
    }
    let coarse = pull_push(&small, [sw, sh], empty);
    dots.iter()
        .enumerate()
        .map(|(i, d)| {
            if d[3] > 0. {
                own(d)
            } else {
                coarse[(i / w / 2) * sw + (i % w) / 2]
            }
        })
        .collect()
}

/// "Clock in the wallpaper".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Clock {
    Off,
    #[default]
    Behind,
    Front,
}
impl Clock {
    pub(super) fn parse(v: Option<&str>) -> Self {
        match v.unwrap_or_default() {
            "off" | "0" => Self::Off,
            "front" => Self::Front,
            _ => Self::Behind,
        }
    }
}

/// `depth_box=<picture version>:x,y,w,h`: the box for this picture only.
pub(crate) fn parse_box(v: Option<&str>, version: u64) -> Option<[f32; 4]> {
    let (of, parts) = v?.split_once(':')?;
    if of.parse() != Ok(version) {
        return None;
    }
    let mut parts = parts.split(',').map(|p| p.parse::<f32>().ok());
    let mut out = [0.; 4];
    for o in &mut out {
        *o = parts.next()??;
        if !(0. ..=1.).contains(o) {
            return None;
        }
    }
    (parts.next().is_none() && out[2] > 0.01 && out[3] > 0.01).then_some(out)
}

/// The words of the clock: the time in the owner's 12 or 24 hours, and the date.
pub(super) fn words(
    hour: u16,
    minute: u16,
    weekday: u16,
    day: u16,
    month: u16,
    h24: bool,
) -> [String; 2] {
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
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
    ];
    let time = if h24 {
        format!("{hour:02}:{minute:02}")
    } else {
        format!("{}:{minute:02}", (hour + 11) % 12 + 1)
    };
    let date = format!(
        "{}, {day} {}",
        DAYS[usize::from(weekday % 7)],
        MONTHS[usize::from(month.clamp(1, 12) - 1)]
    );
    [time, date]
}

/// The clock as a grey picture of the whole screen (255 = ink): the date at 22 DIP above the
/// time at 148 DIP, top middle. Also the rows the time's digits stand in.
pub(super) fn draw_clock(
    [width, height]: [u32; 2],
    scale: f32,
    [time, date]: &[String; 2],
) -> Option<(Vec<u8>, [u32; 2])> {
    use windows::Win32::{Foundation::*, Graphics::Gdi::*};
    let (w, h) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    let px = |dip: f32| (dip * scale).round() as i32;
    let top = px(52.);
    let date_box = [top, top + px(30.)];
    let time_box = [date_box[1] - px(8.), date_box[1] - px(8.) + px(196.)];
    if time_box[1] >= h {
        return None;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // Top row first; only down to under the digits.
            biHeight: -time_box[1],
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: our own memory DC, DIB and font, all freed here; the bits are read after GdiFlush
    // and inside the DIB's size.
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let mut bits = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old = SelectObject(dc, dib.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00ff_ffff));
        for (text, size, weight, [from, to]) in [
            (date, 22., FW_SEMIBOLD, date_box),
            (time, 148., FW_BOLD, time_box),
        ] {
            let font = CreateFontW(
                -px(size),
                0,
                0,
                0,
                weight.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                windows::core::w!("Segoe UI Variable Display"),
            );
            let was = SelectObject(dc, font.into());
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            let mut area = RECT {
                left: 0,
                top: from,
                right: w,
                bottom: to,
            };
            DrawTextW(
                dc,
                &mut wide,
                &mut area,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP | DT_NOPREFIX,
            );
            SelectObject(dc, was);
            let _ = DeleteObject(font.into());
        }
        let _ = GdiFlush();
        let drawn = std::slice::from_raw_parts(bits.cast::<u8>(), (w * time_box[1] * 4) as usize);
        let mut grey = vec![0u8; (width * height) as usize];
        for (to, from) in grey.iter_mut().zip(drawn.as_chunks::<4>().0) {
            *to = from[1];
        }
        SelectObject(dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(dc);
        Some((grey, time_box.map(|v| v as u32)))
    }
}

/// The subject hides more than 40 % of a digit: the clock then goes in front.
pub(super) fn hidden_digit(
    glyphs: &[u8],
    [w, h]: [u32; 2],
    rows: [u32; 2],
    layers: &Layers,
) -> bool {
    let [w, h] = [w as usize, h as usize];
    let [mw, mh] = layers.size.map(|v| v as usize);
    // Ink and hidden ink in each column of the time's rows.
    let mut columns = vec![[0u32; 2]; w];
    for y in rows[0] as usize..(rows[1] as usize).min(h) {
        for (x, column) in columns.iter_mut().enumerate() {
            if glyphs[y * w + x] > 127 {
                column[0] += 1;
                let at = (y * mh / h) * mw + x * mw / w;
                column[1] += u32::from(layers.pairs[at * 2] > 127);
            }
        }
    }
    // Runs of inked columns are the digits.
    let digits: Vec<(usize, u32, u32)> = columns
        .split(|c| c[0] == 0)
        .filter(|run| !run.is_empty())
        .map(|run| {
            let sum = run.iter().fold([0, 0], |a, c| [a[0] + c[0], a[1] + c[1]]);
            (run.len(), sum[0], sum[1])
        })
        .collect();
    // (the colon is no digit)
    let widest = digits.iter().map(|d| d.0).max().unwrap_or(0);
    digits
        .into_iter()
        .any(|(wide, ink, hidden)| wide * 5 >= widest * 2 && hidden * 5 > ink * 2)
}

/// The pointer's pull, -1..1 on each axis, on a critically damped spring (`Preset::Gentle`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Spring {
    pub(super) at: [f32; 2],
    speed: [f32; 2],
}
impl Spring {
    /// One frame of `dt` seconds toward `to`; false once it is there (then draw no more).
    pub(super) fn step(&mut self, to: [f32; 2], dt: f32) -> bool {
        if self.at == to && self.speed == [0.; 2] {
            return false;
        }
        let rate = std::f32::consts::TAU / glass_ui::Preset::Gentle.params().0;
        for i in 0..2 {
            let away = self.at[i] - to[i];
            let push = (self.speed[i] + rate * away) * dt;
            let fade = (-rate * dt).exp();
            self.at[i] = to[i] + (away + push) * fade;
            self.speed[i] = (self.speed[i] - rate * push) * fade;
            // Under 0.05 px of the 10 DIP it may move.
            if (self.at[i] - to[i]).abs() < 0.002 && self.speed[i].abs() < 0.05 {
                (self.at[i], self.speed[i]) = (to[i], 0.);
            }
        }
        true
    }
}

/// Seconds and milliseconds into the minute: how long until the next one.
pub(super) fn to_next_minute(second: u16, ms: u16) -> std::time::Duration {
    std::time::Duration::from_millis(
        60_000u64
            .saturating_sub(u64::from(second) * 1000 + u64::from(ms))
            .max(50),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(w: usize, h: usize, paint: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let [r, g, b] = paint(i % w, i / w);
                [b, g, r, 255]
            })
            .collect()
    }
    fn ball(x: usize, y: usize) -> bool {
        x.abs_diff(240).pow(2) + y.abs_diff(170).pow(2) <= 80 * 80
    }

    #[test]
    fn the_layers_of_a_ball_on_sky_leave_no_ball_behind() {
        let red = [210, 30, 30];
        let shot = picture(480, 300, |x, y| {
            if ball(x, y) {
                red
            } else {
                [120, 170 + (y / 20) as u8, 230]
            }
        });
        // (Without a model's depth, whatever this PC has installed: the ramp is what is tested.)
        let made = layers_from(&shot, [480, 300], None, None);
        assert!(made.subject);
        let at = 170 * 480 + 240;
        assert_eq!((made.pairs[at * 2], made.pairs[at * 2 + 1]), (255, 255));
        assert!(made.pairs[(20 * 480 + 20) * 2 + 1] < made.pairs[(280 * 480 + 20) * 2 + 1]);
        // Every filled pixel is there, and none has the subject's colour.
        for (i, p) in made.fill.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(p[3], 255);
            assert!(p[2] < 160, "{} {}: {p:?}", i % 480, i / 480);
        }
        let plain = picture(480, 300, |_, _| [90, 90, 90]);
        let made = layers(&plain, [480, 300], None);
        assert!(!made.subject);
        assert!(
            made.pairs.iter().step_by(2).all(|m| *m == 0),
            "no subject, no layer"
        );
    }

    #[test]
    fn a_real_depth_picture_splits_near_from_far() {
        let depth: Vec<u8> = (0..100).map(|i| if i < 25 { 220 } else { 40 }).collect();
        let mask = nearest(&depth).expect("two halves");
        assert!(mask[0] == 255 && mask[99] == 0);
        assert!(nearest(&[77; 100]).is_none(), "all the same");
    }

    #[test]
    fn the_box_belongs_to_one_picture() {
        assert_eq!(
            parse_box(Some("7:0.1,0.2,0.3,0.4"), 7),
            Some([0.1, 0.2, 0.3, 0.4])
        );
        for bad in [
            "8:0.1,0.2,0.3,0.4",
            "7:0.1,0.2,0.3",
            "7:0.1,0.2,0.3,2",
            "7:a,b,c,d",
            "",
        ] {
            assert_eq!(parse_box(Some(bad), 7), None, "{bad}");
        }
    }

    #[test]
    fn the_clock_reads_and_moves_in_front_of_a_hidden_digit() {
        assert_eq!(
            words(0, 5, 0, 27, 12, false),
            ["12:05", "Sunday, 27 December"].map(String::from)
        );
        assert_eq!(
            words(13, 5, 1, 1, 1, true),
            ["13:05", "Monday, 1 January"].map(String::from)
        );
        let size = [1440, 900];
        let (glyphs, rows) = draw_clock(size, 1., &words(10, 48, 0, 27, 12, true)).expect("clock");
        assert!(glyphs.iter().filter(|g| **g > 127).count() > 4000);
        let mut under = Layers {
            size: [480, 300],
            pairs: vec![0; 480 * 300 * 2],
            fill: vec![],
            subject: false,
        };
        assert!(!hidden_digit(&glyphs, size, rows, &under));
        // The subject over the left third of the screen swallows the first digit.
        for y in 0..300 {
            for x in 0..200 {
                under.pairs[(y * 480 + x) * 2] = 255;
            }
        }
        assert!(hidden_digit(&glyphs, size, rows, &under));
    }

    #[test]
    fn the_spring_comes_to_rest_without_a_jump() {
        let mut s = Spring::default();
        assert!(!s.step([0.; 2], 1. / 60.), "nothing to do at rest");
        let mut frames = 0;
        while s.step([1., -1.], 1. / 60.) {
            frames += 1;
            assert!(frames < 200);
            if frames == 10 {
                break;
            }
        }
        // A new target goes on from where it is, with its speed.
        let before = s.at;
        s.step([-1., 0.], 1. / 60.);
        assert!(
            (s.at[0] - before[0]).abs() < 0.15,
            "{:?} {:?}",
            before,
            s.at
        );
        while s.step([-1., 0.], 1. / 60.) {}
        assert_eq!(s.at, [-1., 0.]);
        assert_eq!(
            to_next_minute(12, 500),
            std::time::Duration::from_millis(47_500)
        );
    }
}
