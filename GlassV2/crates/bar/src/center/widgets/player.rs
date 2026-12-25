//! The widget and Island use the same lyric parser, offsets and opt-in sources.
use super::*;
use crate::lyrics;
use glass_sys::controls::{Command, Media, Worker};
use widget_data::Song;
pub(crate) struct Player {
    pub info: crate::Data,
    loader: lyrics::Loader,
    paste: lyrics::Paste,
    opts: lyrics::Options,
    worker: Option<Worker>,
    anchor: Instant,
    rate: f64,
    stamp: i64,
    raw: u64,
    duration: u64,
    pub full: bool,
    extras: bool,
    pub visible: bool,
    pub position: u64,
    revision: u64,
    next: Option<Instant>,
    page: isize,
    offset: i64,
    baseline: i64,
    save_at: Option<Instant>,
    warning: bool,
}
impl Drop for Player {
    fn drop(&mut self) {
        self.flush();
    }
}
impl Default for Player {
    fn default() -> Self {
        let mut info = crate::Data::fixture(false);
        info.fixture = false;
        info.title.clear();
        info.artist.clear();
        info.album.clear();
        info.media_id.clear();
        info.volume = None;
        info.duration = 0;
        info.playing = false;
        info.lyrics = Default::default();
        Self {
            info,
            loader: Default::default(),
            paste: Default::default(),
            opts: Default::default(),
            worker: None,
            anchor: Instant::now(),
            rate: 1.,
            stamp: 0,
            raw: 0,
            duration: 0,
            full: false,
            extras: false,
            visible: true,
            position: 0,
            revision: 0,
            next: None,
            page: 0,
            offset: 0,
            baseline: 0,
            save_at: None,
            warning: false,
        }
    }
}
impl Player {
    pub fn fixture() -> Self {
        let mut s = Self::default();
        s.info.fixture = true;
        s.info.title = "Daylight".into();
        s.info.artist = "West Bay".into();
        s.info.volume = Some(62);
        s.info.duration = 216;
        s.duration = 216000;
        s.info.playing = true;
        s.info.position_ms = 84_500;
        s.position = 84_500;
        s.info.lyrics.add("[00:00]Sunlight caught my sleeve\n[01:20]Let the tide redraw the shore\n[01:24]<01:24>Stay <01:24.50>until <01:25.20>the <01:26>sky <01:26.50>turns <01:27>blue\n[01:28]We have nowhere else to be\n[01:32]Just the sea and you and me",216);
        s
    }
    pub fn suspend(&mut self) {
        self.flush();
        self.worker = None;
        self.warning = false;
        self.paste.cancel();
        self.next = None;
    }
    pub fn flush(&mut self) {
        if self.save_at.take().is_some() {
            Options::save(
                &lyrics::Options::track_key(&self.info),
                &format!("{:.3}", self.offset as f64 / 1000.),
            );
        }
    }
    fn retime(&mut self) {
        self.info.lyrics.retime(self.duration, self.offset);
    }
    fn seeked(&mut self, ms: u64) {
        self.position = ms.min(self.duration);
        self.info.position_ms = self.position;
        self.anchor = Instant::now();
        self.invalidate();
    }
    fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.next = None;
    }
    pub fn key(&self) -> String {
        format!("{}:{}", self.revision, self.position / 1000)
    }
    pub fn wait(&self) -> Duration {
        let t = self.next.map_or(Duration::from_secs(60), |v| {
            v.saturating_duration_since(Instant::now())
        });
        let t = self
            .save_at
            .map_or(t, |at| t.min(at.saturating_duration_since(Instant::now())));
        if self.loader.pending() || self.paste.pending() {
            t.min(Duration::from_millis(75))
        } else {
            t
        }
    }
    fn current(&self, now: Instant) -> u64 {
        self.counted(now).min(self.duration)
    }
    /// The time counted so far, also while the song's length is not known yet.
    fn counted(&self, now: Instant) -> u64 {
        let elapsed = if self.info.playing {
            (now.saturating_duration_since(self.anchor).as_secs_f64() * self.rate * 1000.) as u64
        } else {
            0
        };
        self.info.position_ms.saturating_add(elapsed)
    }
    fn align(&mut self, s: &Song, changed: bool, now: Instant, clock: i64) {
        // A title or length that came after its time report does not restart the count.
        let kept = !changed || s.stamp > 0 && s.source == self.info.media_id;
        let same = kept && s.stamp == self.stamp && s.position_ms == self.raw;
        let old = self.counted(now);
        let rate = if s.rate.is_finite() && s.rate > 0. {
            s.rate.min(16.)
        } else {
            1.
        };
        let age = if s.playing && s.stamp > 0 && s.stamp != self.stamp {
            (clock.saturating_sub(s.stamp).max(0) / 10_000) as f64 * rate
        } else {
            0.
        };
        // A stale timestamp on resume includes the paused interval. Preserve
        // the frozen position until a new timestamp or seek arrives.
        let base = if same {
            old
        } else {
            s.position_ms.saturating_add(age as u64)
        };
        self.info.position_ms = if s.duration_ms > 0 {
            base.min(s.duration_ms)
        } else {
            base
        };
        self.duration = s.duration_ms;
        self.info.duration = s.duration_ms.div_ceil(1000);
        self.anchor = now;
        self.stamp = s.stamp;
        self.raw = s.position_ms;
        self.rate = rate;
        self.info.playing = s.playing;
    }
    pub fn accept(&mut self, s: &Song, o: &Options) -> Result<()> {
        let changed = self.info.media_id != s.source
            || self.info.title != s.title
            || self.info.artist != s.artist
            || self.info.album != s.album;
        if changed {
            self.flush();
            if let Some(worker) = &self.worker {
                worker.set_live(false);
                worker.set_live(true);
                worker.request();
            }
        }
        let before = self.duration;
        let now = Instant::now();
        let expected = self.current(now);
        let old_playing = self.info.playing;
        let old_rate = self.rate;
        self.align(s, changed, now, feed::now());
        self.info.media_id.clone_from(&s.source);
        self.info.title.clone_from(&s.title);
        self.info.artist.clone_from(&s.artist);
        self.info.album.clone_from(&s.album);
        if changed {
            self.full = false;
            self.extras = false;
            self.page = 0;
            self.offset = 0;
            self.warning = false;
            self.paste.cancel();
        }
        if !s.title.is_empty() && self.worker.is_none() && (changed || !self.warning) {
            match Worker::new(true, preview::wake()) {
                Ok(worker) => {
                    worker.request();
                    self.worker = Some(worker);
                }
                Err(_) => {
                    self.warning = true;
                    eprintln!("Widget media controls unavailable");
                }
            }
        }
        self.reload(o, changed);
        if before != self.duration {
            self.loader.correct_duration(self.info.duration);
            self.retime();
            self.invalidate();
        }
        if old_playing != self.info.playing
            || old_rate != self.rate
            || expected.abs_diff(self.info.position_ms) > 10
        {
            self.invalidate();
        }
        Ok(())
    }
    pub fn reload(&mut self, o: &Options, force: bool) {
        if self.info.fixture {
            return;
        }
        let opts = lyrics::Options::from_values(&o.values);
        if force || self.opts != opts {
            self.opts = opts;
            let key = lyrics::Options::track_key(&self.info);
            self.baseline = Options::preferences()
                .and_then(|dir| std::fs::read_to_string(dir.join("glass-v2-settings.txt")).ok())
                .and_then(|text| {
                    text.lines().find_map(|line| {
                        let (k, v) = line.split_once('=')?;
                        if k != key {
                            return None;
                        }
                        v.parse::<f64>()
                            .ok()
                            .filter(|x| x.is_finite())
                            .map(|s| (s * 1000.).round() as i64)
                    })
                })
                .unwrap_or_else(|| self.opts.offset(&self.info));
            self.offset = self.baseline;
            self.info.lyrics = Default::default();
            self.loader.request(&self.opts, &self.info);
            self.invalidate();
        }
    }
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        if self.save_at.is_some_and(|t| now >= t) {
            self.flush();
        }
        if let Some(update) = self.worker.as_ref().and_then(Worker::try_take) {
            if let Some(ms) = update.accepted_seek_ms
                && update.seek_target.as_ref().is_some_and(|(id, title)| {
                    id == &self.info.media_id && title == &self.info.title
                })
            {
                self.seeked(ms);
            }
            if let Some(panel) = update.data {
                self.info.volume = panel.volume;
                self.info.muted = panel.muted.unwrap_or(false);
            }
            self.warning = update.result.is_some_and(|v| v.is_err());
            self.invalidate();
        }
        if self.loader.take(&mut self.info) {
            self.retime();
            self.invalidate();
        }
        if let Some(Some(s)) = self.paste.take()
            && self.info.lyrics.add(&s, self.info.duration)
        {
            self.loader.cancel();
            self.retime();
            self.invalidate();
        }
        if self.next.is_some_and(|t| t > now) {
            return false;
        }
        let pos = self.current(now);
        self.position = pos;
        let mut delay = Duration::from_secs(60);
        if self.info.playing && pos < self.duration {
            let until = self.info.lyrics.next_change(pos, 1000 - pos % 1000);
            delay = Duration::from_secs_f64((until as f64 / 1000. / self.rate).max(0.008));
        }
        self.next = Some(now + delay);
        self.revision = self.revision.wrapping_add(1);
        true
    }
    fn transport(&mut self, cmd: Media) {
        if self.info.fixture {
            self.info.position_ms = self.current(Instant::now());
            self.anchor = Instant::now();
            match cmd {
                Media::Toggle => self.info.playing = !self.info.playing,
                Media::SeekMs(ms) => self.info.position_ms = ms.min(self.duration),
                Media::Previous | Media::Next => {
                    self.info.position_ms = 0;
                    self.info.title = if self.info.title == "Daylight" {
                        "Blue Hour"
                    } else {
                        "Daylight"
                    }
                    .into();
                    self.info.lyrics = lyrics::Lyrics::fixture();
                }
                _ => {}
            }
        } else if let Some(worker) = &self.worker {
            self.warning = !worker.submit_player(cmd, &self.info.media_id, &self.info.title);
            if self.warning {
                worker.request();
            }
        }
    }
    fn seek(&mut self, ms: u64) {
        self.transport(Media::SeekMs(ms))
    }
    pub fn scrub(&mut self, x: f32, width: u32) {
        if self.duration > 0 && x.is_finite() {
            let fraction = ((x - 14.) / (width - 28) as f32).clamp(0., 1.);
            self.seek((self.duration as f64 * f64::from(fraction)).round() as u64);
            self.invalidate();
        }
    }
    pub fn action(&mut self, id: usize) {
        match id {
            500 => self.transport(Media::Previous),
            501 => self.transport(Media::Toggle),
            502 => self.transport(Media::Next),
            503 => {
                self.visible = !self.visible;
                self.extras = false;
            }
            512 | 514 => self.extras = !self.extras,
            513 => self.transport(Media::Show),
            504 => {
                self.full = !self.full;
                self.extras = false;
                self.page = 0;
            }
            506..=508 => {
                let delta = match id {
                    506 => -250,
                    507 => 250,
                    _ => 0,
                };
                self.offset = if delta == 0 {
                    self.baseline
                } else {
                    self.offset.saturating_add(delta)
                };
                self.retime();
                if !self.info.fixture && !self.info.title.is_empty() {
                    self.save_at = Some(Instant::now() + Duration::from_millis(600));
                }
            }
            509 if !self.info.fixture && self.opts.enabled => self.paste.start(),
            510 if !self.info.fixture => self.loader.request(&self.opts, &self.info),
            511 => {
                self.info.muted = !self.info.muted;
                if let Some(worker) = &self.worker {
                    worker.submit(Command::Mute(self.info.muted));
                }
            }
            520..=551 if self.duration > 0 => self.seek(self.duration * (id - 520) as u64 / 31),
            560..=569 => {
                let v = ((id - 559) * 10) as u8;
                self.info.volume = Some(v);
                if let Some(worker) = &self.worker {
                    worker.submit(Command::Volume(v));
                }
            }
            580..=586 => {
                if let Some((_, ms)) = self
                    .info
                    .lyrics
                    .line_at(self.position, self.page + id as isize - 582)
                {
                    self.seek(ms);
                    self.page = 0;
                }
            }
            590 if self
                .info
                .lyrics
                .line_at(self.position, self.page - 1)
                .is_some() =>
            {
                self.page -= 1
            }
            591 if self
                .info
                .lyrics
                .line_at(self.position, self.page + 1)
                .is_some() =>
            {
                self.page += 1
            }
            _ => {}
        }
        self.invalidate();
    }
}
fn stamp(ms: u64) -> String {
    format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
}
fn hit(p: &mut Parts, id: usize, x: u32, y: u32, w: u32, h: u32) -> Result<()> {
    p.push((x, y, rect(w, h, 0, 0.)?.keyed(id)));
    Ok(())
}
fn lyric(ui: &Ui, p: &mut Parts, s: &Player, y: u32, w: u32, size: f32) -> Result<()> {
    let l = &s.info.lyrics;
    let x = 14;
    let max = w - 28;
    if s.duration == 0 {
        return label(ui, p, x, y, "No timeline", size, max, MUTED, 710);
    }
    if !s.visible && !s.full {
        return label(ui, p, x, y, "Lyrics hidden", size, max, MUTED, 710);
    }
    let Some((lit, dim)) = l.highlight(s.position) else {
        let msg = if s.warning {
            "Player unavailable"
        } else if !s.opts.enabled {
            "Lyrics disabled"
        } else if s.loader.pending() {
            "Finding lyrics…"
        } else if l.is_loaded() {
            l.next_line(s.position).unwrap_or("Instrumental")
        } else {
            "No lyrics found"
        };
        return label(ui, p, x, y, msg, size, max, WHITE, 710);
    };
    let line = format!("{lit}{dim}");
    // Keep the current word visible even on a small tile. Slice at complete
    // word boundaries, then draw both prefixes with identical font metrics.
    let measure = |text: &str| {
        ui.label(text, size, 600, 2048, false, WHITE)
            .map_or(0, |n| n.size().0)
    };
    let mut start = 0;
    while measure(&lit[start..]) > max {
        let Some((i, c)) = lit[start..].char_indices().find(|(_, c)| c.is_whitespace()) else {
            break;
        };
        start += i + c.len_utf8();
    }
    let full = ui.label(
        &line[start..],
        size,
        600,
        max,
        false,
        glass_sys::tint::hue(0xffb7c8df, MUTED),
    )?;
    let width = full.size().0;
    p.push((x, y, full.keyed(710)));
    if !lit[start..].trim().is_empty() {
        let glow = ui.label(
            lit[start..].trim_end(),
            size,
            600,
            max,
            false,
            glass_sys::tint::hue(0xffbef2ff, WHITE),
        )?;
        let left = if lyrics::rtl(&line) {
            x + width.saturating_sub(glow.size().0)
        } else {
            x
        };
        p.push((left, y, glow.keyed(711)));
    }
    Ok(())
}
// Trim deliberately at a character boundary, with enough room for the ellipsis.
// The long source string never controls the transport hit regions.
fn metadata(ui: &Ui, value: &str, size: f32, width: u32, ink: u32) -> Result<Node> {
    let weight = if size >= 14. { 600 } else { 450 };
    let make = |s: &str| ui.label(s, size, weight, 4096, false, ink);
    let full = make(value)?;
    if full.size().0 <= width {
        return Ok(full);
    }
    let (mut lo, mut hi) = (0, value.chars().take(256).count());
    let mut best = make("\u{2026}")?;
    while lo < hi {
        let n = (lo + hi).div_ceil(2);
        let cut = value.char_indices().nth(n).map_or(value.len(), |(i, _)| i);
        let candidate = make(&format!("{}\u{2026}", value[..cut].trim_end()))?;
        if candidate.size().0 <= width {
            best = candidate;
            lo = n;
        } else {
            hi = n - 1;
        }
    }
    Ok(best)
}
pub(super) fn draw(ui: &Ui, p: &mut Parts, d: &Data, w: u32, h: u32) -> Result<()> {
    let s = &d.player;
    let l = &s.info.lyrics;
    let position = s.position;
    if s.full && s.duration > 0 {
        p.push((
            14,
            10,
            metadata(ui, &s.info.title, 14., w - 108, WHITE)?.keyed(10),
        ));
        label(ui, p, w - 86, 10, "Back", 12., 38, MUTED, 11)?;
        hit(p, 504, w - 90, 5, 42, 23)?;
        let count = if h >= 210 {
            7
        } else if h >= 175 {
            5
        } else {
            4
        };
        let line_h = (h - 65) / count;
        for i in 0..count {
            let offset = s.page + i as isize - 2;
            let y = 34 + i * line_h;
            if offset == 0 {
                lyric(ui, p, s, y, w, 13.)?;
            } else if let Some((line, _)) = l.line_at(position, offset) {
                label(ui, p, 14, y, line, 12., w - 28, MUTED, 720 + i as usize)?;
            }
            hit(p, 580 + i as usize, 10, y, w - 20, line_h)?;
        }
        for (i, (name, id)) in [
            ("‹", 590),
            ("−", 506),
            ("Reset", 508),
            ("+", 507),
            ("›", 591),
        ]
        .iter()
        .enumerate()
        {
            let span = (w - 20) / 5;
            let x = 10 + span * i as u32;
            center(ui, p, x, h - 28, span, name, 13., WHITE, 740 + i)?;
            hit(p, *id, x, h - 31, span, 26)?;
        }
        return Ok(());
    }
    let compact = h < 175;
    let large = h > 200;
    let side = if compact {
        52
    } else if large {
        76
    } else {
        62
    };
    let left = 14 + side + if compact { 9 } else { 14 };
    let top = if large { 14 } else { 10 };
    // Alive 4: paused, the cover shrinks a little and dims.
    let paused = d.breathe && !s.info.playing && !s.info.title.is_empty();
    let cover = if paused { side * 29 / 32 } else { side };
    let edge = (side - cover) / 2;
    let art = if let Some(img) = &d.snapshot.cover {
        crate::draw::image(
            Some(&crate::Image {
                width: img.width,
                height: img.height,
                pixels: img.pixels.clone(),
            }),
            cover,
            true,
            false,
        )?
    } else {
        album(d, ui, cover)?
    };
    p.push((14 + edge, top + edge, art.keyed(8)));
    if paused {
        let dim = rect(cover, cover, 0x50000000, 10.)?;
        p.push((14 + edge, top + edge, dim.keyed(9)));
    }
    hit(p, 513, 14, top, side, side)?;
    let room = w - left - 45;
    p.push((
        left,
        top,
        metadata(
            ui,
            &s.info.title,
            if large { 16. } else { 14. },
            room,
            WHITE,
        )?
        .keyed(10),
    ));
    if !s.info.artist.is_empty() {
        p.push((
            left,
            top + if large { 21 } else { 18 },
            metadata(
                ui,
                &s.info.artist,
                if compact { 11. } else { 12.5 },
                room,
                MUTED,
            )?
            .keyed(11),
        ));
    }
    let y = if compact {
        44
    } else if large {
        58
    } else {
        47
    };
    let diameter = if compact { 25 } else { 30 };
    let stride = if compact {
        31
    } else if large {
        42
    } else {
        34
    };
    for (i, icon) in [
        '\u{e892}',
        if s.info.playing {
            '\u{e769}'
        } else {
            '\u{e768}'
        },
        '\u{e893}',
    ]
    .into_iter()
    .enumerate()
    {
        let x = left - 4 + stride * i as u32;
        if i == 1 {
            p.push((
                x,
                y,
                rect(diameter, diameter, 0xfff6faff, diameter as f32 / 2.)?.keyed(19),
            ))
        }
        let symbol = ui.symbol(icon, 14., if i == 1 { 0xff192036 } else { WHITE })?;
        let (sw, sh) = symbol.size();
        p.push((
            x + diameter.saturating_sub(sw) / 2,
            y + diameter.saturating_sub(sh) / 2,
            symbol.keyed(20 + i),
        ));
        hit(p, 500 + i, x, y, diameter, diameter)?;
    }
    // Keep the shared refresh target above More. Never put it over Next.
    let more = w - 40;
    center(ui, p, more, y + 3, 28, "•••", 13., WHITE, 23)?;
    hit(p, 512, more, y, 28, diameter)?;
    let y = if compact {
        76
    } else if large {
        101
    } else {
        86
    };
    let played = position as f64 / s.duration.max(1) as f64;
    for i in 0..32 {
        let left = 14 + (w - 28) * i / 32;
        let right = 14 + (w - 28) * (i + 1) / 32;
        let on = (i as f64) < played * 32.;
        let bh = if on { 5 + (i * 37 + i * i) % 13 } else { 4 };
        let bw = (right - left - 2).max(2);
        let color = if on { 0xffffdab4 } else { 0x75ffffff };
        p.push((
            left - 1,
            y + 8 - bh / 2,
            rect(bw + 2, bh + 2, crate::draw::behind(WHITE), 3.)?
                .keyed(90 + i as usize)
                .with_children(vec![(1, 1, rect(bw, bh, color, 2.)?)])?,
        ));
        hit(p, 520 + i as usize, left, y, right - left, 18)?;
    }
    // Single compositor marker tracks a drag without rebuilding the tile.
    let tip = 14 + ((w - 31) as f64 * played.clamp(0., 1.)).round() as u32;
    p.push((tip, y - 2, rect(3, 22, WHITE, 1.5)?.keyed(49)));
    if s.duration > 0 {
        label(ui, p, 14, y + 17, &stamp(position), 10., 60, MUTED, 14)?;
        label(
            ui,
            p,
            w - 52,
            y + 17,
            &format!(
                "−{}",
                stamp(s.duration.saturating_sub(position).div_ceil(1000) * 1000)
            ),
            10.,
            38,
            MUTED,
            15,
        )?;
    }
    let top = y + if large { 48 } else { 36 };
    if !s.extras {
        if s.visible && s.duration > 0 && (l.is_loaded() || s.loader.pending() || s.warning) {
            lyric(ui, p, s, top, w, if large { 16. } else { 13. })?;
            if !compact && let Some(line) = l.next_line(position) {
                label(
                    ui,
                    p,
                    14,
                    top + if large { 27 } else { 18 },
                    line,
                    if large { 13. } else { 12. },
                    w - 28,
                    MUTED,
                    16,
                )?;
            }
            if l.is_loaded() {
                hit(p, 504, 12, top, w - 24, h - top - 8)?;
            }
        } else {
            center(
                ui,
                p,
                12,
                top,
                w - 24,
                if s.warning {
                    "Player unavailable"
                } else if s.duration == 0 {
                    "Live"
                } else if !s.visible {
                    "Show lyrics"
                } else {
                    "Lyrics options"
                },
                12.,
                MUTED,
                16,
            )?;
            hit(
                p,
                if !s.visible { 503 } else { 514 },
                12,
                top,
                w - 24,
                h - top - 8,
            )?;
        }
        return Ok(());
    }
    let y = top + (h - top).saturating_sub(34) / 2;
    p.push((10, y - 3, rect(w - 20, 30, 0x38000000, 11.)?.keyed(48)));
    let loaded = l.is_loaded() && s.duration > 0;
    for (i, (title, id)) in [
        ("Lyrics", 503),
        if loaded {
            (
                if l.guessed() {
                    "~ Full ↗"
                } else {
                    "Full ↗"
                },
                504,
            )
        } else {
            ("Retry", 510)
        },
        if loaded {
            (if s.info.muted { "Muted" } else { "Vol" }, 511)
        } else {
            ("Paste", 509)
        },
    ]
    .iter()
    .enumerate()
    {
        let x = [12, 68, 126][i];
        let span = [52, 54, 48][i];
        center(
            ui,
            p,
            x,
            y + 3,
            span,
            title,
            11.,
            if i == 0 && s.visible {
                0xff9ae6ff
            } else {
                WHITE
            },
            30 + i,
        )?;
        hit(p, *id, x, y, span, 25)?;
    }
    if let Some(level) = s.info.volume {
        let span = w - 193;
        p.push((175, y + 9, crate::draw::rail(46, span, 4, WHITE)?));
        if level > 0 {
            p.push((
                176,
                y + 10,
                rect((span * u32::from(level) / 100).max(1), 4, 0xffb3e5ff, 2.)?.keyed(47),
            ))
        }
        for i in 0..10 {
            let x = span * i / 10;
            hit(p, 560 + i as usize, 176 + x, y, span * (i + 1) / 10 - x, 24)?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_paused_cover_shrinks_and_dims_on_the_widget() -> Result<()> {
        let ui = Ui::new_proof()?;
        let art = |playing, breathe| -> Result<_> {
            let mut d = Data {
                sample: true,
                breathe,
                ..Default::default()
            };
            d.player.info.title = "Sea".into();
            d.player.info.playing = playing;
            let mut parts = Vec::new();
            draw(&ui, &mut parts, &d, 360, 170)?;
            let size = |id| {
                parts
                    .iter()
                    .find(|p| p.2.key() == Some(id))
                    .map(|p| (p.0, p.2.size().0))
            };
            Ok((size(8), size(9)))
        };
        let (full, none) = art(true, true)?;
        assert!(none.is_none());
        let (small, dim) = art(false, true)?;
        let (full, small) = (full.ok_or("art")?, small.ok_or("art")?);
        assert!(small.1 < full.1 && small.0 > full.0, "{small:?} {full:?}");
        assert_eq!(dim, Some(small));
        assert_eq!(art(false, false)?, (Some(full), None), "nothing may move");
        Ok(())
    }
    #[test]
    fn pause_resume_seek_and_rate() {
        let mut p = Player::default();
        let base = Instant::now();
        let mut s = Song {
            position_ms: 1200,
            duration_ms: 180000,
            stamp: 50_000_000,
            rate: 1.5,
            playing: true,
            ..Default::default()
        };
        p.align(&s, true, base, 60_000_000);
        assert_eq!(p.current(base + Duration::from_secs(1)), 4200);
        s.playing = false;
        p.align(&s, false, base + Duration::from_secs(1), 70_000_000);
        assert_eq!(p.current(base + Duration::from_secs(21)), 4200);
        s.playing = true;
        p.align(&s, false, base + Duration::from_secs(21), 270_000_000);
        assert_eq!(p.current(base + Duration::from_secs(22)), 5700);
        s.position_ms = 300;
        p.align(&s, false, base + Duration::from_secs(22), 280_000_000);
        assert_eq!(p.current(base + Duration::from_secs(22)), 300);
        s.position_ms = 400;
        s.stamp = 280_000_000;
        p.align(&s, false, base + Duration::from_secs(22), 280_000_000);
        assert_eq!(p.current(base + Duration::from_secs(22)), 400);
    }
    #[test]
    fn a_late_title_or_length_keeps_the_count() {
        let mut p = Player::default();
        let base = Instant::now();
        let mut s = Song {
            position_ms: 1000,
            stamp: 50_000_000,
            rate: 1.,
            playing: true,
            source: "one".into(),
            ..Default::default()
        };
        p.align(&s, true, base, 50_000_000);
        p.info.media_id = "one".into();
        assert_eq!(p.current(base), 0, "no length, no place on the line");
        (s.title, s.duration_ms) = ("Sea".into(), 180_000);
        p.align(&s, true, base + Duration::from_secs(2), 70_000_000);
        assert_eq!(p.current(base + Duration::from_secs(2)), 3000);
        s.source = "two".into();
        p.align(&s, true, base + Duration::from_secs(3), 80_000_000);
        assert_eq!(p.current(base + Duration::from_secs(3)), 1000);
    }
    #[test]
    fn local_file_and_track_change() -> Result<()> {
        let folder =
            std::env::temp_dir().join(format!("glass-widget-lyrics-{}", std::process::id()));
        std::fs::create_dir(&folder)?;
        let file = folder.join("Fixture - Sea.lrc");
        std::fs::write(
            &file,
            "[00:00.00]Over the water\n[00:01.25]<00:01.25>Blue <00:01.70>sky\n[00:03.70]Night",
        )?;
        let mut o = Options::default();
        o.values.insert(
            "lyrics_folder".into(),
            folder.to_string_lossy().into_owned(),
        );
        let mut p = Player::default();
        p.info.artist = "Fixture".into();
        p.info.title = "Sea".into();
        p.info.duration = 10;
        p.reload(&o, true);
        for _ in 0..150 {
            p.tick();
            if !p.loader.pending() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::remove_file(file)?;
        std::fs::remove_dir(folder)?;
        assert_eq!(p.info.lyrics.next_change(1249, 100), 1);
        assert_eq!(p.info.lyrics.next_change(1250, 1000), 450);
        assert_eq!(p.info.lyrics.line_at(1700, 1), Some(("Night", 3700)));
        p.info.title.clear();
        p.reload(&o, true);
        assert!(!p.info.lyrics.is_loaded());
        Ok(())
    }
    #[test]
    fn saved_offset_and_seek() {
        let mut p = Player::fixture();
        p.baseline = 350;
        p.offset = 350;
        p.action(507);
        assert_eq!(p.offset, 600);
        p.action(508);
        assert_eq!(p.offset, 350);
        p.seeked(87250);
        assert_eq!(p.current(p.anchor), 87250);
        assert!(p.next.is_none());
        p.suspend();
        assert!(p.info.lyrics.is_loaded());
    }
    #[test]
    fn exact_words_and_adjustments() {
        let mut p = Player::fixture();
        assert_eq!(p.info.lyrics.next_change(84499, 500), 1);
        assert_eq!(p.info.lyrics.next_change(84500, 500), 500);
        assert_eq!(p.info.lyrics.next_change(85000, 1000), 200);
        p.action(507);
        assert_eq!(p.info.lyrics.next_change(84500, 1000), 450);
        assert_eq!(p.info.lyrics.line_at(84500, 1).expect("next line").1, 87750);
        p.action(583);
        assert_eq!(p.info.position_ms, 87750);
        p.action(508);
        assert_eq!(p.info.lyrics.line_at(84500, 1).expect("next line").1, 88000);
    }
}

#[test]
fn no_like_button_that_saves_nothing() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut d = Data::fixture();
    let a = cue::Agenda::default();
    for size in 0..3 {
        for extras in [false, true] {
            d.player.extras = extras;
            let t = Tile {
                kind: 11,
                size,
                x: 0,
                y: 0,
            };
            let tree = tile(&ui, t, &d, &a, false, true)?;
            let host = ui.host(Kind::Bar, &tree, 200, false)?;
            assert!(host.layer(505).is_err(), "{size} {extras}");
        }
    }
    Ok(())
}
#[test]
fn refused_command_then_suspend_allows_controls_again() {
    let mut p = Player::fixture();
    p.warning = true;
    p.suspend();
    assert!(!p.warning && p.worker.is_none());
}

#[test]
fn waveform_controls_survive_all_sizes() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut d = Data::fixture();
    let a = cue::Agenda::default();
    fn find(n: &Node, key: usize) -> Option<&Node> {
        if n.key() == Some(key) {
            return Some(n);
        }
        n.children().iter().find_map(|c| find(c, key))
    }
    let mut rails = 0;
    for size in 0..3 {
        let t = Tile {
            kind: 11,
            size,
            x: 0,
            y: 0,
        };
        let [w, h] = t.extent().map(|v| v as u32);
        for extras in [false, true] {
            d.player.extras = extras;
            let tree = tile(&ui, t, &d, &a, false, true)?;
            glass_ui::diagnostics::validate(&tree)?;
            if let Some(rail) = find(&tree, 46) {
                assert_eq!(rail.children().len(), 1, "the volume track has its edge");
                rails += 1;
            }
            for bar in [0, 31] {
                let bar = find(&tree, 90 + bar).expect("seek bar");
                assert_eq!(bar.children().len(), 1, "each seek bar has its edge");
            }
            let host = ui.host(Kind::Bar, &tree, 200, false)?;
            for id in [
                4,
                500,
                501,
                502,
                512,
                513,
                520,
                551,
                if extras { 503 } else { 504 },
            ] {
                host.layer(id)?;
            }
            if let Some(dir) = std::env::var_os("GLASS_WIDGET_DESIGN") {
                glass_ui::diagnostics::png(
                    &std::path::Path::new(&dir).join(format!("wave-{size}-{extras}.png")),
                    w * 2,
                    h * 2,
                    ui.offscreen(&tree, 200)?,
                )?;
            }
        }
        d.player.action(512);
        assert!(!d.player.extras);
        d.player.action(504);
        let tree = tile(&ui, t, &d, &a, false, true)?;
        glass_ui::diagnostics::validate(&tree)?;
        d.player.action(504);
    }
    assert!(rails > 0);
    for (x, expected) in [(-20., 0), (174., 108000), (500., 216000)] {
        d.player.scrub(x, 348);
        assert_eq!(d.player.info.position_ms, expected);
    }
    Ok(())
}

#[test]
#[ignore = "Owner-approved current media metadata only, hidden, no network or playback actions"]
fn current_widget_session_layout() -> Result<()> {
    let ui = Ui::new_proof()?;
    let feed = widget_data::start_selected(|| {}, &["music"]);
    let start = Instant::now();
    let snapshot = loop {
        if let Ok(snapshot) = feed.try_recv()
            && !snapshot.song.title.is_empty()
        {
            break snapshot;
        }
        if start.elapsed() > Duration::from_secs(12) {
            return Err("no current media".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut d = Data::default();
    let s = &snapshot.song;
    d.player.align(s, true, Instant::now(), feed::now());
    d.player.info.title.clone_from(&s.title);
    d.player.info.artist.clone_from(&s.artist);
    d.player.info.album.clone_from(&s.album);
    d.player.position = s.position_ms;
    d.snapshot = snapshot;
    let a = cue::Agenda::default();
    for size in 0..3 {
        let t = Tile {
            kind: 11,
            size,
            x: 0,
            y: 0,
        };
        for extras in [false, true] {
            d.player.extras = extras;
            let tree = tile(&ui, t, &d, &a, false, true)?;
            glass_ui::diagnostics::validate(&tree)?;
            let host = ui.host(Kind::Bar, &tree, 200, false)?;
            for id in [500, 501, 502, 512, 513, 520, 551] {
                host.layer(id)?;
            }
            assert!(!host.visible());
        }
    }
    Ok(())
}
