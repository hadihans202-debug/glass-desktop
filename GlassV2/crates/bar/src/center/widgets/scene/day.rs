//! Pulling the Weather widget sideways slides through the coming hours: the sun sinks along its
//! arc, the moon rises, the light, the weather and the temperature follow the finger; let go and
//! it all glides back to now.
//!
//! The picture of now is swapped for the same picture cut into layers, which then only move and
//! fade: nothing is painted while the finger moves. They are made on a worker when the pull
//! starts and thrown away when it is over.
use super::*;
use std::sync::mpsc;

const NIGHT: usize = 260;
const NOON: usize = 261;
const LOW: usize = 262;
const STARS: usize = 263;
const FAR: usize = 264;
const SUN: usize = 265;
const MOON: usize = 266;
const NEAR: usize = 267;
const BANK: usize = 268;
const PEAKS: [usize; 3] = [269, 270, 271];
const LAND: [usize; 3] = [272, 273, 274];
const GLOW: [usize; 2] = [275, 276];
const SHEET: usize = 277;
const DRIZZLE: usize = 278;
const ICON: usize = 279;
/// ..=283
const DROPS: usize = 280;

/// The hours one pull can show.
const DAY: f32 = 24.;
/// How far each depth moves over a whole day, in tile widths: far things less than near ones.
const STARS_BY: f32 = 0.012;
const PEAKS_BY: f32 = 0.022;
const LAND_BY: f32 = 0.055;
const FAR_BY: f32 = 0.07;
const NEAR_BY: f32 = 0.17;
/// A little more land than fits lies hidden at the left for that.
const SPARE: f32 = 0.06;

/// How far the hand goes for one hour (DIP).
const HOUR: f32 = 11.;

/// What `draw` shows instead of now.
#[derive(Default)]
pub(in crate::center) struct Shown {
    /// The hour under the finger (its start, degrees, weather code); None: still now.
    pub(super) hour: Option<(i64, i32, i32)>,
    /// None: they are not made yet, or the card is plain.
    pub(super) layers: Option<Parts>,
}
/// "15:00", or "Sat 03:00" on another day.
pub(super) fn hour_name(f: &Forecast, now: i64, time: i64) -> String {
    let local = |t: i64| t + f.offset_at(t);
    let (day, hour) = (
        local(time).div_euclid(86400),
        local(time).rem_euclid(86400) / 3600,
    );
    if day == local(now).div_euclid(86400) {
        format!("{hour:02}:00")
    } else {
        format!("{} {hour:02}:00", weekday(day))
    }
}
/// The forecast's hour `at` lies in.
fn hour_at(f: &Forecast, at: i64) -> Option<(i64, i32, i32)> {
    let hour = f.hours.iter().rev().find(|h| h.0 <= at)?;
    (at < hour.0 + 3600).then_some(*hour)
}
/// How many hours ahead of `now` the forecast goes, a day at most.
fn reach(f: &Forecast, now: i64) -> f32 {
    let last = f.hours.last().map_or(now, |h| h.0);
    ((last - now) as f32 / 3600.).clamp(0., DAY)
}
/// Where a spring let go at 1 is after `t` seconds, at rest on 0.
fn spring(t: f32, period: f32) -> f32 {
    // (The engine's own springs are critically damped here too: `Preset::Gentle`.)
    let x = std::f32::consts::TAU / period * t;
    (1. + x) * (-x).exp()
}
/// The spring is home (a thousandth left) after this many periods.
const HOME: f32 = 1.5;

/// The forecast one pull shows, as it was when it began.
struct World {
    f: Forecast,
    now: i64,
    /// The weather now, which can differ from its hour's forecast.
    code: i32,
    size: [f32; 2],
}
/// A layer's shift from its place (DIP) and how much of it shows.
type Pose = (usize, [f32; 2], f32);
impl World {
    fn code_at(&self, at: i64) -> i32 {
        let hour = hour_at(&self.f, at);
        match hour {
            Some(h) if self.now < h.0 || self.now >= h.0 + 3600 => h.2,
            _ => self.code,
        }
    }
    fn covered(&self, code: i32) -> f32 {
        if code == self.code {
            return f32::from(coverage(&self.f, code)) / 100.;
        }
        match code {
            0 => 0.,
            1 => 0.2,
            2 => 0.45,
            _ => 0.9,
        }
    }
    /// A value of the weather `at`: each hour's own, handed over to the next in its last third.
    fn blend(&self, at: i64, value: impl Fn(i32) -> f32) -> f32 {
        let local = (at + self.f.offset_at(at)).rem_euclid(3600);
        let start = at - local;
        // (This hour has already begun: what is seen now must not change by itself.)
        let from = if self.now >= start {
            (self.now - start).max(2400) as f32
        } else {
            2400.
        };
        let t = ease((local as f32 - from) / (3600. - from).max(60.));
        let next = hour_at(&self.f, start + 3600).map_or(self.code_at(at), |h| h.2);
        value(self.code_at(at)) * (1. - t) + value(next) * t
    }
    /// Every layer `t` hours from now.
    fn pose(&self, t: f32) -> Vec<Pose> {
        let at = self.now + (t * 3600.).round() as i64;
        let (base, s) = (Sky::at(&self.f, self.now), Sky::at(&self.f, at));
        let [w, h] = self.size;
        let by = |part: f32| part * w * t / DAY;
        let moved = |a: [f32; 2], b: [f32; 2]| [(b[0] - a[0]) * w, (b[1] - a[1]) * h];
        let cloudy = self.blend(at, |c| f32::from(c >= 2));
        let wet = self.blend(at, |c| f32::from(precip(c) > 0));
        let land = by(LAND_BY) - SPARE * w;
        let peaks = by(PEAKS_BY) - SPARE * w;
        let mut all = vec![
            (NOON, [0., 0.], s.light),
            (LOW, [0., 0.], s.warmth),
            (STARS, [by(STARS_BY), 0.], 1. - s.light),
            (FAR, [by(FAR_BY), 0.], cloudy),
            (SUN, moved(base.sun, s.sun), 1.),
            (MOON, moved(base.moon, s.moon), 1.),
            (NEAR, [by(NEAR_BY), 0.], cloudy),
            (BANK, [0., 0.], self.blend(at, |c| self.covered(c))),
            (ICON, [0., 0.], cloudy),
        ];
        for (keys, x) in [(PEAKS, peaks), (LAND, land)] {
            for (key, part) in keys.into_iter().zip([1., s.light, s.warmth]) {
                all.push((key, [x, 0.], part));
            }
        }
        // Each shines only while it is the one in the sky, as in the still picture.
        for (i, (from, to)) in [(base.sun, s.sun), (base.moon, s.moon)]
            .into_iter()
            .enumerate()
        {
            let up = s.night == (i == 1);
            let x = to[0] * w - glow_place(from[0], w as u32) as f32 - w / 7.;
            all.push((GLOW[i], [x, 0.], if up { shines(to[1]) } else { 0. }));
        }
        all.extend([SHEET, DRIZZLE].map(|key| (key, [0., 0.], wet)));
        all.extend((0..4).map(|i| (DROPS + i, [0., 0.], wet)));
        all
    }
}
/// The left edge the shine's layer is laid out at, for a sun or moon at `x` across.
fn glow_place(x: f32, w: u32) -> u32 {
    ((x * w as f32) as u32)
        .saturating_sub(w / 7)
        .min(w - w * 2 / 7)
}
/// What the layers are painted from.
struct Plan {
    sky: Sky,
    size: [u32; 2],
    code: i32,
    /// The rain (1) or snow (2) of now, or the first to come.
    wet: u8,
}
type Part = (u32, u32, Node);
type Work = Box<dyn FnOnce() -> Result<Part> + Send>;
/// Cuts the scene into its layers, back to front.
fn layers(plan: &Plan) -> Result<Parts> {
    let &Plan {
        sky,
        size: [w, h],
        code,
        wet,
    } = plan;
    let snow = precip(code) == 2;
    let side = (h * 28 / 100).min(w / 3);
    // Land is painted a little wider than the tile and squeezed into it; `place` stretches it.
    let across = |u: f32| u * (1. + SPARE) - SPARE;
    let pixels = (w as f32 * 2. * (1. + SPARE)) as u32;
    let peaks = move |i: usize| {
        let tall = h * 62 / 100;
        let share = tall as f32 / h as f32;
        texture(w, tall, pixels, tall * 2, |x, y| {
            let v = y * share;
            far(across(x), v, snow).map_or(0, |g| painted(g, v, i))
        })
    };
    let land = move |i: usize| {
        texture(w, h, pixels, h * 2, |x, y| {
            near(across(x), y, snow).map_or(0, |g| painted(g, y, i))
        })
    };
    let globe_at = |pos: [f32; 2]| {
        (
            (w as f32 * pos[0]) as u32 - side / 2,
            ((h as f32 * pos[1]) as u32).saturating_sub(side / 2),
        )
    };
    let glow = move |i: usize| {
        let centre = [sky.sun, sky.moon][i][0];
        let left = glow_place(centre, w);
        let (wide, top) = (w * 2 / 7, h * 61 / 100);
        let node = texture(wide, h - top, wide * 2, (h - top) * 2, |x, y| {
            // Its own streaks: they travel with it.
            let u = centre + (x - 0.5) * 2. / 7.;
            let v = top as f32 / h as f32 + y * (1. - top as f32 / h as f32);
            if v < 0.61 {
                return 0;
            }
            opacity(sunk(SHINE[i], v), shine(u, v, centre))
        })?;
        Ok((left, top, node.keyed(GLOW[i])))
    };
    let mut work: Vec<Work> = vec![
        Box::new(move || Ok((0, 0, air(w, h, |c| c[0])?.keyed(NIGHT)))),
        Box::new(move || Ok((0, 0, air(w, h, |c| c[1])?.keyed(NOON)))),
        Box::new(move || Ok((0, 0, air(w, h, |c| c[2])?.keyed(LOW)))),
        Box::new(move || Ok((0, 0, stars(w, h, 1.)?.keyed(STARS)))),
    ];
    let (small, large) = (w / 6, w / 4);
    let (x, y) = beside(sky, [w, h], small, 0.9, 0.5);
    work.push(Box::new(move || Ok((x, y, cloud(small, 0.5)?.keyed(FAR)))));
    for (moon, pos) in [(false, sky.sun), (true, sky.moon)] {
        let (x, y) = globe_at(pos);
        let key = if moon { MOON } else { SUN };
        work.push(Box::new(move || Ok((x, y, globe(side, moon)?.keyed(key)))));
    }
    let (x, y) = beside(sky, [w, h], large, 0.6, 0.05);
    work.push(Box::new(move || Ok((x, y, cloud(large, 1.)?.keyed(NEAR)))));
    work.push(Box::new(move || {
        Ok((0, 0, cloud_bank(w, h, 1.)?.keyed(BANK)))
    }));
    if wet > 0 && h > 180 {
        work.push(Box::new(move || {
            Ok((0, 0, far_rain(w, h, wet == 2)?.keyed(DRIZZLE)))
        }));
    }
    for (i, key) in PEAKS.into_iter().enumerate() {
        work.push(Box::new(move || Ok((0, 0, peaks(i)?.keyed(key)))));
    }
    for (i, key) in LAND.into_iter().enumerate() {
        work.push(Box::new(move || Ok((0, 0, land(i)?.keyed(key)))));
    }
    work.push(Box::new(move || glow(0)));
    work.push(Box::new(move || glow(1)));
    // A few cores for a moment: the pull waits for the slowest layer only.
    let made: Vec<_> = std::thread::scope(|scope| {
        let hands: Vec<_> = work.into_iter().map(|w| scope.spawn(|| w().ok())).collect();
        hands.into_iter().map(|h| h.join()).collect()
    });
    let mut parts = Parts::new();
    for part in made {
        parts.push(part.ok().flatten().ok_or("weather layer")?);
    }
    if wet > 0 {
        parts.push((0, 0, rain_sheet(w, h, wet)?.keyed(SHEET)));
    }
    let cw = (w / 4).min(86);
    parts.push((w - cw - 19, 13, cloud(cw, 1.)?.keyed(ICON)));
    if wet > 0 {
        drops(&mut parts, w, cw, wet, DROPS)?;
    }
    parts.push((0, 0, shade(w, h)?.keyed(SHADE)));
    Ok(parts)
}
/// Layer `i` of a piece of ground: by night, by day over it, the low sun's paint over both.
fn painted(g: Ground, v: f32, i: usize) -> u32 {
    match i {
        0 => sunk(g.night, v),
        1 => sunk(g.day, v),
        _ if g.warm > 0. => opacity(sunk(g.low, v), g.warm),
        _ => 0,
    }
}
/// The layers that move; the others only fade.
fn moves(id: usize) -> bool {
    PEAKS.contains(&id) || LAND.contains(&id) || GLOW.contains(&id) || (STARS..=NEAR).contains(&id)
}
/// A slide the compositor runs by itself.
#[derive(Clone, Copy, Debug)]
struct Glide {
    from: f32,
    to: f32,
    since: Instant,
    period: f32,
}
impl Glide {
    /// The hour it is at; None once it has landed.
    fn at(&self, now: Instant) -> Option<f32> {
        let t = now.duration_since(self.since).as_secs_f32();
        (t < self.period * HOME).then(|| self.to + (self.from - self.to) * spring(t, self.period))
    }
}
/// One pull of the Weather widget, until it is back at now.
pub(in super::super) struct Pull {
    pub(in super::super) index: usize,
    /// The finger is still on it.
    pub(in super::super) held: bool,
    /// The hour it was at when the finger took it, and the one it goes to.
    base: f32,
    to: f32,
    world: World,
    /// No travel (Reduce motion): it steps by the hour and fades.
    steps: bool,
    motion: Motion,
    coming: Option<mpsc::Receiver<Option<Parts>>>,
    up: bool,
    glide: Option<Glide>,
    /// Let go without travel: when the fade back to now has ended.
    out: Option<Instant>,
    /// The start of the hour the words show.
    said: Option<i64>,
    placed: Option<f32>,
}
impl Pull {
    /// None: there are no hours ahead to show.
    pub(in super::super) fn new(
        index: usize,
        d: &Data,
        size: [u32; 2],
        motion: Motion,
        wake: impl FnOnce() + Send + 'static,
    ) -> Option<Self> {
        let (f, now, code) = conditions(d);
        // (The still picture goes by the minute too: nothing may jump when this takes over.)
        let now = now - now.rem_euclid(60);
        let world = World {
            f: f.into_owned(),
            now,
            code,
            size: size.map(|v| v as f32),
        };
        let reach = reach(&world.f, now);
        if reach <= 0. {
            return None;
        }
        let coming = glass_sys::tint::colourful().then(|| {
            let ahead = world.f.hours.iter();
            let ahead = ahead.filter(|h| h.0 > now && h.0 <= now + (reach * 3600.) as i64);
            let wet = std::iter::once(code)
                .chain(ahead.map(|h| h.2))
                .map(precip)
                .find(|&p| p > 0);
            let plan = Plan {
                sky: Sky::at(&world.f, now),
                size,
                code,
                wet: wet.unwrap_or(0),
            };
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(layers(&plan).ok());
                wake();
            });
            rx
        });
        Some(Self {
            index,
            held: true,
            base: 0.,
            to: 0.,
            world,
            steps: motion.fade || motion.instant,
            motion,
            coming,
            up: false,
            glide: None,
            out: None,
            said: None,
            placed: None,
        })
    }
    /// The finger is `dx` DIP from where it went down (`first`: it has just taken hold).
    pub(in super::super) fn drag(&mut self, dx: f32, first: bool) {
        if first {
            self.base = self.position(Instant::now());
            self.held = true;
            self.glide = None;
            self.out = None;
            self.placed = None;
        }
        let to = (self.base + dx / HOUR).clamp(0., reach(&self.world.f, self.world.now));
        let to = if self.steps { self.hour_start(to) } else { to };
        // Still catching up: it goes on with the hand while the rest of the gap closes.
        if let Some(g) = &mut self.glide {
            g.from += to - self.to;
            g.to = to;
            self.placed = None;
        }
        self.to = to;
    }
    pub(in super::super) fn free(&mut self) {
        let t = self.position(Instant::now());
        self.held = false;
        self.to = 0.;
        self.glide = None;
        if !self.steps {
            self.go(t, Preset::Gentle);
        } else if !self.motion.instant {
            // The still picture waits for the fade, or night would flip to day in one step.
            self.out = Some(Instant::now() + Duration::from_millis(FADE as u64 + 30));
        }
    }
    fn go(&mut self, from: f32, preset: Preset) {
        self.placed = None;
        self.glide = ((from - self.to).abs() > 0.01).then(|| Glide {
            from,
            to: self.to,
            since: Instant::now(),
            period: preset.params().0 / self.motion.speed,
        });
    }
    fn position(&self, now: Instant) -> f32 {
        self.glide.and_then(|g| g.at(now)).unwrap_or(self.to)
    }
    /// Reduce motion: the whole hour `t` lies in, 0 in this one.
    fn hour_start(&self, t: f32) -> f32 {
        self.hour(t)
            .map_or(0., |h| (h.0 - self.world.now) as f32 / 3600.)
    }
    /// The coming hour at `t`; None: this one.
    fn hour(&self, t: f32) -> Option<(i64, i32, i32)> {
        let at = self.world.now + (t * 3600.).round() as i64;
        hour_at(&self.world.f, at).filter(|h| h.0 > self.world.now)
    }
    /// How long until the words and the light need a look: only while it slides by itself.
    pub(in super::super) fn wait(&self) -> Option<Duration> {
        if !self.up {
            None
        } else if self.glide.is_some() {
            Some(LOOK)
        } else {
            self.out
                .map(|t| t.saturating_duration_since(Instant::now()))
        }
    }
    /// Brings the widget to where the pull is. False: it is over, the still picture can return.
    pub(in super::super) fn show(
        &mut self,
        ui: &Ui,
        host: &mut Host,
        d: &mut Data,
        t: Tile,
        hovered: bool,
    ) -> Result<bool> {
        let layers = match self.coming.as_ref().map(mpsc::Receiver::try_recv) {
            // Let go before the layers were there: nothing was changed.
            Some(Err(mpsc::TryRecvError::Empty)) => return Ok(self.held),
            Some(made) => made.ok().flatten(),
            None => None,
        };
        self.coming = None;
        let now = Instant::now();
        if !self.up {
            if !self.held {
                return Ok(false);
            }
            self.up = true;
            d.day = Some(Shown { hour: None, layers });
            let made = tile(ui, t, d, &cue::Agenda::default(), false, true);
            d.day = None;
            host.set_tree(made?)?;
            host.seed(4, 1., if hovered { 1. } else { 0. })?;
            for id in PEAKS.into_iter().chain(LAND) {
                if let Ok(layer) = host.layer(id) {
                    let mut wide = layer.Scale()?;
                    wide.X = 1. + SPARE;
                    layer.SetScale(wide)?;
                }
            }
            self.place(host, 0., 0)?;
            if !self.steps {
                self.go(0., Preset::Snappy);
            }
        }
        if let Some(g) = self.glide {
            match g.at(now) {
                Some(t) => {
                    if self.placed.is_none() {
                        self.send(host, g, now)?;
                    }
                    self.placed = Some(t);
                    // The light follows in short fades: each reaches the next look's.
                    let soon = g.at(now + LOOK).unwrap_or(g.to);
                    for (id, _, part) in self.world.pose(soon) {
                        if host.layer(id).is_ok() {
                            host.widget_fade(id, part, LOOK.as_millis() as i64)?;
                        }
                    }
                }
                None => {
                    self.glide = None;
                    self.placed = None;
                }
            }
        }
        if self.glide.is_none() && self.placed != Some(self.to) {
            let fade = self.steps && !self.motion.instant && self.placed.is_some();
            self.place(host, self.to, if fade { FADE } else { 0 })?;
            self.placed = Some(self.to);
        }
        let hour = self.hour(self.position(now));
        if self.said != hour.map(|h| h.0) {
            self.said = hour.map(|h| h.0);
            self.say(ui, host, d, t, hour)?;
        }
        Ok(self.held || self.glide.is_some() || self.out.is_some_and(|t| now < t))
    }
    /// Puts every layer where `t` hours from now has it; `ms`: how long the light takes.
    fn place(&self, host: &Host, t: f32, ms: i64) -> Result<()> {
        let still = self.steps.then(|| self.world.pose(0.));
        for (i, (id, mut shift, part)) in self.world.pose(t).into_iter().enumerate() {
            if host.layer(id).is_err() {
                continue;
            }
            host.widget_fade(id, part, ms)?;
            if !moves(id) {
                continue;
            }
            // Without travel only the sun, the moon and their shine change place, at once.
            if let Some(still) = &still
                && !matches!(id, SUN | MOON)
                && !GLOW.contains(&id)
            {
                shift = still[i].1;
            }
            let there = glass_ui::Curve::Linear;
            host.widget_path(id, &[(0., shift, there), (0.001, shift, there)])?;
        }
        Ok(())
    }
    /// Hands a whole slide to the compositor, along the sun's own arc.
    fn send(&self, host: &Host, g: Glide, now: Instant) -> Result<()> {
        let gone = now.duration_since(g.since).as_secs_f32();
        let end = (g.period * HOME - gone).max(0.001);
        let poses: Vec<_> = (0..=KEYS)
            .map(|i| {
                let at = end * i as f32 / KEYS as f32;
                let t = if i == KEYS {
                    g.to
                } else {
                    g.to + (g.from - g.to) * spring(gone + at, g.period)
                };
                (at, self.world.pose(t))
            })
            .collect();
        for (i, &(id, ..)) in poses[0].1.iter().enumerate() {
            if !moves(id) || host.layer(id).is_err() {
                continue;
            }
            let keys: Vec<_> = poses
                .iter()
                .map(|(at, pose)| (*at, pose[i].1, glass_ui::Curve::Linear))
                .collect();
            host.widget_path(id, &keys)?;
        }
        Ok(())
    }
    fn say(
        &self,
        ui: &Ui,
        host: &mut Host,
        d: &mut Data,
        t: Tile,
        hour: Option<(i64, i32, i32)>,
    ) -> Result<()> {
        let mut parts = Parts::new();
        let rows = d.snapshot.weather[d.city].clone();
        let size = t.extent().map(|v| v as u32);
        d.day = Some(Shown { hour, layers: None });
        let was = worn();
        wear(Tone::Dark);
        let made = words(
            ui,
            &mut parts,
            d,
            &rows,
            (&self.world.f, self.world.now),
            size,
        );
        wear(was);
        d.day = None;
        made?;
        for (id, (_, _, node)) in (11..).zip(parts) {
            host.replace(id, node)?;
        }
        Ok(())
    }
}
/// How often the words and the light are looked at while it slides by itself.
const LOOK: Duration = Duration::from_millis(33);
/// Reduce motion: one hour's light into the next.
const FADE: i64 = 150;
/// Points of a slide's path.
const KEYS: usize = 24;

#[cfg(test)]
mod tests {
    use super::*;
    const LIVE: Motion = Motion {
        preset: Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    const H: i64 = 3600;
    /// Two days (sun 06:00 to 18:00, then 07:00 to 17:00) two hours east of Greenwich.
    fn world(now: i64) -> World {
        let zone = 2 * H;
        World {
            f: Forecast {
                hours: (0..48)
                    .map(|i| (i * H - zone, i as i32, if i < 14 { 61 } else { 0 }))
                    .collect(),
                days: vec![
                    (6 * H - zone, 18 * H - zone),
                    (31 * H - zone, 41 * H - zone),
                ],
                offset: zone,
                ..Forecast::default()
            },
            now: now - zone,
            code: 61,
            size: [300., 180.],
        }
    }
    fn of(pose: &[Pose], id: usize) -> Pose {
        *pose.iter().find(|p| p.0 == id).expect("layer")
    }
    #[test]
    fn the_hours_come_from_the_forecast_and_go_past_midnight() {
        let w = world(10 * H + 1440);
        let at = |t: f32| hour_at(&w.f, w.now + (t * 3600.) as i64);
        assert_eq!(at(0.).map(|h| h.1), Some(10));
        assert_eq!(at(0.7).map(|h| h.1), Some(11));
        assert_eq!(at(13.7).map(|h| h.1), Some(24));
        assert_eq!(hour_at(&w.f, w.f.hours[0].0 - 1), None);
        assert_eq!(hour_at(&w.f, w.f.hours[47].0 + H), None);
        let name = |i: usize| hour_name(&w.f, w.now, w.f.hours[i].0);
        assert_eq!([name(11), name(23)], ["11:00", "23:00"]);
        // (Day 0 of the epoch was a Thursday.)
        assert_eq!([name(24), name(27)], ["Fri 00:00", "Fri 03:00"]);
        assert_eq!(reach(&w.f, w.now), DAY);
        assert_eq!(reach(&w.f, w.f.hours[45].0), 2.);
        assert_eq!(reach(&Forecast::default(), 0), 0.);
    }
    #[test]
    fn the_sun_sets_the_moon_rises_and_the_next_day_dawns_by_the_data() {
        let w = world(12 * H);
        let part = |t: f32, id| of(&w.pose(t), id).2;
        assert_eq!(part(0., NOON), 1.);
        assert!(part(0., STARS) < 0.01);
        // 18:00 is sunset: warm, half light, the sun low at the right.
        assert!(part(6., LOW) > 0.9);
        let sun = |t: f32| of(&w.pose(t), SUN).1;
        assert!(sun(5.9)[0] > sun(3.)[0] && sun(5.9)[1] > sun(3.)[1] + 20.);
        // Midnight and after: dark, and the moon crosses.
        assert!(part(12., NOON) < 0.01 && part(12., STARS) > 0.99);
        let moon = |t: f32| of(&w.pose(t), MOON).1;
        assert!(moon(14.)[0] > moon(8.)[0] + 60.);
        assert!(moon(12.)[1] < moon(6.1)[1] - 20.);
        // Tomorrow's own sunrise is 07:00, an hour later than today's.
        assert!(part(19., LOW) > 0.9 && part(18., NOON) < part(6., NOON));
        assert!(part(21., NOON) > 0.99);
        // Only the one in the sky shines on the lake.
        assert_eq!(part(9., GLOW[0]), 0.);
        assert_eq!(part(3., GLOW[1]), 0.);
        assert!(part(6.5, GLOW[1]) > 0.);
    }
    #[test]
    fn far_layers_move_less_than_near_ones_and_nothing_jumps() {
        let w = world(12 * H + 1200);
        let go = |id| of(&w.pose(20.), id).1[0] - of(&w.pose(0.), id).1[0];
        let steps = [STARS, PEAKS[0], LAND[0], FAR, NEAR].map(go);
        assert!(steps.windows(2).all(|p| p[0] + 1. < p[1]), "{steps:?}");
        // The land painted beyond the left edge is never used up.
        assert!(of(&w.pose(DAY), LAND[0]).1[0] <= 0.);
        // The rain ends (14:00) little by little.
        assert_eq!(of(&w.pose(0.), SHEET).2, 1.);
        assert_eq!(of(&w.pose(3.), SHEET).2, 0.);
        let mut before = w.pose(0.);
        for i in 1..=24 * 60 {
            let next = w.pose(i as f32 / 60.);
            for (a, b) in before.iter().zip(&next) {
                assert!((a.2 - b.2).abs() < 0.11, "{} at {i} min", a.0);
            }
            before = next;
        }
    }
    #[test]
    fn a_let_go_spring_starts_where_it_is_and_lands() {
        let since = Instant::now();
        let g = Glide {
            from: 9.,
            to: 0.,
            since,
            period: 0.5,
        };
        assert_eq!(g.at(since), Some(9.));
        let mut last = 9.;
        for ms in (10..740).step_by(10) {
            let t = g.at(since + Duration::from_millis(ms)).expect("moving");
            assert!(t < last && t >= 0.);
            last = t;
        }
        assert!(last < 0.02, "{last}");
        assert_eq!(g.at(since + Duration::from_millis(760)), None);
    }

    /// One hidden Weather widget of a board that is on no desktop.
    struct Bench<'a> {
        b: Board<'a>,
        ui: &'a Ui,
        eye: glass_ui::diagnostics::Observer,
        last: Vec<u8>,
        size: (u32, u32),
    }
    impl<'a> Bench<'a> {
        fn new(ui: &'a Ui, motion: Motion) -> Result<Self> {
            let mut b = Board::new(false, &Options::default())?;
            b.tiles.truncate(1);
            (b.tiles[0].kind, b.tiles[0].size) = (1, 1);
            b.data = Data::fixture();
            b.sky_motion = Some(motion);
            b.dirty = false;
            let n = Self::still(&b, ui)?;
            b.hosts.push(Surface {
                host: ui.host(Kind::Bar, &n, 100, false)?,
                input: Input::default(),
                keys: vec![1],
            });
            b.hosts[0].host.seed(4, 1., 0.)?;
            let eye = glass_ui::diagnostics::Observer::proof(&b.hosts[0].host)?;
            let mut me = Self {
                b,
                ui,
                eye,
                last: vec![],
                size: (0, 0),
            };
            me.rest()?;
            me.run(300)?;
            Ok(me)
        }
        fn still(b: &Board, ui: &Ui) -> Result<Node> {
            let a = cue::Agenda::default();
            tile(ui, b.tiles[0], &b.data, &a, false, true)
        }
        fn rest(&mut self) -> Result<()> {
            let quiet = Motion { fade: true, ..LIVE };
            animate(&self.b.hosts[0].host, &self.b.data, quiet, None, &mut None)
        }
        /// What the center's loop does for this widget, for `ms`.
        fn run(&mut self, ms: u64) -> Result<()> {
            let end = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < end {
                self.b.slide(self.ui)?;
                if self.b.pulled.take().is_some() {
                    let n = Self::still(&self.b, self.ui)?;
                    self.b.hosts[0].host.set_tree(n)?;
                    self.b.hosts[0].host.seed(4, 1., 0.)?;
                    self.rest()?;
                }
                Input::pump(&mut [])?;
                Input::wait(&self.b.hosts[0].host, Duration::from_millis(8))?;
                self.eye.inspect_fixture(None, |w, h, px| {
                    self.size = (w, h);
                    self.last = px.to_vec();
                })?;
            }
            Ok(())
        }
        fn drag(&mut self, x: i32, y: i32) {
            let a = cue::Agenda::default();
            self.b.event(0, Event::Drag(1, x, y), &a);
        }
        fn ready(&mut self) -> Result<()> {
            let start = Instant::now();
            while !self.b.pull.as_ref().is_some_and(|p| p.up) {
                self.run(20)?;
                assert!(start.elapsed() < Duration::from_secs(60), "no layers");
            }
            Ok(())
        }
        fn picture(&self, name: &str) -> Result<()> {
            if let Some(dir) = std::env::var_os("GLASS_PICTURES") {
                let path = Path::new(&dir).join(format!("{name}.png"));
                glass_ui::diagnostics::png(&path, self.size.0, self.size.1, self.last.clone())?;
            }
            Ok(())
        }
    }
    fn differ(a: &[u8], b: &[u8]) -> f32 {
        assert!(!a.is_empty() && a.len() == b.len());
        a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 9).count() as f32 / a.len() as f32
    }
    /// Hidden window: the still picture, the layers taking over, a pull into the night and the
    /// way back, with the still picture again and nothing left running.
    #[test]
    fn a_pull_slides_into_the_night_and_back_to_the_same_picture() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut w = Bench::new(&ui, LIVE)?;
        let scale = w.b.hosts[0].host.scale();
        let hours = |h: f32| (h * HOUR * scale) as i32;
        let now = w.last.clone();
        w.picture("day-now")?;
        // Up or down is the old move; so is anything while the widgets are edited.
        assert!(!w.b.pull_to(0, [10, 30]));
        w.b.edit = true;
        assert!(!w.b.pull_to(0, [30, 0]));
        w.b.edit = false;
        assert!(w.b.pull.is_none());
        w.drag(1, 0);
        w.ready()?;
        w.run(500)?;
        w.picture("day-layers")?;
        let took = differ(&now, &w.last);
        assert!(took < 0.03, "the layers are the same picture: {took}");
        for h in 0..=26 {
            w.drag(hours(h as f32 * 0.5), 2);
            w.run(16)?;
            if h % 4 == 2 {
                w.run(300)?;
                w.picture(&format!("day-{:02}", h / 2))?;
            }
        }
        w.run(400)?;
        let night = w.last.clone();
        assert!(differ(&now, &night) > 0.3);
        let pull = w.b.pull.as_ref().ok_or("pull")?;
        assert!(pull.said.is_some() && w.b.data.day.is_none());
        // Held still: nothing runs.
        assert!(pull.glide.is_none() && pull.wait().is_none());
        w.run(200)?;
        assert_eq!(differ(&night, &w.last), 0.);
        let a = cue::Agenda::default();
        w.b.event(0, Event::Release(1), &a);
        w.run(130)?;
        w.picture("day-back")?;
        assert!(differ(&night, &w.last) > 0.05 && differ(&now, &w.last) > 0.05);
        // Caught on its way: it stays under the finger, then goes home.
        w.drag(hours(1.), 0);
        w.run(100)?;
        let caught = w.b.pull.as_ref().ok_or("caught")?.to;
        assert!(caught > 1. && caught < 14., "{caught}");
        w.b.event(0, Event::Cancel, &a);
        w.run(1300)?;
        assert!(w.b.pull.is_none());
        assert!(w.b.hosts[0].host.layer(NIGHT).is_err(), "layers are gone");
        let home = differ(&now, &w.last);
        assert!(home < 0.002, "back at now: {home}");
        Ok(())
    }
    #[test]
    fn reduce_motion_steps_by_the_hour_and_moves_no_land() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut w = Bench::new(&ui, Motion { fade: true, ..LIVE })?;
        let scale = w.b.hosts[0].host.scale();
        w.drag(1, 0);
        w.ready()?;
        let place =
            |w: &Bench| -> Result<f32> { Ok(w.b.hosts[0].host.layer(LAND[0])?.Offset()?.X) };
        w.run(100)?;
        let land = place(&w)?;
        w.drag((9.3 * HOUR * scale) as i32, 0);
        w.run(300)?;
        let p = w.b.pull.as_ref().ok_or("pull")?;
        // 10:24 and nine hours: the whole hour of 19:00.
        assert_eq!((p.to * 60.).round(), 516.);
        assert!(p.glide.is_none() && p.said == Some(19 * H));
        assert_eq!(place(&w)?, land);
        let a = cue::Agenda::default();
        w.b.event(0, Event::Release(1), &a);
        w.run(40)?;
        assert!(w.b.pull.is_some(), "the fade back to now is shown");
        w.run(300)?;
        assert!(w.b.pull.is_none());
        Ok(())
    }
}
